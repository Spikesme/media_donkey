//! Built-in audio player with a 10-band equalizer.
//!
//! The sound runs through `EqSource`, which applies the equalizer and
//! measures the level per band for the live display. The window part
//! (`AudioPlayer::ui`) draws the "now playing" area, the controls and the
//! equalizer, and hands track changes back to the app as `Cmd`s.

use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2, pos2, vec2};
use rodio::Source;
use serde::{Deserialize, Serialize};

use crate::i18n::t;
use crate::theme::{self, BLUE, BLUE_LIGHT, FAINT, LINE, MUTED, TEXT};
use crate::tf;

pub const BANDS: [f32; 10] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
const BAND_LABELS: [&str; 10] = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
pub const MAX_DB: f32 = 12.0;
const BAND_Q: f32 = 1.41;

/// Formats the built-in player can decode.
pub const PLAYABLE: &[&str] = &["mp3", "flac", "wav", "ogg", "oga", "m4a", "aac", "mp4", "m4b"];

pub fn can_play(ext: &str) -> bool {
    PLAYABLE.contains(&ext.to_ascii_lowercase().as_str())
}

// ------------------------------------------------------------ presets

struct Preset {
    de: &'static str,
    en: &'static str,
    gains: [f32; 10],
}

const PRESETS: &[Preset] = &[
    Preset { de: "Linear", en: "Flat", gains: [0.0; 10] },
    Preset { de: "Bass-Boost", en: "Bass boost", gains: [6.0, 5.5, 4.5, 2.5, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0] },
    Preset { de: "Höhen", en: "Treble", gains: [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.0, 5.5, 6.5] },
    Preset { de: "Rock", en: "Rock", gains: [4.5, 3.5, 2.0, 0.0, -1.0, -1.0, 1.0, 2.5, 3.5, 4.0] },
    Preset { de: "Pop", en: "Pop", gains: [-1.0, 1.0, 3.0, 4.0, 3.0, 0.0, -1.0, -1.0, 1.0, 2.0] },
    Preset { de: "Jazz", en: "Jazz", gains: [3.0, 2.0, 1.0, 2.0, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0] },
    Preset { de: "Klassik", en: "Classical", gains: [3.0, 2.5, 1.5, 0.5, 0.0, 0.0, -0.5, 0.5, 2.0, 3.0] },
    Preset { de: "Elektronisch", en: "Electronic", gains: [5.0, 4.0, 1.0, 0.0, -2.0, 1.5, 0.5, 1.5, 4.0, 5.0] },
    Preset { de: "Hip-Hop", en: "Hip-hop", gains: [5.5, 4.5, 2.0, 3.0, -1.0, -1.0, 1.0, -0.5, 1.5, 2.5] },
    Preset { de: "Stimme", en: "Vocal", gains: [-2.0, -2.0, -1.0, 1.0, 3.0, 4.0, 3.5, 2.0, 0.0, -1.0] },
    Preset { de: "Loudness", en: "Loudness", gains: [5.0, 3.5, 0.0, 0.0, -1.0, 0.0, -1.0, 0.0, 3.0, 4.0] },
];

// ------------------------------------------------------------ settings

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerSettings {
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub eq_on: bool,
    pub gains: [f32; 10],
    pub preamp: f32,
    /// Index into the preset list, or None for own settings.
    pub preset: Option<usize>,
    pub show_eq: bool,
}

impl Default for PlayerSettings {
    fn default() -> Self {
        Self {
            volume: 0.8,
            muted: false,
            shuffle: false,
            repeat: Repeat::Off,
            eq_on: true,
            gains: [0.0; 10],
            preamp: 0.0,
            preset: Some(0),
            show_eq: true,
        }
    }
}

// ------------------------------------------------------------ shared EQ state

/// Equalizer values and measured levels, shared with the sound thread.
pub struct EqShared {
    gains: [AtomicU32; 10],
    preamp: AtomicU32,
    enabled: AtomicBool,
    version: AtomicU64,
    levels: [AtomicU32; 10],
    peaks: [AtomicU32; 2],
}

impl EqShared {
    fn new() -> Self {
        Self {
            gains: std::array::from_fn(|_| AtomicU32::new(0)),
            preamp: AtomicU32::new(0),
            enabled: AtomicBool::new(true),
            version: AtomicU64::new(1),
            levels: std::array::from_fn(|_| AtomicU32::new(0)),
            peaks: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }
    fn get(a: &AtomicU32) -> f32 {
        f32::from_bits(a.load(Relaxed))
    }
    fn put(a: &AtomicU32, v: f32) {
        a.store(v.to_bits(), Relaxed);
    }
    pub fn gain(&self, i: usize) -> f32 {
        Self::get(&self.gains[i])
    }
    pub fn gains(&self) -> [f32; 10] {
        std::array::from_fn(|i| self.gain(i))
    }
    pub fn set_gain(&self, i: usize, db: f32) {
        Self::put(&self.gains[i], db.clamp(-MAX_DB, MAX_DB));
        self.version.fetch_add(1, Relaxed);
    }
    pub fn preamp(&self) -> f32 {
        Self::get(&self.preamp)
    }
    pub fn set_preamp(&self, db: f32) {
        Self::put(&self.preamp, db.clamp(-MAX_DB, MAX_DB));
        self.version.fetch_add(1, Relaxed);
    }
    pub fn enabled(&self) -> bool {
        self.enabled.load(Relaxed)
    }
    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Relaxed);
        self.version.fetch_add(1, Relaxed);
    }
    fn levels(&self) -> [f32; 10] {
        std::array::from_fn(|i| Self::get(&self.levels[i]))
    }
    fn peaks(&self) -> [f32; 2] {
        std::array::from_fn(|i| Self::get(&self.peaks[i]))
    }
    fn clear_levels(&self) {
        for a in self.levels.iter().chain(self.peaks.iter()) {
            Self::put(a, 0.0);
        }
    }
}

// ------------------------------------------------------------ filters

#[derive(Clone, Copy)]
struct Coef {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

#[derive(Clone, Copy, Default)]
struct BqState {
    z1: f32,
    z2: f32,
}

impl Coef {
    const UNITY: Coef = Coef { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    /// Peaking filter (Audio EQ Cookbook).
    fn peaking(f0: f32, db: f32, fs: f32) -> Coef {
        if db.abs() < 0.01 || f0 >= fs * 0.45 {
            return Coef::UNITY;
        }
        let a = 10f32.powf(db / 40.0);
        let w0 = std::f32::consts::TAU * f0 / fs;
        let (sn, cs) = w0.sin_cos();
        let alpha = sn / (2.0 * BAND_Q);
        let a0 = 1.0 + alpha / a;
        Coef {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cs) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cs) / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    /// Band pass with 0 dB at the centre, used for the level display.
    fn bandpass(f0: f32, fs: f32) -> Coef {
        if f0 >= fs * 0.45 {
            return Coef { b0: 0.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };
        }
        let w0 = std::f32::consts::TAU * f0 / fs;
        let (sn, cs) = w0.sin_cos();
        let alpha = sn / (2.0 * 2.0);
        let a0 = 1.0 + alpha;
        Coef { b0: alpha / a0, b1: 0.0, b2: -alpha / a0, a1: (-2.0 * cs) / a0, a2: (1.0 - alpha) / a0 }
    }

    #[inline]
    fn run(&self, s: &mut BqState, x: f32) -> f32 {
        let y = self.b0 * x + s.z1;
        s.z1 = self.b1 * x - self.a1 * y + s.z2;
        s.z2 = self.b2 * x - self.a2 * y;
        y
    }

    /// Gain of this filter at frequency `f`, in dB.
    fn response_db(&self, f: f32, fs: f32) -> f32 {
        let w = (std::f64::consts::TAU * f as f64 / fs as f64) as f64;
        let (c1, s1) = (w.cos(), -w.sin());
        let (c2, s2) = ((2.0 * w).cos(), -(2.0 * w).sin());
        let nr = self.b0 as f64 + self.b1 as f64 * c1 + self.b2 as f64 * c2;
        let ni = self.b1 as f64 * s1 + self.b2 as f64 * s2;
        let dr = 1.0 + self.a1 as f64 * c1 + self.a2 as f64 * c2;
        let di = self.a1 as f64 * s1 + self.a2 as f64 * s2;
        let m = ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).sqrt();
        (20.0 * m.max(1e-9).log10()) as f32
    }
}

/// The overall equalizer curve at frequency `f`, in dB.
fn curve_db(gains: &[f32; 10], preamp: f32, f: f32) -> f32 {
    let fs = 48_000.0;
    preamp + (0..10).map(|i| Coef::peaking(BANDS[i], gains[i], fs).response_db(f, fs)).sum::<f32>()
}

// ------------------------------------------------------------ sound source

struct EqSource<S> {
    input: S,
    shared: Arc<EqShared>,
    version: u64,
    rate: u32,
    channels: usize,
    ch: usize,
    tick: u32,
    enabled: bool,
    pre: f32,
    coefs: [Coef; 10],
    active: [bool; 10],
    state: Vec<[BqState; 10]>,
    ana: [Coef; 10],
    ana_state: [BqState; 10],
    ana_acc: [f32; 10],
    ana_frames: u32,
    ana_window: u32,
    mix: f32,
    peak: [f32; 2],
}

impl<S: Source> EqSource<S> {
    fn new(input: S, shared: Arc<EqShared>) -> Self {
        let mut s = Self {
            input,
            shared,
            version: 0,
            rate: 0,
            channels: 0,
            ch: 0,
            tick: 0,
            enabled: true,
            pre: 1.0,
            coefs: [Coef::UNITY; 10],
            active: [false; 10],
            state: Vec::new(),
            ana: [Coef::UNITY; 10],
            ana_state: [BqState::default(); 10],
            ana_acc: [0.0; 10],
            ana_frames: 0,
            ana_window: 1470,
            mix: 0.0,
            peak: [0.0; 2],
        };
        s.refresh();
        s
    }

    fn refresh(&mut self) {
        let rate = self.input.sample_rate().get();
        let channels = self.input.channels().get().max(1) as usize;
        let mut redo = false;
        if rate != self.rate || channels != self.channels {
            self.rate = rate;
            self.channels = channels;
            self.state = vec![[BqState::default(); 10]; channels];
            self.ana = std::array::from_fn(|i| Coef::bandpass(BANDS[i], rate as f32));
            self.ana_state = [BqState::default(); 10];
            self.ana_window = (rate / 30).max(1);
            self.ch = 0;
            redo = true;
        }
        let v = self.shared.version.load(Relaxed);
        if v != self.version || redo {
            self.version = v;
            self.enabled = self.shared.enabled();
            self.pre = 10f32.powf(self.shared.preamp() / 20.0);
            let fs = self.rate as f32;
            for i in 0..10 {
                let c = Coef::peaking(BANDS[i], self.shared.gain(i), fs);
                self.active[i] = c.b0 != 1.0 || c.a1 != 0.0;
                self.coefs[i] = c;
            }
        }
    }

    fn reset_state(&mut self) {
        for s in &mut self.state {
            *s = [BqState::default(); 10];
        }
        self.ana_state = [BqState::default(); 10];
    }
}

impl<S: Source> Iterator for EqSource<S> {
    type Item = rodio::Sample;

    #[inline]
    fn next(&mut self) -> Option<rodio::Sample> {
        let x = self.input.next()?;
        if self.ch == 0 {
            self.tick += 1;
            if self.tick >= 256 {
                self.tick = 0;
                self.refresh();
            }
        }
        let mut y = x as f32;
        if self.enabled {
            y *= self.pre;
            if let Some(st) = self.state.get_mut(self.ch) {
                for i in 0..10 {
                    if self.active[i] {
                        y = self.coefs[i].run(&mut st[i], y);
                    }
                }
            }
            y = y.clamp(-1.0, 1.0);
        }
        self.mix += y;
        let p = &mut self.peak[self.ch.min(1)];
        *p = p.max(y.abs());
        self.ch += 1;
        if self.ch >= self.channels {
            self.ch = 0;
            let m = self.mix / self.channels as f32;
            self.mix = 0.0;
            for i in 0..10 {
                let b = self.ana[i].run(&mut self.ana_state[i], m);
                self.ana_acc[i] += b * b;
            }
            self.ana_frames += 1;
            if self.ana_frames >= self.ana_window {
                let n = self.ana_frames as f32;
                for i in 0..10 {
                    let rms = (self.ana_acc[i] / n).sqrt();
                    let db = 20.0 * (rms + 1e-9).log10();
                    EqShared::put(&self.shared.levels[i], ((db + 66.0) / 60.0).clamp(0.0, 1.0));
                    self.ana_acc[i] = 0.0;
                }
                if self.channels == 1 {
                    self.peak[1] = self.peak[0];
                }
                for c in 0..2 {
                    EqShared::put(&self.shared.peaks[c], self.peak[c]);
                    self.peak[c] = 0.0;
                }
                self.ana_frames = 0;
            }
        }
        Some(y as rodio::Sample)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.input.size_hint()
    }
}

impl<S: Source> Source for EqSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.input.current_span_len()
    }
    fn channels(&self) -> rodio::ChannelCount {
        self.input.channels()
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        self.input.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.input.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.reset_state();
        self.input.try_seek(pos)
    }
}

// ------------------------------------------------------------ player

#[derive(Clone)]
pub struct TrackInfo {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub ext: String,
    pub bitrate: Option<u32>,
    pub duration: Option<Duration>,
}

/// A radio station that is playing (instead of a file).
pub struct LiveInfo {
    pub station: crate::radio::Station,
    pub handle: crate::radio::StreamHandle,
    /// Format as the server reports it, e.g. "MP3".
    pub codec: String,
}

/// What the player asks the app to do.
pub enum Cmd {
    /// Play/pause; with nothing loaded the app picks something to play.
    PlayPause,
    Next,
    Prev,
    /// Select the playing file in the library and scroll to it.
    ShowInList,
}

pub struct AudioPlayer {
    device: Option<rodio::MixerDeviceSink>,
    player: Option<rodio::Player>,
    pub eq: Arc<EqShared>,
    pub track: Option<TrackInfo>,
    /// The play list: the music files of the list the track was started from.
    pub queue: Vec<PathBuf>,
    pub queue_pos: usize,
    history: Vec<usize>,
    stopped: bool,
    pub settings: PlayerSettings,
    pub error: Option<String>,
    rng: u64,
    shown: [f32; 10],
    shown_peak: [f32; 2],
    seek_drag: Option<f32>,
    /// Picture shown as the cover (the logo's donkey).
    pub cover: Option<egui::TextureHandle>,
    /// The radio station playing or last played; `track` is None then.
    pub live: Option<LiveInfo>,
    /// Name of the station the app is connecting to.
    pub connecting: Option<String>,
}

impl AudioPlayer {
    pub fn new(settings: PlayerSettings) -> Self {
        let eq = Arc::new(EqShared::new());
        for i in 0..10 {
            eq.set_gain(i, settings.gains[i]);
        }
        eq.set_preamp(settings.preamp);
        eq.set_enabled(settings.eq_on);
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15)
            | 1;
        Self {
            device: None,
            player: None,
            eq,
            track: None,
            queue: Vec::new(),
            queue_pos: 0,
            history: Vec::new(),
            stopped: true,
            settings,
            error: None,
            rng: seed,
            shown: [0.0; 10],
            shown_peak: [0.0; 2],
            seek_drag: None,
            cover: None,
            live: None,
            connecting: None,
        }
    }

    /// Settings to keep, with the current equalizer values.
    pub fn settings(&self) -> PlayerSettings {
        let mut s = self.settings.clone();
        s.gains = self.eq.gains();
        s.preamp = self.eq.preamp();
        s.eq_on = self.eq.enabled();
        s
    }

    fn rand(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    fn ensure_output(&mut self) -> Result<(), String> {
        if self.player.is_some() {
            return Ok(());
        }
        let mut device = rodio::DeviceSinkBuilder::open_default_sink()
            .map_err(|e| tf!("Kein Audiogerät verfügbar: {}", "No audio device available: {}", e))?;
        device.log_on_drop(false);
        let player = rodio::Player::connect_new(device.mixer());
        self.device = Some(device);
        self.player = Some(player);
        Ok(())
    }

    fn apply_volume(&self) {
        if let Some(p) = &self.player {
            let v = if self.settings.muted { 0.0 } else { self.settings.volume };
            // a curve that feels even to the ear
            p.set_volume((v * v) as rodio::Float);
        }
    }

    /// Start playing a file.
    pub fn load(&mut self, mut info: TrackInfo) -> Result<(), String> {
        self.error = None;
        self.ensure_output()?;
        let file = File::open(&info.path).map_err(|e| e.to_string())?;
        let len = file.metadata().map(|m| m.len()).ok();
        let mut b = rodio::Decoder::builder()
            .with_data(BufReader::new(file))
            .with_seekable(true)
            .with_hint(&info.ext.to_ascii_lowercase());
        if let Some(len) = len {
            b = b.with_byte_len(len);
        }
        let dec = b.build().map_err(|e| {
            tf!("Format {} kann nicht gelesen werden ({})", "Format {} cannot be read ({})", info.ext.to_uppercase(), e)
        })?;
        if let Some(d) = dec.total_duration() {
            if d.as_secs_f32() > 0.5 {
                info.duration = Some(d);
            }
        }
        let src = EqSource::new(dec, self.eq.clone());
        self.close_live();
        self.live = None;
        self.connecting = None;
        let p = self.player.as_ref().expect("player ready");
        p.clear();
        p.append(src);
        p.play();
        self.apply_volume();
        self.eq.clear_levels();
        self.track = Some(info);
        self.stopped = false;
        Ok(())
    }

    /// Start playing a connected radio station.
    pub fn load_live(&mut self, conn: crate::radio::Connected, station: crate::radio::Station) -> Result<(), String> {
        self.error = None;
        self.connecting = None;
        if let Err(e) = self.ensure_output() {
            conn.handle.close();
            return Err(e);
        }
        self.close_live();
        let src = EqSource::new(conn.decoder, self.eq.clone());
        let p = self.player.as_ref().expect("player ready");
        p.clear();
        p.append(src);
        p.play();
        self.apply_volume();
        self.eq.clear_levels();
        self.track = None;
        self.live = Some(LiveInfo { station, handle: conn.handle, codec: conn.codec });
        self.stopped = false;
        Ok(())
    }

    /// True when a radio station is loaded (playing or stopped).
    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    /// Stop the download of the radio station, if one runs.
    fn close_live(&self) {
        if let Some(l) = &self.live {
            l.handle.close();
        }
    }

    pub fn is_playing(&self) -> bool {
        !self.stopped && self.player.as_ref().is_some_and(|p| !p.is_paused())
    }

    pub fn has_track(&self) -> bool {
        self.track.is_some()
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// Pause or resume. Returns false when the track must be loaded again.
    pub fn toggle(&mut self) -> bool {
        if self.stopped {
            return false;
        }
        if self.live.is_some() {
            // a live stream can't wait: pause means stop, play connects again
            self.stop();
            return true;
        }
        if let Some(p) = &self.player {
            if p.is_paused() {
                p.play();
            } else {
                p.pause();
            }
        }
        true
    }

    pub fn stop(&mut self) {
        self.close_live();
        // also cancels a station that is still connecting (the app checks this)
        self.connecting = None;
        if let Some(p) = &self.player {
            p.clear();
        }
        self.stopped = true;
        self.eq.clear_levels();
    }

    /// Forget the track completely, e.g. when its file was deleted.
    pub fn unload(&mut self) {
        self.stop();
        self.track = None;
        self.live = None;
    }

    pub fn position(&self) -> Duration {
        if self.stopped {
            return Duration::ZERO;
        }
        self.player.as_ref().map(|p| p.get_pos()).unwrap_or_default()
    }

    pub fn seek(&mut self, pos: Duration) {
        if let Some(p) = &self.player {
            if !self.stopped {
                if let Err(e) = p.try_seek(pos) {
                    self.error = Some(tf!("Springen nicht möglich: {}", "Cannot seek: {}", e));
                }
            }
        }
    }

    /// True once when the track has played to its end.
    pub fn finished(&mut self) -> bool {
        if !self.stopped {
            if let Some(l) = &self.live {
                // a radio stream only ends when the connection breaks
                if self.player.as_ref().is_some_and(|p| p.empty()) {
                    let why = l.handle.error().unwrap_or_else(|| t("Der Sender hat die Verbindung beendet", "The station closed the connection").into());
                    self.stop();
                    self.error = Some(why);
                }
                return false;
            }
        }
        if self.stopped || self.track.is_none() {
            return false;
        }
        if self.player.as_ref().is_some_and(|p| p.empty()) {
            self.stopped = true;
            self.eq.clear_levels();
            return true;
        }
        false
    }

    /// Where to go next in the play list. `auto` means the track just ended.
    pub fn next_pos(&mut self, auto: bool) -> Option<usize> {
        let n = self.queue.len();
        if n == 0 {
            return None;
        }
        if auto && self.settings.repeat == Repeat::One {
            return Some(self.queue_pos);
        }
        let next = if self.settings.shuffle && n > 1 {
            loop {
                let r = (self.rand() % n as u64) as usize;
                if r != self.queue_pos {
                    break Some(r);
                }
            }
        } else if self.queue_pos + 1 < n {
            Some(self.queue_pos + 1)
        } else if self.settings.repeat == Repeat::All {
            Some(0)
        } else {
            None
        };
        if next.is_some() {
            self.history.push(self.queue_pos);
            if self.history.len() > 500 {
                self.history.remove(0);
            }
        }
        next
    }

    /// Where "back" goes. None means: start the current track over.
    pub fn prev_pos(&mut self) -> Option<usize> {
        if self.position() > Duration::from_secs(3) || self.queue.is_empty() {
            return None;
        }
        if self.settings.shuffle {
            if let Some(p) = self.history.pop() {
                return Some(p.min(self.queue.len() - 1));
            }
        }
        if self.queue_pos > 0 {
            Some(self.queue_pos - 1)
        } else if self.settings.repeat == Repeat::All {
            Some(self.queue.len() - 1)
        } else {
            None
        }
    }

    pub fn set_queue(&mut self, queue: Vec<PathBuf>, pos: usize) {
        self.queue = queue;
        self.queue_pos = pos.min(self.queue.len().saturating_sub(1));
        self.history.clear();
    }

    /// Files were moved: follow them.
    pub fn remap(&mut self, moved: &std::collections::HashMap<PathBuf, PathBuf>) {
        for p in &mut self.queue {
            if let Some(to) = moved.get(p) {
                *p = to.clone();
            }
        }
        if let Some(tr) = &mut self.track {
            if let Some(to) = moved.get(&tr.path) {
                tr.path = to.clone();
            }
        }
    }

    /// Files were deleted: drop them from the play list.
    pub fn forget(&mut self, gone: &std::collections::HashSet<PathBuf>) {
        let current = self.queue.get(self.queue_pos).cloned();
        self.queue.retain(|p| !gone.contains(p));
        self.history.clear();
        if let Some(c) = current {
            self.queue_pos = self.queue.iter().position(|p| *p == c).unwrap_or(0);
        }
        if self.track.as_ref().is_some_and(|t| gone.contains(&t.path)) {
            self.unload();
        }
    }

    // ------------------------------------------------------------ window part

    pub fn ui(&mut self, ui: &mut egui::Ui) -> Vec<Cmd> {
        let mut cmds = Vec::new();
        let playing = self.is_playing();
        if playing {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        // smooth the measured levels for the display
        let (target, peaks) = if playing { (self.eq.levels(), self.eq.peaks()) } else { ([0.0; 10], [0.0; 2]) };
        let mut moving = false;
        for i in 0..10 {
            let s = &mut self.shown[i];
            *s = if target[i] > *s { *s + (target[i] - *s) * 0.6 } else { (*s - 0.025).max(target[i]) };
            moving |= *s > 0.001;
        }
        for c in 0..2 {
            let s = &mut self.shown_peak[c];
            *s = if peaks[c] > *s { peaks[c] } else { (*s - 0.03).max(peaks[c]) };
            moving |= *s > 0.001;
        }
        if moving && !playing {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }

        let full = ui.available_width();
        let h = 132.0;
        let left_w = (full * 0.27).clamp(250.0, 400.0);
        let eq_w = if self.settings.show_eq { (full * 0.36).clamp(380.0, 520.0) } else { 0.0 };
        let gap = 18.0;
        let mid_w = (full - left_w - eq_w - gap * if self.settings.show_eq { 2.0 } else { 1.0 }).max(240.0);

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(vec2(left_w, h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_size(vec2(left_w, h));
                self.now_playing(ui, &mut cmds);
            });
            ui.add_space(gap);
            ui.allocate_ui_with_layout(vec2(mid_w, h), egui::Layout::top_down(egui::Align::Center), |ui| {
                ui.set_min_size(vec2(mid_w, h));
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                self.controls(ui, &mut cmds);
            });
            if self.settings.show_eq {
                ui.add_space(gap);
                ui.allocate_ui_with_layout(vec2(eq_w, h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                    ui.set_min_size(vec2(eq_w, h));
                    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                    self.equalizer(ui);
                });
            }
        });
        cmds
    }

    fn now_playing(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        ui.spacing_mut().item_spacing = vec2(theme::SP12, 2.0);
        // cover: a gradient tile with the donkey and small live bars
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(104.0), Sense::hover());
        let p = ui.painter().clone();
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(rect.left_top(), theme::COVER_TOP);
        mesh.colored_vertex(rect.right_top(), theme::COVER_SIDE);
        mesh.colored_vertex(rect.right_bottom(), theme::COVER_BOTTOM);
        mesh.colored_vertex(rect.left_bottom(), theme::COVER_BOTTOM);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        p.add(egui::Shape::mesh(mesh));
        if let Some(cover) = &self.cover {
            // the donkey from the logo
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            p.image(cover.id(), rect, uv, Color32::WHITE);
            let strip = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 34.0), rect.max);
            p.rect_filled(strip, CornerRadius { nw: 0, ne: 0, sw: 6, se: 6 }, Color32::from_black_alpha(150));
        } else {
            let note_c = if self.track.is_some() { TEXT } else { FAINT };
            theme::paint_icon(&p, Rect::from_center_size(rect.center() - vec2(0.0, 10.0), Vec2::splat(40.0)), theme::Icon::Music, note_c);
        }
        p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
        let bw = (rect.width() - 20.0) / 10.0;
        for i in 0..10 {
            let lv = self.shown[i].max(0.04);
            let x = rect.left() + 10.0 + i as f32 * bw;
            let bh = 22.0 * lv;
            let r = Rect::from_min_max(pos2(x + 1.0, rect.bottom() - 8.0 - bh), pos2(x + bw - 1.0, rect.bottom() - 8.0));
            p.rect_filled(r, 1.0, BLUE_LIGHT.gamma_multiply(0.9));
        }

        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width());
            ui.add_space(theme::SP4);
            let loaded = self.track.is_some() || self.live.is_some();
            let (state, c) = if self.connecting.is_some() {
                (t("●  VERBINDE …", "●  CONNECTING …"), theme::YELLOW)
            } else if self.is_playing() && self.live.is_some() {
                (t("●  LIVE-RADIO", "●  LIVE RADIO"), theme::GREEN)
            } else if self.is_playing() {
                (t("●  JETZT LÄUFT", "●  NOW PLAYING"), theme::GREEN)
            } else if loaded && !self.stopped {
                (t("●  PAUSIERT", "●  PAUSED"), MUTED)
            } else if loaded {
                (t("●  GESTOPPT", "●  STOPPED"), FAINT)
            } else {
                ("●  PLAYER", FAINT)
            };
            ui.label(RichText::new(state).font(theme::bold_font(11.0)).color(c));
            ui.add_space(2.0);
            if let Some(name) = &self.connecting {
                ui.add(egui::Label::new(RichText::new(name).font(theme::bold_font(17.0)).color(TEXT)).truncate());
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(BLUE_LIGHT));
                    ui.label(RichText::new(t("Sender wird verbunden", "Connecting to the station")).size(13.0).color(MUTED));
                });
            } else if let Some(l) = &self.live {
                let r = ui
                    .add(egui::Label::new(RichText::new(&l.station.name).font(theme::bold_font(17.0)).color(TEXT)).truncate().sense(Sense::click()))
                    .on_hover_text(t("In der Senderliste zeigen", "Show in the station list"));
                if r.clicked() {
                    cmds.push(Cmd::ShowInList);
                }
                let song = l.handle.title();
                if !song.is_empty() && !self.stopped {
                    ui.add(egui::Label::new(RichText::new(song).size(14.0).color(TEXT)).truncate());
                }
                let genres = l.station.genres();
                if !genres.is_empty() {
                    ui.add(egui::Label::new(RichText::new(genres).size(13.0).color(MUTED)).truncate());
                }
                let mut tech = format!("RADIO · {}", l.codec);
                if l.station.bitrate > 0 {
                    tech.push_str(&format!(" · {} kbit/s", l.station.bitrate));
                }
                if !l.station.countrycode.is_empty() {
                    tech.push_str(&format!(" · {}", l.station.countrycode));
                }
                ui.add(egui::Label::new(RichText::new(tech).monospace().size(11.5).color(FAINT)).truncate());
            } else {
                match &self.track {
                    Some(tr) => {
                        let title = if tr.title.is_empty() {
                            tr.path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
                        } else {
                            tr.title.clone()
                        };
                        let r = ui
                            .add(egui::Label::new(RichText::new(title).font(theme::bold_font(17.0)).color(TEXT)).truncate().sense(Sense::click()))
                            .on_hover_text(t("In der Liste zeigen", "Show in the list"));
                        if r.clicked() {
                            cmds.push(Cmd::ShowInList);
                        }
                        let artist = if tr.artist.is_empty() { t("Unbekannter Interpret", "Unknown artist").to_string() } else { tr.artist.clone() };
                        ui.add(egui::Label::new(RichText::new(artist).size(14.0).color(TEXT)).truncate());
                        if !tr.album.is_empty() {
                            ui.add(egui::Label::new(RichText::new(&tr.album).size(13.0).color(MUTED)).truncate());
                        }
                        let mut tech = tr.ext.to_uppercase();
                        if let Some(b) = tr.bitrate {
                            tech.push_str(&format!(" · {b} kbit/s"));
                        }
                        if !self.queue.is_empty() {
                            tech.push_str(&tf!(" · Titel {} / {}", " · track {} / {}", self.queue_pos + 1, self.queue.len()));
                        }
                        ui.add(egui::Label::new(RichText::new(tech).monospace().size(11.5).color(FAINT)).truncate());
                    }
                    None => {
                        ui.label(RichText::new(t("Nichts in Wiedergabe", "Nothing playing")).font(theme::bold_font(17.0)).color(TEXT));
                        ui.add(
                            egui::Label::new(
                                RichText::new(t(
                                    "Doppelklick auf einen Song in der Liste – oder den blauen Knopf bzw. die Leertaste drücken, um die Auswahl abzuspielen.",
                                    "Double-click a song in the list – or press the blue button or the space bar to play the selection.",
                                ))
                                .size(12.5)
                                .color(MUTED),
                            )
                            .wrap(),
                        );
                    }
                }
            }
            if let Some(e) = &self.error {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SP4;
                    theme::icon(ui, theme::Icon::Warn, theme::RED);
                    ui.add(egui::Label::new(RichText::new(e).size(12.0).color(theme::RED)).truncate());
                });
            }
        });
    }

    fn controls(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        ui.add_space(theme::SP8);
        // transport buttons, centred
        let bw = 34.0;
        let big = 50.0;
        let row_w = bw * 6.0 + big + 10.0 * 6.0;
        ui.allocate_ui_with_layout(vec2(row_w, big), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let s = &mut self.settings;
            if icon_button(ui, Icon::Shuffle, bw, s.shuffle)
                .on_hover_text(if s.shuffle { t("Zufällige Reihenfolge: an", "Shuffle: on") } else { t("Zufällige Reihenfolge: aus", "Shuffle: off") })
                .clicked()
            {
                s.shuffle = !s.shuffle;
            }
            if icon_button(ui, Icon::Prev, bw, false).on_hover_text(t("Zurück", "Previous")).clicked() {
                cmds.push(Cmd::Prev);
            }
            if icon_button(ui, Icon::Stop, bw, false).on_hover_text(t("Stopp", "Stop")).clicked() {
                self.stop();
            }
            let playing = self.is_playing();
            if play_button(ui, big, playing)
                .on_hover_text(if playing { t("Pause (Leertaste)", "Pause (space)") } else { t("Abspielen (Leertaste)", "Play (space)") })
                .clicked()
            {
                cmds.push(Cmd::PlayPause);
            }
            if icon_button(ui, Icon::Next, bw, false).on_hover_text(t("Weiter", "Next")).clicked() {
                cmds.push(Cmd::Next);
            }
            let s = &mut self.settings;
            let (icon, on, tip) = match s.repeat {
                Repeat::Off => (Icon::Repeat, false, t("Wiederholen: aus", "Repeat: off")),
                Repeat::All => (Icon::Repeat, true, t("Wiederholen: ganze Liste", "Repeat: whole list")),
                Repeat::One => (Icon::RepeatOne, true, t("Wiederholen: diesen Titel", "Repeat: this track")),
            };
            if icon_button(ui, icon, bw, on).on_hover_text(tip).clicked() {
                s.repeat = match s.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
            }
            let eq_on = s.show_eq;
            if icon_button(ui, Icon::Eq, bw, eq_on).on_hover_text(t("Equalizer zeigen/verbergen", "Show/hide equalizer")).clicked() {
                s.show_eq = !s.show_eq;
            }
        });
        ui.add_space(theme::SP8);

        // seek bar with times
        let pos = self.position();
        let dur = self.track.as_ref().and_then(|t| t.duration);
        let w = ui.available_width();
        ui.allocate_ui_with_layout(vec2(w, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let shown_pos = match (self.seek_drag, dur) {
                (Some(f), Some(d)) => d.mul_f32(f),
                _ => pos,
            };
            ui.add_sized([48.0, 18.0], egui::Label::new(RichText::new(fmt_time(shown_pos)).monospace().size(12.5).color(TEXT)));
            let bar_w = (ui.available_width() - 56.0).max(60.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(bar_w, 18.0), Sense::click_and_drag());
            let frac = match dur {
                Some(d) if d.as_secs_f32() > 0.0 => (pos.as_secs_f32() / d.as_secs_f32()).clamp(0.0, 1.0),
                _ => 0.0,
            };
            let seekable = dur.is_some() && !self.stopped;
            let hover_frac = resp.hover_pos().map(|p| ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
            if seekable && (resp.dragged() || resp.drag_started()) {
                self.seek_drag = hover_frac.or(self.seek_drag);
            }
            if seekable && (resp.drag_stopped() || resp.clicked()) {
                let f = self.seek_drag.or(hover_frac).unwrap_or(frac);
                self.seek_drag = None;
                if let Some(d) = dur {
                    self.seek(d.mul_f32(f));
                }
            }
            let shown_frac = self.seek_drag.unwrap_or(frac);
            let p = ui.painter().clone();
            let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 6.0));
            p.rect_filled(track, 3.0, theme::INPUT);
            p.rect_stroke(track, 3.0, Stroke::new(1.0, LINE), egui::StrokeKind::Outside);
            let mut fill = track;
            fill.set_right(track.left() + track.width() * shown_frac);
            if fill.width() > 0.5 {
                p.rect_filled(fill, 3.0, BLUE);
            }
            if seekable {
                if let (Some(hf), Some(d)) = (hover_frac, dur) {
                    if resp.hovered() && self.seek_drag.is_none() {
                        let x = rect.left() + rect.width() * hf;
                        p.line_segment([pos2(x, track.top() - 3.0), pos2(x, track.bottom() + 3.0)], Stroke::new(1.0, MUTED));
                        resp.clone().on_hover_text_at_pointer(fmt_time(d.mul_f32(hf)));
                    }
                }
                let knob = pos2(track.left() + track.width() * shown_frac, track.center().y);
                let r = if resp.hovered() || resp.dragged() { 7.5 } else { 6.0 };
                p.circle(knob, r, TEXT, Stroke::new(2.0, BLUE));
            }
            ui.add_sized(
                [48.0, 18.0],
                egui::Label::new(
                    RichText::new(if self.live.is_some() { "LIVE".into() } else { dur.map(fmt_time).unwrap_or_else(|| "–:––".into()) })
                        .monospace()
                        .size(12.5)
                        .color(MUTED),
                ),
            );
        });
        ui.add_space(theme::SP4);

        // volume and level meter
        ui.allocate_ui_with_layout(vec2(300.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let s = &mut self.settings;
            let icon = if s.muted || s.volume <= 0.001 { Icon::Mute } else { Icon::Speaker };
            let mut changed = false;
            if icon_button(ui, icon, 24.0, false).on_hover_text(if s.muted { t("Ton an", "Unmute") } else { t("Stumm", "Mute") }).clicked() {
                s.muted = !s.muted;
                changed = true;
            }
            let (rect, resp) = ui.allocate_exact_size(vec2(120.0, 18.0), Sense::click_and_drag());
            if resp.dragged() || resp.clicked() {
                if let Some(p) = resp.interact_pointer_pos() {
                    s.volume = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    s.muted = false;
                    changed = true;
                }
            }
            let scroll = if resp.hovered() { ui.input(|i| i.smooth_scroll_delta.y) } else { 0.0 };
            if scroll != 0.0 {
                s.volume = (s.volume + scroll / 600.0).clamp(0.0, 1.0);
                s.muted = false;
                changed = true;
            }
            let p = ui.painter().clone();
            let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 5.0));
            p.rect_filled(track, 2.5, theme::INPUT);
            p.rect_stroke(track, 2.5, Stroke::new(1.0, LINE), egui::StrokeKind::Outside);
            let v = if s.muted { 0.0 } else { s.volume };
            let mut fill = track;
            fill.set_right(track.left() + track.width() * v);
            if fill.width() > 0.5 {
                p.rect_filled(fill, 2.5, if s.muted { FAINT } else { BLUE_LIGHT });
            }
            p.circle(pos2(fill.right(), track.center().y), 5.0, TEXT, Stroke::NONE);
            ui.label(RichText::new(format!("{:>3} %", (v * 100.0).round() as i32)).monospace().size(12.0).color(MUTED));
            // stereo level
            let (mr, _) = ui.allocate_exact_size(vec2(64.0, 12.0), Sense::hover());
            for c in 0..2 {
                let y = mr.top() + c as f32 * 7.0;
                let bar = Rect::from_min_size(pos2(mr.left(), y), vec2(mr.width(), 5.0));
                p.rect_filled(bar, 1.0, theme::INPUT);
                let lv = self.shown_peak[c].clamp(0.0, 1.0);
                let mut f = bar;
                f.set_right(bar.left() + bar.width() * lv);
                // red only when it clips
                let col = if lv > 0.97 { theme::RED } else { theme::GREEN };
                p.rect_filled(f, 1.0, col);
            }
            if changed {
                self.apply_volume();
            }
        });
    }

    fn equalizer(&mut self, ui: &mut egui::Ui) {
        // header row
        ui.horizontal(|ui| {
            let bar = Rect::from_min_size(ui.cursor().min + vec2(0.0, 8.0), vec2(3.0, 16.0));
            ui.painter().rect_filled(bar, 1.5, BLUE);
            ui.add_space(3.0 + theme::SP4);
            ui.label(RichText::new("Equalizer").font(theme::bold_font(15.0)).color(BLUE_LIGHT));
            let mut on = self.eq.enabled();
            if ui.checkbox(&mut on, t("an", "on")).on_hover_text(t("Equalizer ein-/ausschalten", "Turn the equalizer on/off")).changed() {
                self.eq.set_enabled(on);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme::SP4;
                if ui.add(theme::icon_button(theme::Icon::Reset)).on_hover_text(t("Alles auf 0 dB", "Everything to 0 dB")).clicked() {
                    self.apply_preset(0);
                }
                let name = match self.settings.preset {
                    Some(i) => preset_name(i),
                    None => t("Eigene Einstellung", "Custom"),
                };
                egui::ComboBox::from_id_salt("eq_preset").width(150.0).selected_text(name).show_ui(ui, |ui| {
                    for i in 0..PRESETS.len() {
                        if ui.selectable_label(self.settings.preset == Some(i), preset_name(i)).clicked() {
                            self.apply_preset(i);
                        }
                    }
                });
            });
        });

        // fader area
        let size = vec2(ui.available_width(), ui.available_height().max(80.0));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let enabled = self.eq.enabled();
        let label_h = 14.0;
        let pre_w = 40.0;
        let area = Rect::from_min_max(pos2(rect.left() + pre_w + 6.0, rect.top() + 2.0), pos2(rect.right() - 26.0, rect.bottom() - label_h));
        let pre_area = Rect::from_min_max(pos2(rect.left(), area.top()), pos2(rect.left() + pre_w, area.bottom()));
        let p = ui.painter().clone();
        for a in [area, pre_area] {
            p.rect_filled(a.expand(2.0), 6.0, theme::INPUT);
            p.rect_stroke(a.expand(2.0), 6.0, Stroke::new(1.0, LINE), egui::StrokeKind::Outside);
        }
        let db_y = |db: f32| area.center().y - (db / MAX_DB) * (area.height() / 2.0 - 6.0);
        let off = FAINT;
        // grid
        for db in [-12.0, -6.0, 0.0, 6.0, 12.0] {
            let y = db_y(db);
            let c = if db == 0.0 { LINE } else { theme::EQ_GRID };
            p.line_segment([pos2(area.left(), y), pos2(area.right(), y)], Stroke::new(1.0, c));
            let txt = if db > 0.0 { format!("+{db:.0}") } else { format!("{db:.0}") };
            p.text(pos2(area.right() + 4.0, y), egui::Align2::LEFT_CENTER, txt, FontId::monospace(9.5), FAINT);
        }
        let col_w = area.width() / 10.0;
        // live spectrum behind the faders
        for i in 0..10 {
            let lv = self.shown[i];
            if lv > 0.01 {
                let x0 = area.left() + i as f32 * col_w;
                let r = Rect::from_min_max(pos2(x0 + col_w * 0.18, area.bottom() - area.height() * lv), pos2(x0 + col_w * 0.82, area.bottom()));
                p.rect_filled(r, 2.0, BLUE.gamma_multiply(0.3));
                p.line_segment([pos2(r.left(), r.top()), pos2(r.right(), r.top())], Stroke::new(1.5, BLUE_LIGHT.gamma_multiply(0.5)));
            }
        }
        // response curve
        let gains = self.eq.gains();
        let preamp = self.eq.preamp();
        let mut pts: Vec<Pos2> = Vec::with_capacity(120);
        let steps = 110;
        for k in 0..=steps {
            let x = area.left() + area.width() * k as f32 / steps as f32;
            // column centres sit at the band frequencies (octaves apart)
            let oct = (x - area.left()) / col_w - 0.5;
            let f = (BANDS[0] * 2f32.powf(oct)).clamp(15.0, 22_000.0);
            let db = curve_db(&gains, preamp, f).clamp(-MAX_DB * 1.4, MAX_DB * 1.4);
            pts.push(pos2(x, db_y(db).clamp(area.top(), area.bottom())));
        }
        let curve_c = if enabled { BLUE_LIGHT } else { off };
        p.add(egui::Shape::line(pts, Stroke::new(2.0, curve_c.gamma_multiply(0.8))));

        // band faders
        let mut changed_any = false;
        for i in 0..10 {
            let x0 = area.left() + i as f32 * col_w;
            let col = Rect::from_min_max(pos2(x0, area.top()), pos2(x0 + col_w, area.bottom()));
            let id = ui.make_persistent_id(("eq_band", i));
            let resp = ui.interact(col, id, Sense::click_and_drag());
            let mut g = gains[i];
            if resp.double_clicked() {
                g = 0.0;
            } else if resp.dragged() || resp.clicked() {
                if let Some(pp) = resp.interact_pointer_pos() {
                    let v = (area.center().y - pp.y) / (area.height() / 2.0 - 6.0) * MAX_DB;
                    g = (v * 2.0).round() / 2.0;
                }
            }
            if resp.hovered() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 {
                    g += scroll.signum() * 0.5;
                }
            }
            g = g.clamp(-MAX_DB, MAX_DB);
            if (g - gains[i]).abs() > 0.001 {
                self.eq.set_gain(i, g);
                changed_any = true;
            }
            let cx = col.center().x;
            p.line_segment([pos2(cx, area.top() + 4.0), pos2(cx, area.bottom() - 4.0)], Stroke::new(2.0, theme::EQ_SLOT));
            let (y0, y1) = (db_y(0.0), db_y(g));
            let fill_c = if !enabled { off } else if g >= 0.0 { BLUE_LIGHT } else { BLUE };
            p.line_segment([pos2(cx, y0), pos2(cx, y1)], Stroke::new(3.0, fill_c));
            let hot = resp.hovered() || resp.dragged();
            let knob = Rect::from_center_size(pos2(cx, y1), vec2((col_w * 0.62).min(22.0), if hot { 9.0 } else { 7.0 }));
            p.rect_filled(knob, 2.0, if enabled { TEXT } else { off });
            if hot {
                p.rect_stroke(knob, 2.0, Stroke::new(1.5, BLUE_LIGHT), egui::StrokeKind::Outside);
                resp.on_hover_text_at_pointer(format!(
                    "{} Hz: {}{:.1} dB\n{}",
                    BAND_LABELS[i],
                    if g > 0.0 { "+" } else { "" },
                    g,
                    t("Ziehen, Mausrad, Doppelklick = 0", "Drag, scroll, double-click = 0")
                ));
            }
            p.text(pos2(cx, rect.bottom() - label_h / 2.0), egui::Align2::CENTER_CENTER, BAND_LABELS[i], FontId::monospace(10.0), if hot { TEXT } else { FAINT });
        }

        // pre-amp fader
        {
            let id = ui.make_persistent_id("eq_pre");
            let resp = ui.interact(pre_area, id, Sense::click_and_drag());
            let mut g = preamp;
            if resp.double_clicked() {
                g = 0.0;
            } else if resp.dragged() || resp.clicked() {
                if let Some(pp) = resp.interact_pointer_pos() {
                    let v = (area.center().y - pp.y) / (area.height() / 2.0 - 6.0) * MAX_DB;
                    g = (v * 2.0).round() / 2.0;
                }
            }
            if resp.hovered() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 {
                    g += scroll.signum() * 0.5;
                }
            }
            g = g.clamp(-MAX_DB, MAX_DB);
            if (g - preamp).abs() > 0.001 {
                self.eq.set_preamp(g);
            }
            let cx = pre_area.center().x;
            p.line_segment([pos2(cx, pre_area.top() + 4.0), pos2(cx, pre_area.bottom() - 4.0)], Stroke::new(2.0, theme::EQ_SLOT));
            let y1 = db_y(g);
            p.line_segment([pos2(cx, db_y(0.0)), pos2(cx, y1)], Stroke::new(3.0, if enabled { BLUE_LIGHT } else { off }));
            let hot = resp.hovered() || resp.dragged();
            let knob = Rect::from_center_size(pos2(cx, y1), vec2(22.0, if hot { 9.0 } else { 7.0 }));
            p.rect_filled(knob, 2.0, if enabled { TEXT } else { off });
            if hot {
                p.rect_stroke(knob, 2.0, Stroke::new(1.5, BLUE_LIGHT), egui::StrokeKind::Outside);
                resp.on_hover_text_at_pointer(format!(
                    "{}: {}{:.1} dB\n{}",
                    t("Vorverstärkung", "Pre-amp"),
                    if g > 0.0 { "+" } else { "" },
                    g,
                    t("Senken, wenn es bei starker Anhebung verzerrt", "Lower it if strong boosts distort")
                ));
            }
            p.text(pos2(cx, rect.bottom() - label_h / 2.0), egui::Align2::CENTER_CENTER, "PRE", FontId::monospace(10.0), if hot { TEXT } else { FAINT });
        }

        if changed_any {
            self.settings.preset = None;
        }
    }

    pub fn apply_preset(&mut self, i: usize) {
        let Some(pr) = PRESETS.get(i) else { return };
        for (b, g) in pr.gains.iter().enumerate() {
            self.eq.set_gain(b, *g);
        }
        // leave headroom for strong boosts
        let max = pr.gains.iter().cloned().fold(0.0f32, f32::max);
        self.eq.set_preamp(-(max * 0.5).round());
        self.settings.preset = Some(i);
    }
}

fn preset_name(i: usize) -> &'static str {
    PRESETS.get(i).map(|p| t(p.de, p.en)).unwrap_or("")
}

pub fn fmt_time(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

// ------------------------------------------------------------ drawn buttons

#[derive(Clone, Copy)]
enum Icon {
    Prev,
    Next,
    Stop,
    Shuffle,
    Repeat,
    RepeatOne,
    Eq,
    Speaker,
    Mute,
}

/// A round transport button with a drawn symbol; `on` marks a switched-on mode.
fn icon_button(ui: &mut egui::Ui, icon: Icon, size: f32, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let p = ui.painter();
    let hot = resp.hovered();
    let down = resp.is_pointer_button_down_on();
    if down {
        p.circle_filled(rect.center(), size / 2.0, theme::PRESSED);
    } else if hot {
        p.circle_filled(rect.center(), size / 2.0, theme::RAISED);
    } else if on {
        p.circle_filled(rect.center(), size / 2.0, theme::SELECT.gamma_multiply(0.6));
    }
    if resp.has_focus() {
        p.circle_stroke(rect.center(), size / 2.0 + 1.5, Stroke::new(1.5, BLUE_LIGHT));
    }
    let c = if on { BLUE_LIGHT } else if hot { Color32::WHITE } else { TEXT };
    let s = size / 34.0;
    let cen = rect.center();
    let st = Stroke::new(2.0 * s.max(0.8), c);
    let tri = |p: &egui::Painter, tip: Pos2, dir: f32, w: f32, h: f32| {
        p.add(egui::Shape::convex_polygon(
            vec![pos2(tip.x - dir * w, tip.y - h / 2.0), tip, pos2(tip.x - dir * w, tip.y + h / 2.0)],
            c,
            Stroke::NONE,
        ));
    };
    match icon {
        Icon::Prev => {
            p.rect_filled(Rect::from_center_size(cen - vec2(7.0 * s, 0.0), vec2(2.5 * s, 12.0 * s)), 0.5, c);
            tri(p, cen - vec2(5.5 * s, 0.0), -1.0, 11.0 * s, 12.0 * s);
        }
        Icon::Next => {
            p.rect_filled(Rect::from_center_size(cen + vec2(7.0 * s, 0.0), vec2(2.5 * s, 12.0 * s)), 0.5, c);
            tri(p, cen + vec2(5.5 * s, 0.0), 1.0, 11.0 * s, 12.0 * s);
        }
        Icon::Stop => {
            p.rect_filled(Rect::from_center_size(cen, vec2(11.0 * s, 11.0 * s)), 1.5, c);
        }
        Icon::Shuffle => {
            let (l, r, u, d) = (cen.x - 8.0 * s, cen.x + 7.0 * s, cen.y - 5.0 * s, cen.y + 5.0 * s);
            p.line_segment([pos2(l, d), pos2(r - 2.0 * s, u)], st);
            p.line_segment([pos2(l, u), pos2(r - 2.0 * s, d)], st);
            tri(p, pos2(r + 2.0 * s, u), 1.0, 5.0 * s, 7.0 * s);
            tri(p, pos2(r + 2.0 * s, d), 1.0, 5.0 * s, 7.0 * s);
        }
        Icon::Repeat | Icon::RepeatOne => {
            let r = Rect::from_center_size(cen, vec2(16.0 * s, 10.0 * s));
            p.rect_stroke(r, 3.0 * s, st, egui::StrokeKind::Middle);
            // arrow heads: top edge points right, bottom edge points left
            tri(p, pos2(cen.x + 3.0 * s, r.top()), 1.0, 5.0 * s, 7.0 * s);
            tri(p, pos2(cen.x - 3.0 * s, r.bottom()), -1.0, 5.0 * s, 7.0 * s);
            if matches!(icon, Icon::RepeatOne) {
                p.text(cen, egui::Align2::CENTER_CENTER, "1", FontId::proportional(9.5 * s.max(1.0)), c);
            }
        }
        Icon::Eq => {
            for (k, h) in [(-6.0, 0.35), (-2.0, -0.4), (2.0, 0.2), (6.0, -0.1)] {
                let x = cen.x + k * s;
                p.line_segment([pos2(x, cen.y - 7.0 * s), pos2(x, cen.y + 7.0 * s)], Stroke::new(1.2, c.gamma_multiply(0.6)));
                p.rect_filled(Rect::from_center_size(pos2(x, cen.y + h * 14.0 * s), vec2(4.0 * s, 2.5 * s)), 0.5, c);
            }
        }
        Icon::Speaker | Icon::Mute => {
            let body = vec![
                pos2(cen.x - 7.0 * s, cen.y - 3.0 * s),
                pos2(cen.x - 3.0 * s, cen.y - 3.0 * s),
                pos2(cen.x + 2.0 * s, cen.y - 7.0 * s),
                pos2(cen.x + 2.0 * s, cen.y + 7.0 * s),
                pos2(cen.x - 3.0 * s, cen.y + 3.0 * s),
                pos2(cen.x - 7.0 * s, cen.y + 3.0 * s),
            ];
            p.add(egui::Shape::convex_polygon(body, c, Stroke::NONE));
            let thin = Stroke::new(1.5, c);
            if matches!(icon, Icon::Mute) {
                p.line_segment([pos2(cen.x + 5.0 * s, cen.y - 3.5 * s), pos2(cen.x + 11.0 * s, cen.y + 3.5 * s)], thin);
                p.line_segment([pos2(cen.x + 5.0 * s, cen.y + 3.5 * s), pos2(cen.x + 11.0 * s, cen.y - 3.5 * s)], thin);
            } else {
                p.line_segment([pos2(cen.x + 5.0 * s, cen.y - 3.0 * s), pos2(cen.x + 6.5 * s, cen.y)], thin);
                p.line_segment([pos2(cen.x + 6.5 * s, cen.y), pos2(cen.x + 5.0 * s, cen.y + 3.0 * s)], thin);
                p.line_segment([pos2(cen.x + 8.0 * s, cen.y - 6.0 * s), pos2(cen.x + 10.5 * s, cen.y)], thin);
                p.line_segment([pos2(cen.x + 10.5 * s, cen.y), pos2(cen.x + 8.0 * s, cen.y + 6.0 * s)], thin);
            }
        }
    }
    if on {
        p.circle_filled(pos2(cen.x, rect.bottom() - 1.0), 2.0, BLUE_LIGHT);
    }
    resp
}

/// Small green play / pause mark for the list row that is playing.
pub fn state_icon(ui: &mut egui::Ui, playing: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    let icon = if playing { theme::Icon::Play } else { theme::Icon::Pause };
    theme::paint_icon(ui.painter(), rect, icon, theme::GREEN);
    resp
}

/// The big round play button: blue like every main action.
fn play_button(ui: &mut egui::Ui, size: f32, playing: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let p = ui.painter();
    let c = rect.center();
    let fill = if resp.is_pointer_button_down_on() {
        theme::BLUE_PRESSED
    } else if resp.hovered() {
        theme::BLUE_HOVER
    } else {
        BLUE
    };
    p.circle_filled(c, size / 2.0, fill);
    if resp.has_focus() {
        p.circle_stroke(c, size / 2.0 + 2.5, Stroke::new(1.5, BLUE_LIGHT));
    }
    let ink = Color32::WHITE;
    if playing {
        for dx in [-5.0, 5.0] {
            p.rect_filled(Rect::from_center_size(c + vec2(dx, 0.0), vec2(5.5, 18.0)), 1.0, ink);
        }
    } else {
        p.add(egui::Shape::convex_polygon(
            vec![pos2(c.x - 6.0, c.y - 10.5), pos2(c.x + 11.0, c.y), pos2(c.x - 6.0, c.y + 10.5)],
            ink,
            Stroke::NONE,
        ));
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plain sine tone as a sound source.
    struct Tone {
        f: f32,
        n: u64,
        rate: u32,
        len: u64,
    }
    impl Iterator for Tone {
        type Item = rodio::Sample;
        fn next(&mut self) -> Option<rodio::Sample> {
            if self.n >= self.len {
                return None;
            }
            let frame = self.n / 2;
            self.n += 1;
            Some((0.25 * (std::f32::consts::TAU * self.f * frame as f32 / self.rate as f32).sin()) as rodio::Sample)
        }
    }
    impl Source for Tone {
        fn current_span_len(&self) -> Option<usize> {
            None
        }
        fn channels(&self) -> rodio::ChannelCount {
            std::num::NonZero::new(2).unwrap()
        }
        fn sample_rate(&self) -> rodio::SampleRate {
            std::num::NonZero::new(self.rate).unwrap()
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    fn rms_through_eq(f: f32, setup: impl Fn(&EqShared)) -> f32 {
        let shared = Arc::new(EqShared::new());
        setup(&shared);
        let src = EqSource::new(Tone { f, n: 0, rate: 44_100, len: 44_100 * 2 }, shared);
        let out: Vec<f32> = src.map(|s| s as f32).collect();
        let tail = &out[out.len() / 2..];
        (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt()
    }

    #[test]
    fn flat_eq_leaves_sound_alone() {
        let a = rms_through_eq(1000.0, |_| {});
        let expect = 0.25 / 2f32.sqrt();
        assert!((a - expect).abs() < 0.002, "{a} vs {expect}");
    }

    #[test]
    fn band_boost_and_cut_hit_their_frequency() {
        let base = rms_through_eq(1000.0, |_| {});
        let up = rms_through_eq(1000.0, |e| e.set_gain(5, 6.0));
        let down = rms_through_eq(1000.0, |e| e.set_gain(5, -6.0));
        let db = |a: f32| 20.0 * (a / base).log10();
        assert!((db(up) - 6.0).abs() < 0.5, "boost {}", db(up));
        assert!((db(down) + 6.0).abs() < 0.5, "cut {}", db(down));
        // a bass boost barely touches 4 kHz
        let far = rms_through_eq(4000.0, |e| e.set_gain(0, 12.0));
        let far_base = rms_through_eq(4000.0, |_| {});
        assert!((20.0 * (far / far_base).log10()).abs() < 0.5);
        // switched off: no change even with gains set
        let off = rms_through_eq(1000.0, |e| {
            e.set_gain(5, 9.0);
            e.set_enabled(false);
        });
        assert!((db(off)).abs() < 0.05);
    }

    #[test]
    fn levels_are_measured() {
        let shared = Arc::new(EqShared::new());
        let src = EqSource::new(Tone { f: 125.0, n: 0, rate: 44_100, len: 44_100 }, shared.clone());
        let _ = src.count();
        let lv = shared.levels();
        assert!(lv[2] > lv[7] + 0.2, "{lv:?}");
        assert!(shared.peaks()[0] > 0.2);
    }

    #[test]
    fn curve_matches_settings() {
        let mut g = [0.0; 10];
        g[3] = 8.0;
        assert!((curve_db(&g, 0.0, 250.0) - 8.0).abs() < 0.3);
        assert!(curve_db(&g, -3.0, 16_000.0).abs() - 3.0 < 0.3);
    }

    #[test]
    fn decodes_and_seeks_a_wav_file() {
        let dir = std::env::temp_dir().join(format!("mm-player-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.wav");
        crate::model::tests::write_wav(&path, 3, 7);
        let file = File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        let dec = rodio::Decoder::builder()
            .with_data(BufReader::new(file))
            .with_byte_len(len)
            .with_seekable(true)
            .with_hint("wav")
            .build()
            .unwrap();
        let total = dec.total_duration().unwrap();
        assert!((total.as_secs_f32() - 3.0).abs() < 0.1, "{total:?}");
        let mut src = EqSource::new(dec, Arc::new(EqShared::new()));
        src.try_seek(Duration::from_secs(2)).unwrap();
        let rest = src.count() as f32;
        // about one second is left after jumping to 2 s
        let rate = 8_000.0;
        assert!(rest > rate * 0.9 && rest < rate * 1.1, "{rest}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn play_list_order() {
        let mut p = AudioPlayer::new(PlayerSettings::default());
        p.set_queue((0..3).map(|i| PathBuf::from(format!("{i}.mp3"))).collect(), 0);
        assert_eq!(p.next_pos(false), Some(1));
        p.queue_pos = 2;
        assert_eq!(p.next_pos(true), None);
        p.settings.repeat = Repeat::All;
        assert_eq!(p.next_pos(true), Some(0));
        p.settings.repeat = Repeat::One;
        assert_eq!(p.next_pos(true), Some(2));
        p.settings.repeat = Repeat::Off;
        p.settings.shuffle = true;
        for _ in 0..20 {
            let n = p.next_pos(false).unwrap();
            assert!(n != 2 && n < 3);
        }
        assert_eq!(fmt_time(Duration::from_secs(3725)), "1:02:05");
    }
}
