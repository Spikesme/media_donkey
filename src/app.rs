//! The window: sources on the left, the media list in the middle,
//! editing and moving on the right, duplicates on their own tab.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{self, Color32, RichText, Sense};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};

use crate::jobs::{self, DupGroup, DupMode, Job, Msg, Structure};
use crate::model::{self, Kind, MediaFile, TagEdit, fmt_count, fmt_date, fmt_duration, fmt_size};
use crate::i18n::{self, LangChoice, t};
use crate::player::{self, AudioPlayer, PlayerSettings, TrackInfo};
use crate::theme::{self, Btn, BtnKind, Icon, BLUE_LIGHT, CYAN, FAINT, GREEN, MAGENTA, MUTED, RED, TEXT, YELLOW};
use crate::tf;

mod cd_view;
mod lookup_view;
mod radio_view;

const SETTINGS_KEY: &str = "medien-manager-settings";

/// Start options for the player (used for checks).
#[derive(Default)]
pub struct StartPlayer {
    pub play: Option<PathBuf>,
    pub eq_preset: Option<usize>,
    /// Open this area at the start: "radio", "dups" or "cd".
    pub tab: Option<String>,
    /// Fill the CD area and the tag review with sample data (for checks).
    pub demo: bool,
    /// Select this many rows of the list at the start (for checks).
    pub select: usize,
    /// Open the settings window at the start (for checks).
    pub settings: bool,
    /// Show a running sample task in the status bar (for checks).
    pub busy: bool,
    /// Window size asked for on the command line (wins over the remembered one).
    pub size: Option<[f32; 2]>,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    drives_on: Vec<PathBuf>,
    folders: Vec<PathBuf>,
    audio: bool,
    video: bool,
    skip_system: bool,
    dest: String,
    structure: Structure,
    dup_mode: DupMode,
    rip_dest: String,
    rip_format: crate::encode::Format,
    rip_online: bool,
    rip_eject: bool,
    lang: LangChoice,
    player: PlayerSettings,
    radio: crate::radio::RadioSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            drives_on: Vec::new(),
            folders: Vec::new(),
            audio: true,
            video: true,
            skip_system: true,
            dest: String::new(),
            structure: Structure::ArtistAlbum,
            dup_mode: DupMode::Content,
            rip_dest: String::new(),
            rip_format: crate::encode::Format::Mp3_320,
            rip_online: true,
            rip_eject: false,
            lang: LangChoice::Auto,
            player: PlayerSettings::default(),
            radio: crate::radio::RadioSettings::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Library,
    Radio,
    Duplicates,
    Cd,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KindFilter {
    All,
    Audio,
    Video,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TagFilter {
    All,
    Incomplete,
    NoTitle,
    NoArtist,
    NoAlbum,
    NoGenre,
    Complete,
    Unreadable,
}

impl TagFilter {
    const ALL: [TagFilter; 8] = [
        TagFilter::All,
        TagFilter::Incomplete,
        TagFilter::NoTitle,
        TagFilter::NoArtist,
        TagFilter::NoAlbum,
        TagFilter::NoGenre,
        TagFilter::Complete,
        TagFilter::Unreadable,
    ];

    fn label(self) -> &'static str {
        match self {
            TagFilter::All => t("Alle Dateien", "All files"),
            TagFilter::Incomplete => t("Nur unvollständige Tags", "Incomplete tags only"),
            TagFilter::NoTitle => t("Ohne Titel", "No title"),
            TagFilter::NoArtist => t("Ohne Interpret", "No artist"),
            TagFilter::NoAlbum => t("Ohne Album", "No album"),
            TagFilter::NoGenre => t("Ohne Genre", "No genre"),
            TagFilter::Complete => t("Nur vollständige Tags", "Complete tags only"),
            TagFilter::Unreadable => t("Tags nicht lesbar", "Tags unreadable"),
        }
    }

    fn matches(self, f: &MediaFile) -> bool {
        let music = f.kind == Kind::Audio;
        match self {
            TagFilter::All => true,
            TagFilter::Incomplete => {
                music
                    && (f.title.is_empty()
                        || f.artist.is_empty()
                        || f.album.is_empty()
                        || f.genre.is_empty()
                        || f.tag_error.is_some())
            }
            TagFilter::NoTitle => music && f.title.is_empty(),
            TagFilter::NoArtist => music && f.artist.is_empty(),
            TagFilter::NoAlbum => music && f.album.is_empty(),
            TagFilter::NoGenre => music && f.genre.is_empty(),
            TagFilter::Complete => {
                music && !f.title.is_empty() && !f.artist.is_empty() && !f.album.is_empty() && !f.genre.is_empty()
            }
            TagFilter::Unreadable => music && f.tag_error.is_some(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Col {
    Title,
    Artist,
    Album,
    Genre,
    Duration,
    Size,
    Format,
    Folder,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Ok,
    Info,
    Warn,
    Error,
}

struct LogLine {
    level: Level,
    text: String,
}

#[derive(Default)]
struct Field {
    value: String,
    mixed: bool,
    dirty: bool,
}

#[derive(Default)]
struct Editor {
    version: u64,
    targets: Vec<PathBuf>,
    fields: [Field; 4],
}

enum Confirm {
    Trash(Vec<PathBuf>),
    /// Delete for good, without the recycle bin.
    Delete(Vec<PathBuf>),
}

enum RowAction {
    Click { pos: usize, ctrl: bool, shift: bool },
    Toggle(usize),
    Open(usize),
    Play(usize),
    Lookup(usize),
    LookupFolder(usize),
    Reveal(usize),
    CopyPath,
    Trash(usize),
}

struct Shot {
    path: PathBuf,
    requested: bool,
    image: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
}

pub struct App {
    settings: Settings,
    drives: Vec<PathBuf>,
    files: Vec<MediaFile>,
    index: HashMap<PathBuf, usize>,
    view: Vec<usize>,
    view_dirty: bool,
    view_time: Instant,
    filter: String,
    kind_filter: KindFilter,
    tag_filter: TagFilter,
    sort: Col,
    sort_asc: bool,
    sel_version: u64,
    anchor: Option<usize>,
    editor: Editor,
    tab: Tab,
    job: Option<Job>,
    scan_seen: HashSet<PathBuf>,
    log: Vec<LogLine>,
    show_log: bool,
    show_settings: bool,
    dups: Vec<DupGroup>,
    dup_marked: HashSet<PathBuf>,
    dups_searched: bool,
    dup_scope: KindFilter,
    confirm: Option<Confirm>,
    library_dirty: bool,
    cache_path: Option<PathBuf>,
    shot: Option<Shot>,
    frame: u64,
    player: AudioPlayer,
    /// Scroll the library list to this row once.
    scroll_to: Option<usize>,
    logo: Option<theme::Logo>,
    cd: cd_view::CdState,
    lookup: Option<lookup_view::Review>,
    radio: radio_view::RadioState,
    /// The running task is only a sample for a picture.
    demo_busy: bool,
    start_size: Option<[f32; 2]>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<PathBuf>, scan: Option<PathBuf>, lang: Option<LangChoice>, start: StartPlayer) -> Self {
        if screenshot.is_some() {
            // pictures start from a fresh layout, not from remembered column widths and scroll positions
            cc.egui_ctx.memory_mut(|m| *m = egui::Memory::default());
        }
        theme::apply(&cc.egui_ctx);
        let logo = theme::Logo::load(&cc.egui_ctx);
        let settings: Settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, SETTINGS_KEY))
            .unwrap_or_default();
        i18n::apply(lang.unwrap_or(settings.lang));
        let drives = jobs::list_drives();
        let cache_path = eframe::storage_dir(crate::APP_ID).map(|d| d.join("bibliothek.json"));
        let mut files: Vec<MediaFile> = cache_path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        for f in &mut files {
            f.refresh_search();
        }
        let player_settings = settings.player.clone();
        let mut app = Self {
            settings,
            drives,
            files,
            index: HashMap::new(),
            view: Vec::new(),
            view_dirty: true,
            view_time: Instant::now(),
            filter: String::new(),
            kind_filter: KindFilter::All,
            tag_filter: TagFilter::All,
            sort: Col::Artist,
            sort_asc: true,
            sel_version: 1,
            anchor: None,
            editor: Editor::default(),
            tab: Tab::Library,
            job: None,
            scan_seen: HashSet::new(),
            log: Vec::new(),
            show_log: false,
            show_settings: false,
            dups: Vec::new(),
            dup_marked: HashSet::new(),
            dups_searched: false,
            dup_scope: KindFilter::All,
            confirm: None,
            library_dirty: false,
            cache_path,
            shot: screenshot.map(|path| Shot { path, requested: false, image: Arc::new(Mutex::new(None)) }),
            frame: 0,
            player: AudioPlayer::new(player_settings),
            scroll_to: None,
            logo,
            cd: cd_view::CdState::default(),
            lookup: None,
            radio: radio_view::RadioState::new(&cc.egui_ctx),
            demo_busy: false,
            start_size: None,
        };
        app.rebuild_index();
        app.player.cover = app.logo.as_ref().map(|l| l.head.clone());
        if !app.files.is_empty() {
            app.log(Level::Info, tf!("{} Dateien aus der letzten Suche geladen", "{} files loaded from the last search", fmt_count(app.files.len())));
        } else {
            app.log(Level::Info, t("Bereit. Wähle Laufwerke oder Ordner und starte die Suche.", "Ready. Choose drives or folders and start the search.").into());
        }
        if let Some(dir) = scan {
            let dir = std::fs::canonicalize(&dir).map(strip_unc).unwrap_or(dir);
            app.run_scan(&cc.egui_ctx, vec![dir]);
        }
        if let Some(i) = start.eq_preset {
            app.player.apply_preset(i);
        }
        if let Some(file) = start.play {
            if app.shot.is_some() {
                // picture runs stay silent
                app.player.settings.muted = true;
            }
            let text = file.to_string_lossy().to_string();
            if text.starts_with("http://") || text.starts_with("https://") {
                // a radio stream address
                app.radio_play(crate::radio::Station { name: text.clone(), url: text, ..Default::default() });
            } else {
                let file = std::fs::canonicalize(&file).map(strip_unc).unwrap_or(file);
                app.play_list(vec![file], 0);
            }
        }
        match start.tab.as_deref() {
            Some("radio") => app.tab = Tab::Radio,
            Some("dups") => app.tab = Tab::Duplicates,
            Some("cd") => app.tab = Tab::Cd,
            _ => {}
        }
        if start.demo {
            app.cd.demo();
            if app.tab != Tab::Cd {
                app.demo_review();
            }
        }
        if start.select > 0 {
            app.rebuild_view();
            let rows: Vec<usize> = app.view.iter().take(start.select).copied().collect();
            for i in rows {
                app.files[i].selected = true;
            }
            app.sel_version += 1;
        }
        app.show_settings |= start.settings;
        if start.busy && app.job.is_none() {
            // a task that never ends, only to show how a running task looks
            let (tx, rx) = std::sync::mpsc::channel();
            drop(tx);
            app.job = Some(Job {
                title: t("Suche läuft", "Searching").into(),
                rx,
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                status: r"C:\Users\Musik\Alben\Die Leuchtfeuer\Blaue Stunde\07 Sturmwarnung.mp3".into(),
                done: 4_812,
                total: 11_250,
            });
            app.demo_busy = true;
        }
        app.start_size = start.size;
        if start.select > 0 {
            app.scroll_to = Some(0);
        }
        app
    }

    fn log(&mut self, level: Level, text: String) {
        self.log.push(LogLine { level, text });
        if self.log.len() > 2000 {
            self.log.drain(0..500);
        }
    }

    fn rebuild_index(&mut self) {
        self.index = self.files.iter().enumerate().map(|(i, f)| (f.path.clone(), i)).collect();
        self.view_dirty = true;
    }

    fn busy(&self) -> bool {
        self.job.is_some()
    }

    // ------------------------------------------------------------ view

    fn rebuild_view(&mut self) {
        let q = self.filter.trim().to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut view: Vec<usize> = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| match self.kind_filter {
                KindFilter::All => true,
                KindFilter::Audio => f.kind == Kind::Audio,
                KindFilter::Video => f.kind == Kind::Video,
            })
            .filter(|(_, f)| self.tag_filter.matches(f))

            .filter(|(_, f)| words.iter().all(|w| f.search.contains(w)))
            .map(|(i, _)| i)
            .collect();
        let files = &self.files;
        let ci = |a: &str, b: &str| {
            a.chars()
                .flat_map(char::to_lowercase)
                .cmp(b.chars().flat_map(char::to_lowercase))
        };
        let col = self.sort;
        view.sort_by(|&a, &b| {
            let (fa, fb) = (&files[a], &files[b]);
            let o = match col {
                Col::Title => ci(&fa.display_title().0, &fb.display_title().0),
                Col::Artist => ci(&fa.artist, &fb.artist)
                    .then_with(|| ci(&fa.album, &fb.album))
                    .then_with(|| ci(&fa.display_title().0, &fb.display_title().0)),
                Col::Album => ci(&fa.album, &fb.album).then_with(|| ci(&fa.display_title().0, &fb.display_title().0)),
                Col::Genre => ci(&fa.genre, &fb.genre),
                Col::Duration => fa.duration.cmp(&fb.duration),
                Col::Size => fa.size.cmp(&fb.size),
                Col::Format => fa.ext.cmp(&fb.ext),
                Col::Folder => fa.path.cmp(&fb.path),
            };
            // empty values go to the end when sorting by text
            let empty = |f: &MediaFile| match col {
                Col::Artist => f.artist.is_empty(),
                Col::Album => f.album.is_empty(),
                Col::Genre => f.genre.is_empty(),
                _ => false,
            };
            match (empty(fa), empty(fb)) {
                (true, false) => std::cmp::Ordering::Greater,
                (false, true) => std::cmp::Ordering::Less,
                _ => {
                    if self.sort_asc {
                        o
                    } else {
                        o.reverse()
                    }
                }
            }
        });
        self.view = view;
        self.view_dirty = false;
        self.view_time = Instant::now();
        self.anchor = None;
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        self.files.iter().filter(|f| f.selected).map(|f| f.path.clone()).collect()
    }

    fn selected_count(&self) -> (usize, usize) {
        let mut a = 0;
        let mut v = 0;
        for f in &self.files {
            if f.selected {
                if f.kind == Kind::Audio {
                    a += 1
                } else {
                    v += 1
                }
            }
        }
        (a, v)
    }

    fn select_none(&mut self) {
        for f in &mut self.files {
            f.selected = false;
        }
        self.sel_version += 1;
    }

    fn select_all_visible(&mut self) {
        for &i in &self.view {
            self.files[i].selected = true;
        }
        self.sel_version += 1;
    }

    fn apply_row_action(&mut self, ctx: &egui::Context, a: RowAction) {
        match a {
            RowAction::Click { pos, ctrl, shift } => {
                let Some(&idx) = self.view.get(pos) else { return };
                if shift {
                    let from = self.anchor.unwrap_or(pos);
                    let (lo, hi) = if from <= pos { (from, pos) } else { (pos, from) };
                    if !ctrl {
                        for f in &mut self.files {
                            f.selected = false;
                        }
                    }
                    for p in lo..=hi {
                        let i = self.view[p];
                        self.files[i].selected = true;
                    }
                } else if ctrl {
                    self.files[idx].selected = !self.files[idx].selected;
                    self.anchor = Some(pos);
                } else {
                    for f in &mut self.files {
                        f.selected = false;
                    }
                    self.files[idx].selected = true;
                    self.anchor = Some(pos);
                }
                self.sel_version += 1;
            }
            RowAction::Toggle(pos) => {
                if let Some(&idx) = self.view.get(pos) {
                    self.files[idx].selected = !self.files[idx].selected;
                    self.anchor = Some(pos);
                    self.sel_version += 1;
                }
            }
            RowAction::Play(pos) => self.play_from_view(pos),
            RowAction::Lookup(pos) => {
                if let Some(&i) = self.view.get(pos) {
                    let paths = if self.files[i].selected { self.selected_paths() } else { vec![self.files[i].path.clone()] };
                    self.start_lookup(ctx, paths);
                }
            }
            RowAction::LookupFolder(pos) => {
                if let Some(dir) = self.view.get(pos).and_then(|&i| self.files[i].path.parent().map(|d| d.to_path_buf())) {
                    self.lookup_folder(ctx, &dir);
                }
            }
            RowAction::Open(pos) => {
                if let Some(&i) = self.view.get(pos) {
                    open_path(&self.files[i].path);
                }
            }
            RowAction::Reveal(pos) => {
                if let Some(&i) = self.view.get(pos) {
                    reveal_path(&self.files[i].path);
                }
            }
            RowAction::CopyPath => {}
            RowAction::Trash(pos) => {
                if let Some(&i) = self.view.get(pos) {
                    let paths = if self.files[i].selected {
                        self.selected_paths()
                    } else {
                        vec![self.files[i].path.clone()]
                    };
                    self.confirm = Some(Confirm::Trash(paths));
                }
            }
        }
    }

    // ------------------------------------------------------------ player

    fn track_info(&self, path: &Path) -> TrackInfo {
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        match self.index.get(path).map(|&i| &self.files[i]) {
            Some(f) => TrackInfo {
                path: path.to_path_buf(),
                title: f.title.clone(),
                artist: f.artist.clone(),
                album: f.album.clone(),
                ext: f.ext.clone(),
                bitrate: f.bitrate,
                duration: f.duration.map(|s| std::time::Duration::from_secs(s as u64)),
            },
            None => TrackInfo {
                path: path.to_path_buf(),
                title: String::new(),
                artist: String::new(),
                album: String::new(),
                ext,
                bitrate: None,
                duration: None,
            },
        }
    }

    /// Play `paths[start]` and use `paths` as the play list.
    /// Formats the player can't decode are left out of the list and opened
    /// in the system's program instead when they are the one asked for.
    fn play_list(&mut self, paths: Vec<PathBuf>, start: usize) {
        let Some(wanted) = paths.get(start).cloned() else { return };
        let ext = wanted.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
        if !player::can_play(&ext) {
            open_path(&wanted);
            self.log(
                Level::Info,
                tf!(
                    "{} kann der eingebaute Player nicht abspielen – im Standardprogramm geöffnet",
                    "The built-in player can't play {} – opened in the default program",
                    ext.to_uppercase()
                ),
            );
            return;
        }
        let queue: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| player::can_play(&e.to_string_lossy())))
            .collect();
        let pos = queue.iter().position(|p| *p == wanted).unwrap_or(0);
        self.player.set_queue(queue, pos);
        self.play_queue_pos(pos, false);
    }

    /// Play the music files of the visible list, starting at row `row`.
    fn play_from_view(&mut self, row: usize) {
        let Some(&idx) = self.view.get(row) else { return };
        let wanted = self.files[idx].path.clone();
        if self.files[idx].kind == Kind::Video {
            open_path(&wanted);
            self.log(Level::Info, t("Videos öffnen sich im Standardprogramm – der Player spielt nur Musik.", "Videos open in the default program – the player plays music only.").into());
            return;
        }
        let paths: Vec<PathBuf> = self.view.iter().map(|&i| &self.files[i]).filter(|f| f.kind == Kind::Audio).map(|f| f.path.clone()).collect();
        let start = paths.iter().position(|p| *p == wanted).unwrap_or(0);
        self.play_list(paths, start);
    }

    fn play_queue_pos(&mut self, pos: usize, auto: bool) {
        // a station still connecting must not take over from the track asked for
        self.radio_cancel();
        // try a few following tracks if one can't be played
        let mut pos = pos;
        for _ in 0..self.player.queue.len().clamp(1, 25) {
            let Some(path) = self.player.queue.get(pos).cloned() else { return };
            self.player.queue_pos = pos;
            let info = self.track_info(&path);
            match self.player.load(info) {
                Ok(()) => return,
                Err(e) => {
                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    self.log(Level::Error, tf!("Abspielen fehlgeschlagen – {}: {}", "Playback failed – {}: {}", name, e));
                    self.player.error = Some(e);
                    if !auto && self.player.queue.len() <= 1 {
                        return;
                    }
                    match self.player.next_pos(false) {
                        Some(n) if n != pos => pos = n,
                        _ => return,
                    }
                }
            }
        }
    }

    fn player_cmd(&mut self, cmd: player::Cmd) {
        match cmd {
            player::Cmd::PlayPause => {
                if self.player.connecting.is_some() {
                    // pressed while a station connects: cancel it
                    self.player.stop();
                    return;
                }
                if self.player.toggle() {
                    return;
                }
                if let Some(station) = self.player.live.as_ref().map(|l| l.station.clone()) {
                    // a stopped station: connect again
                    self.radio_play(station);
                    return;
                }
                if self.player.has_track() && !self.player.queue.is_empty() {
                    let pos = self.player.queue_pos;
                    self.play_queue_pos(pos, false);
                    return;
                }
                // nothing loaded: the selected music, otherwise the visible list
                let selected: Vec<PathBuf> = self.view.iter().map(|&i| &self.files[i]).filter(|f| f.selected && f.kind == Kind::Audio).map(|f| f.path.clone()).collect();
                if selected.len() > 1 {
                    self.play_list(selected, 0);
                } else if let Some(one) = selected.first() {
                    if let Some(row) = self.view.iter().position(|&i| self.files[i].path == *one) {
                        self.play_from_view(row);
                    }
                } else if let Some(row) = self.view.iter().position(|&i| self.files[i].kind == Kind::Audio && player::can_play(&self.files[i].ext)) {
                    self.play_from_view(row);
                } else {
                    self.log(Level::Warn, t("Keine abspielbare Musik in der Liste. Starte zuerst eine Suche.", "No playable music in the list. Run a search first.").into());
                }
            }
            // with a station loaded, next / back switch stations
            player::Cmd::Next if self.player.is_live() || self.player.connecting.is_some() => self.radio_step(1),
            player::Cmd::Prev if self.player.is_live() || self.player.connecting.is_some() => self.radio_step(-1),
            player::Cmd::Next => {
                if let Some(n) = self.player.next_pos(false) {
                    self.play_queue_pos(n, false);
                }
            }
            player::Cmd::Prev => match self.player.prev_pos() {
                Some(n) => self.play_queue_pos(n, false),
                None => {
                    if self.player.is_stopped() {
                        let pos = self.player.queue_pos;
                        if self.player.has_track() {
                            self.play_queue_pos(pos, false);
                        }
                    } else {
                        self.player.seek(std::time::Duration::ZERO);
                    }
                }
            },
            player::Cmd::ShowInList if self.player.is_live() => self.radio_show_current(),
            player::Cmd::ShowInList => {
                let Some(path) = self.player.track.as_ref().map(|t| t.path.clone()) else { return };
                self.tab = Tab::Library;
                if !self.view.iter().any(|&i| self.files[i].path == path) {
                    // not visible: clear the filters so it shows up
                    self.filter.clear();
                    self.kind_filter = KindFilter::All;
                    self.tag_filter = TagFilter::All;
                    self.rebuild_view();
                }
                if let Some(row) = self.view.iter().position(|&i| self.files[i].path == path) {
                    for f in &mut self.files {
                        f.selected = false;
                    }
                    let i = self.view[row];
                    self.files[i].selected = true;
                    self.anchor = Some(row);
                    self.sel_version += 1;
                    self.scroll_to = Some(row);
                }
            }
        }
    }

    fn player_panel(&mut self, ui: &mut egui::Ui) {
        if self.player.finished() {
            match self.player.next_pos(true) {
                Some(n) => self.play_queue_pos(n, true),
                None => {}
            }
        }
        let mut cmds = Vec::new();
        // the player sits inside the blue header area, between title and tabs
        egui::Panel::top("player")
            .frame(egui::Frame::new().fill(theme::HEADER).inner_margin(egui::Margin { left: 16, right: 16, top: 4, bottom: 12 }))
            .show_separator_line(false)
            .show(ui, |ui| {
                cmds = self.player.ui(ui);
            });
        for c in cmds {
            self.player_cmd(c);
        }
    }

    // ------------------------------------------------------------ jobs

    fn start_scan(&mut self, ctx: &egui::Context) {
        let mut roots: Vec<PathBuf> = self
            .drives
            .iter()
            .filter(|d| self.settings.drives_on.contains(d))
            .cloned()
            .collect();
        roots.extend(self.settings.folders.iter().cloned());
        if roots.is_empty() {
            self.log(Level::Warn, t("Bitte zuerst ein Laufwerk oder einen Ordner auswählen.", "Please choose a drive or folder first.").into());
            return;
        }
        self.run_scan(ctx, roots);
    }

    fn run_scan(&mut self, ctx: &egui::Context, roots: Vec<PathBuf>) {
        if !self.settings.audio && !self.settings.video {
            self.log(Level::Warn, t("Bitte Musik und/oder Video als Dateityp auswählen.", "Please choose music and/or video as file type.").into());
            return;
        }
        self.scan_seen.clear();
        let names: Vec<String> = roots.iter().map(|r| r.display().to_string()).collect();
        self.log(Level::Info, tf!("Suche gestartet in: {}", "Search started in: {}", names.join(", ")));
        self.job = Some(jobs::scan(
            ctx,
            jobs::ScanOptions {
                roots,
                audio: self.settings.audio,
                video: self.settings.video,
                skip_system: self.settings.skip_system,
            },
        ));
    }

    fn poll_job(&mut self) {
        let Some(job) = self.job.as_mut() else { return };
        let mut finished: Vec<Msg> = Vec::new();
        let mut found: Vec<MediaFile> = Vec::new();
        while let Ok(m) = job.rx.try_recv() {
            match m {
                Msg::Status(s) => job.status = s,
                Msg::Progress { done, total } => {
                    job.done = done;
                    job.total = total;
                }
                Msg::Found(batch) => found.extend(batch),
                other => finished.push(other),
            }
        }
        if !found.is_empty() {
            for mut f in found {
                self.scan_seen.insert(f.path.clone());
                if let Some(&i) = self.index.get(&f.path) {
                    f.selected = self.files[i].selected;
                    self.files[i] = f;
                } else {
                    self.index.insert(f.path.clone(), self.files.len());
                    self.files.push(f);
                }
            }
            self.view_dirty = true;
            self.library_dirty = true;
        }
        for m in finished {
            self.finish(m);
        }
    }

    fn finish(&mut self, m: Msg) {
        self.job = None;
        match m {
            Msg::ScanDone { cancelled, secs, roots } => {
                if !cancelled {
                    // forget files below the searched places that are gone now
                    let seen = std::mem::take(&mut self.scan_seen);
                    let before = self.files.len();
                    self.files.retain(|f| seen.contains(&f.path) || !roots.iter().any(|r| f.path.starts_with(r)));
                    let gone = before - self.files.len();
                    self.rebuild_index();
                    let (a, v) = self.files.iter().fold((0, 0), |(a, v), f| {
                        if f.kind == Kind::Audio { (a + 1, v) } else { (a, v + 1) }
                    });
                    let mut msg = tf!(
                        "Suche fertig in {:.1} s: {} Musikdateien, {} Videos",
                        "Search finished in {:.1} s: {} music files, {} videos",
                        secs,
                        fmt_count(a),
                        fmt_count(v)
                    );
                    if gone > 0 {
                        msg.push_str(&tf!(" ({} nicht mehr vorhandene entfernt)", " ({} no longer present, removed)", fmt_count(gone)));
                    }
                    self.log(Level::Ok, msg);
                } else {
                    self.scan_seen.clear();
                    self.log(Level::Warn, t("Suche abgebrochen – bisher gefundene Dateien bleiben in der Liste.", "Search cancelled – files found so far stay in the list.").into());
                }
                self.library_dirty = true;
                self.editor.version = 0;
            }
            Msg::TagsSaved(results) => {
                let mut ok = 0;
                let mut errs = Vec::new();
                for (path, r) in results {
                    match r {
                        Ok(mut f) => {
                            if let Some(&i) = self.index.get(&path) {
                                f.selected = self.files[i].selected;
                                self.files[i] = f;
                            }
                            ok += 1;
                        }
                        Err(e) => errs.push(format!("{}: {e}", path.display())),
                    }
                }
                if ok > 0 {
                    self.log(Level::Ok, tf!("Tags von {} Datei(en) gespeichert", "Tags of {} file(s) saved", fmt_count(ok)));
                }
                for e in errs {
                    self.log(Level::Error, tf!("Speichern fehlgeschlagen – {}", "Saving failed – {}", e));
                }
                self.view_dirty = true;
                self.library_dirty = true;
                self.editor.version = 0;
            }
            Msg::Moved(results) => {
                let mut ok = 0;
                let mut moved: HashMap<PathBuf, PathBuf> = HashMap::new();
                for (from, r) in results {
                    match r {
                        Ok(to) => {
                            if let Some(&i) = self.index.get(&from) {
                                let f = &mut self.files[i];
                                f.path = to.clone();
                                f.name = to.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                f.refresh_search();
                            }
                            if from != to {
                                ok += 1;
                            }
                            moved.insert(from, to);
                        }
                        Err(e) => self.log(Level::Error, tf!("Verschieben fehlgeschlagen – {}: {}", "Moving failed – {}: {}", from.display(), e)),
                    }
                }
                for g in &mut self.dups {
                    for p in &mut g.paths {
                        if let Some(to) = moved.get(p) {
                            *p = to.clone();
                        }
                    }
                }
                self.dup_marked = self
                    .dup_marked
                    .iter()
                    .map(|p| moved.get(p).cloned().unwrap_or_else(|| p.clone()))
                    .collect();
                self.player.remap(&moved);
                self.rebuild_index();
                self.library_dirty = true;
                self.editor.version = 0;
                self.log(Level::Ok, tf!("{} Datei(en) verschoben nach {}", "{} file(s) moved to {}", fmt_count(ok), self.settings.dest));
            }
            Msg::Trashed(results, permanent) => {
                let mut gone = HashSet::new();
                let mut failed = 0;
                for (p, r) in results {
                    match r {
                        Ok(()) => {
                            gone.insert(p);
                        }
                        Err(e) => {
                            failed += 1;
                            let msg = if permanent {
                                tf!("Löschen fehlgeschlagen – {}: {}", "Deleting failed – {}: {}", p.display(), e)
                            } else {
                                tf!("Papierkorb fehlgeschlagen – {}: {}", "Recycle bin failed – {}: {}", p.display(), e)
                            };
                            self.log(Level::Error, msg);
                        }
                    }
                }
                self.files.retain(|f| !gone.contains(&f.path));
                for g in &mut self.dups {
                    g.paths.retain(|p| !gone.contains(p));
                }
                self.dups.retain(|g| g.paths.len() > 1);
                self.dup_marked.retain(|p| !gone.contains(p));
                self.player.forget(&gone);
                self.rebuild_index();
                self.library_dirty = true;
                self.sel_version += 1;
                if permanent {
                    self.log(Level::Ok, tf!("{} Datei(en) endgültig gelöscht", "{} file(s) deleted permanently", fmt_count(gone.len())));
                } else {
                    self.log(Level::Ok, tf!("{} Datei(en) in den Papierkorb gelegt", "{} file(s) moved to the recycle bin", fmt_count(gone.len())));
                }
                if failed > 0 {
                    let hint = if permanent {
                        tf!("{} Datei(en) konnten nicht gelöscht werden – Details im Protokoll.", "{} file(s) could not be deleted – see the log for details.", failed)
                    } else {
                        tf!("{} Datei(en) konnten nicht in den Papierkorb (z. B. auf einem NAS). Nutze „Endgültig löschen“.", "{} file(s) could not be moved to the recycle bin (e.g. on a NAS). Use “Delete permanently”.", failed)
                    };
                    self.log(Level::Warn, hint);
                }
            }
            Msg::Lookup { results, cancelled } => {
                self.open_review(results, cancelled);
            }
            Msg::CdInfo(r) => match r {
                Ok(disc) => {
                    let n = disc.toc.audio_tracks().len();
                    let found = disc.releases.first().map(|r| r.label());
                    self.cd.set_disc(disc);
                    match found {
                        Some(l) => self.log(Level::Ok, tf!("CD erkannt: {} ({} Titel)", "CD recognised: {} ({} tracks)", l, n)),
                        None => self.log(Level::Info, tf!("CD mit {} Titeln eingelesen", "CD with {} tracks read", n)),
                    }
                }
                Err(e) => {
                    self.cd.error = Some(e.clone());
                    self.log(Level::Error, e);
                }
            },
            Msg::Ripped { results, cancelled, warnings } => {
                let mut ok = 0;
                let mut folder = None;
                for (path, r) in results {
                    match r {
                        Ok(f) => {
                            ok += 1;
                            folder = path.parent().map(|p| p.to_path_buf());
                            if let Some(&i) = self.index.get(&path) {
                                self.files[i] = f;
                            } else {
                                self.files.push(f);
                            }
                        }
                        Err(e) => self.log(Level::Error, tf!("Rippen fehlgeschlagen – {}: {}", "Ripping failed – {}: {}", path.display(), e)),
                    }
                }
                for w in warnings {
                    self.log(Level::Warn, w);
                }
                self.rebuild_index();
                self.library_dirty = true;
                let where_ = folder.map(|f| f.display().to_string()).unwrap_or_default();
                if cancelled {
                    self.log(Level::Warn, tf!("Rippen abgebrochen – {} Titel fertig in {}", "Ripping cancelled – {} tracks done in {}", ok, where_));
                } else if ok > 0 {
                    self.log(Level::Ok, tf!("{} Titel gerippt und gespeichert in {} – sie sind jetzt in der Bibliothek", "{} tracks ripped and saved in {} – they are in the library now", ok, where_));
                    if self.settings.rip_eject {
                        if let Some(d) = self.cd.drive {
                            let _ = crate::cd::eject(d);
                        }
                    }
                }
            }
            Msg::Dups { groups, cancelled } => {
                self.dup_marked.clear();
                let extra: usize = groups.iter().map(|g| g.paths.len() - 1).sum();
                self.dups = groups;
                self.dups_searched = true;
                if cancelled {
                    self.log(Level::Warn, t("Duplikatsuche abgebrochen – Ergebnis unvollständig.", "Duplicate search cancelled – result incomplete.").into());
                } else {
                    self.log(
                        Level::Ok,
                        tf!("{} Gruppen mit Duplikaten gefunden ({} überzählige Dateien)", "{} groups of duplicates found ({} surplus files)", fmt_count(self.dups.len()), fmt_count(extra)),
                    );
                }
            }
            _ => {}
        }
    }

    fn save_library(&mut self) {
        if !self.library_dirty {
            return;
        }
        if let Some(p) = &self.cache_path {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(bytes) = serde_json::to_vec(&self.files) {
                let tmp = p.with_extension("tmp");
                if std::fs::write(&tmp, bytes).is_ok() {
                    let _ = std::fs::rename(&tmp, p);
                }
            }
        }
        self.library_dirty = false;
    }

    // ------------------------------------------------------------ editor

    fn sync_editor(&mut self) {
        if self.editor.version == self.sel_version {
            return;
        }
        let targets: Vec<&MediaFile> = self.files.iter().filter(|f| f.selected && f.editable()).collect();
        let getters: [fn(&MediaFile) -> &String; 4] = [|f| &f.title, |f| &f.artist, |f| &f.album, |f| &f.genre];
        let mut fields: [Field; 4] = Default::default();
        for (k, get) in getters.iter().enumerate() {
            let mut it = targets.iter().map(|f| get(f));
            let first = it.next().cloned().unwrap_or_default();
            let same = targets.iter().all(|f| *get(f) == first);
            fields[k] = Field {
                value: if same { first } else { String::new() },
                mixed: !same,
                dirty: false,
            };
        }
        self.editor.targets = targets.iter().map(|f| f.path.clone()).collect();
        self.editor.fields = fields;
        self.editor.version = self.sel_version;
    }

    fn save_editor(&mut self, ctx: &egui::Context) {
        let f = &self.editor.fields;
        let pick = |x: &Field| x.dirty.then(|| x.value.clone());
        let edit = TagEdit { title: pick(&f[0]), artist: pick(&f[1]), album: pick(&f[2]), genre: pick(&f[3]), ..Default::default() };
        if edit.is_empty() || self.editor.targets.is_empty() {
            return;
        }
        let edits = self.editor.targets.iter().map(|p| (p.clone(), edit.clone())).collect();
        self.job = Some(jobs::save_tags(ctx, edits));
    }

    fn names_to_tags(&mut self, ctx: &egui::Context) {
        let mut edits = Vec::new();
        for p in &self.editor.targets {
            if let Some(&i) = self.index.get(p) {
                let (artist, title) = model::guess_from_name(&self.files[i].stem());
                edits.push((p.clone(), TagEdit { title, artist, album: None, genre: None, ..Default::default() }));
            }
        }
        if !edits.is_empty() {
            self.job = Some(jobs::save_tags(ctx, edits));
        }
    }

    fn start_move(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if self.settings.dest.trim().is_empty() {
            match rfd::FileDialog::new().set_title(t("Zielordner wählen", "Choose target folder")).pick_folder() {
                Some(d) => self.settings.dest = d.display().to_string(),
                None => return,
            }
        }
        let items = paths
            .into_iter()
            .filter_map(|p| {
                let i = *self.index.get(&p)?;
                let f = &self.files[i];
                Some(jobs::MoveItem {
                    from: p,
                    artist: if f.artist.is_empty() { t("Unbekannter Interpret", "Unknown Artist").into() } else { f.artist.clone() },
                    album: if f.album.is_empty() { t("Unbekanntes Album", "Unknown Album").into() } else { f.album.clone() },
                    kind: f.kind,
                })
            })
            .collect();
        self.job = Some(jobs::move_files(ctx, items, PathBuf::from(self.settings.dest.trim()), self.settings.structure));
    }

    // ------------------------------------------------------------ ui parts

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("top")
            .frame(egui::Frame::new().fill(theme::HEADER).inner_margin(egui::Margin { left: 16, right: 16, top: 8, bottom: 4 }))
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SP8;
                    if let Some(logo) = &self.logo {
                        ui.add(egui::Image::new(&logo.head).fit_to_exact_size(egui::vec2(36.0, 36.0)).corner_radius(6));
                    }
                    let font = theme::bold_font(21.0);
                    ui.label(RichText::new("MEDIA").font(font.clone()).color(TEXT));
                    ui.add_space(-4.0);
                    ui.label(RichText::new("DONKEY").font(font).color(BLUE_LIGHT));
                });
            });
    }

    /// The Library / Web radio / Duplicates / CD tabs, below the player; they close the header area.
    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let resp = egui::Panel::top("tabs")
            .frame(egui::Frame::new().fill(theme::HEADER).inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 8 }))
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SP4;
                    let lib = tf!("Bibliothek  ({})", "Library  ({})", fmt_count(self.files.len()));
                    let extra: usize = self.dups.iter().map(|g| g.paths.len() - 1).sum();
                    let dup = if self.dups_searched {
                        tf!("Duplikate  ({})", "Duplicates  ({})", fmt_count(extra))
                    } else {
                        t("Duplikate", "Duplicates").to_string()
                    };
                    let cd = t("Audio-CD", "Audio CD").to_string();
                    let radio = t("Webradio", "Web radio").to_string();
                    for (tab, text, icon) in [(Tab::Library, lib, Icon::Music), (Tab::Radio, radio, Icon::Radio), (Tab::Duplicates, dup, Icon::Dups), (Tab::Cd, cd, Icon::Cd)] {
                        let b = Btn::new(BtnKind::Tab, text).icon(icon).selected(self.tab == tab).height(34.0);
                        if ui.add(b).clicked() {
                            self.tab = tab;
                        }
                    }
                });
            });
        // 1 px blue line closes the header
        let r = resp.response.rect;
        ui.painter().hline(r.x_range(), r.bottom() - 0.5, egui::Stroke::new(1.0, theme::BLUE));
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(12, 6)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SP8;
                    let b = Btn::new(BtnKind::Ghost, t("Einstellungen", "Settings")).icon(Icon::Gear).selected(self.show_settings).height(28.0);
                    if ui.add(b).clicked() {
                        self.show_settings = !self.show_settings;
                    }
                    ui.separator();
                    if let Some(job) = &self.job {
                        ui.add(egui::Spinner::new().size(16.0).color(BLUE_LIGHT));
                        ui.label(RichText::new(&job.title).color(TEXT).strong());
                        let frac = (job.total > 0).then(|| job.done as f32 / job.total as f32);
                        let text = if job.total > 0 {
                            format!("{} / {}", fmt_count(job.done), fmt_count(job.total))
                        } else {
                            tf!("{} gefunden", "{} found", fmt_count(job.done))
                        };
                        theme::progress_bar(ui, 200.0, frac);
                        ui.label(RichText::new(text).monospace().color(MUTED));
                        let mut status = job.status.clone();
                        if status.chars().count() > 90 {
                            status = format!("…{}", status.chars().rev().take(88).collect::<Vec<_>>().into_iter().rev().collect::<String>());
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(theme::secondary_button(t("Abbrechen", "Cancel")).icon(Icon::Close).height(28.0)).clicked() {
                                job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                            ui.add(egui::Label::new(RichText::new(status).color(FAINT).monospace().size(12.0)).truncate());
                        });
                    } else {
                        let last = self.log.last().map(|l| (l.level, l.text.clone()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let errs = self.log.iter().filter(|l| l.level == Level::Error).count();
                            let label = if errs > 0 { tf!("Protokoll ({} Fehler)", "Log ({} errors)", errs) } else { t("Protokoll", "Log").into() };
                            let mut b = Btn::new(BtnKind::Ghost, label).icon(Icon::Log).selected(self.show_log).height(28.0);
                            if errs > 0 {
                                b = b.icon_color(RED);
                            }
                            if ui.add(b).clicked() {
                                self.show_log = !self.show_log;
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                if let Some((level, text)) = last {
                                    let (c, icon) = level_style(level);
                                    theme::icon(ui, icon, c);
                                    let tc = if level == Level::Error { RED } else { MUTED };
                                    ui.add(egui::Label::new(RichText::new(text).color(tc)).truncate());
                                }
                            });
                        });
                    }
                });
            });
    }

    fn sources_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("sources_panel")
            .resizable(true)
            .default_size(260.0)
            .size_range(220.0..=380.0)
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin { left: 12, right: 12, top: 12, bottom: 0 }))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let busy = self.busy();
                    theme::section_card(ui, t("Laufwerke", "Drives"), |ui| {
                        ui.spacing_mut().item_spacing.y = theme::SP4;
                        ui.spacing_mut().interact_size.y = 24.0;
                        if self.drives.is_empty() {
                            theme::hint(ui, t("Keine Laufwerke gefunden", "No drives found"));
                        }
                        for d in self.drives.clone() {
                            let mut on = self.settings.drives_on.contains(&d);
                            let changed = ui
                                .horizontal(|ui| {
                                    let r = ui.add_enabled(!busy, egui::Checkbox::without_text(&mut on));
                                    theme::icon(ui, Icon::Drive, MUTED);
                                    let l = ui.add(egui::Label::new(RichText::new(d.display().to_string()).monospace().color(TEXT)).sense(Sense::click()));
                                    if l.clicked() && !busy {
                                        on = !on;
                                        return true;
                                    }
                                    r.changed()
                                })
                                .inner;
                            if changed {
                                if on {
                                    self.settings.drives_on.push(d.clone());
                                } else {
                                    self.settings.drives_on.retain(|x| x != &d);
                                }
                            }
                        }
                        ui.add_space(theme::SP4);
                        if ui.add(theme::secondary_button(t("Laufwerke neu einlesen", "Refresh drives")).icon(Icon::Refresh).full()).clicked() {
                            self.drives = jobs::list_drives();
                        }
                    });

                    theme::section_card(ui, t("Ordner", "Folders"), |ui| {
                        ui.spacing_mut().item_spacing.y = theme::SP4;
                        let mut remove = None;
                        for (i, f) in self.settings.folders.iter().enumerate() {
                            ui.horizontal(|ui| {
                                theme::icon(ui, Icon::Folder, MUTED);
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.add_enabled(!busy, theme::icon_button(Icon::Close).small()).on_hover_text(t("Ordner entfernen", "Remove folder")).clicked() {
                                        remove = Some(i);
                                    }
                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        ui.add(egui::Label::new(RichText::new(f.display().to_string()).monospace().size(12.0).color(TEXT)).truncate())
                                            .on_hover_text(f.display().to_string());
                                    });
                                });
                            });
                        }
                        if let Some(i) = remove {
                            self.settings.folders.remove(i);
                        }
                        if !self.settings.folders.is_empty() {
                            ui.add_space(theme::SP4);
                        }
                        if ui.add_enabled(!busy, theme::secondary_button(t("Ordner hinzufügen …", "Add folder …")).icon(Icon::Plus).full()).clicked() {
                            if let Some(dirs) = rfd::FileDialog::new().set_title(t("Ordner zum Durchsuchen", "Folders to search")).pick_folders() {
                                for d in dirs {
                                    if !self.settings.folders.contains(&d) {
                                        self.settings.folders.push(d);
                                    }
                                }
                            }
                        }
                    });

                    theme::section_card(ui, t("Dateitypen", "File types"), |ui| {
                        ui.spacing_mut().item_spacing.y = theme::SP4;
                        ui.spacing_mut().interact_size.y = 24.0;
                        ui.add_enabled_ui(!busy, |ui| {
                            let rows: [(&mut bool, Option<(Icon, egui::Color32)>, &str); 3] = [
                                (&mut self.settings.audio, Some((Icon::Music, MUTED)), t("Musik  (mp3, flac, m4a, ogg, wav …)", "Music  (mp3, flac, m4a, ogg, wav …)")),
                                (&mut self.settings.video, Some((Icon::Video, CYAN)), "Video  (mp4, mkv, avi, mov …)"),
                                (&mut self.settings.skip_system, None, t("Systemordner überspringen", "Skip system folders")),
                            ];
                            for (value, icon, label) in rows {
                                let r = ui.horizontal(|ui| {
                                    ui.add(egui::Checkbox::without_text(value));
                                    if let Some((i, c)) = icon {
                                        theme::icon(ui, i, c);
                                    }
                                    let l = ui.add(egui::Label::new(RichText::new(label).color(TEXT)).wrap().sense(Sense::click()));
                                    if l.clicked() {
                                        *value = !*value;
                                    }
                                    l
                                });
                                if icon.is_none() {
                                    r.inner.on_hover_text(t("Überspringt Windows, Programmdaten, AppData, Papierkorb und versteckte Ordner", "Skips Windows, ProgramData, AppData, the recycle bin and hidden folders"));
                                }
                            }
                        });
                    });

                    if busy {
                        if ui.add(theme::secondary_button(t("Vorgang abbrechen", "Cancel task")).icon(Icon::Close).full()).clicked() {
                            if let Some(j) = &self.job {
                                j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                        }
                    } else if ui.add(theme::primary_button(t("Suche starten", "Start search")).icon(Icon::Search).full()).clicked() {
                        let ctx = ui.ctx().clone();
                        self.start_scan(&ctx);
                    }
                    ui.add_space(theme::SP12);

                    let (mut a, mut v, mut sa, mut sv, mut untagged) = (0usize, 0usize, 0u64, 0u64, 0usize);
                    for f in &self.files {
                        if f.kind == Kind::Audio {
                            a += 1;
                            sa += f.size;
                            if TagFilter::Incomplete.matches(f) {
                                untagged += 1;
                            }
                        } else {
                            v += 1;
                            sv += f.size;
                        }
                    }
                    theme::section_card(ui, t("Übersicht", "Overview"), |ui| {
                        egui::Grid::new("stats").num_columns(3).min_row_height(22.0).spacing([theme::SP12, theme::SP4]).show(ui, |ui| {
                            ui.label(RichText::new(t("Gesamt", "Total")).color(TEXT).strong());
                            ui.label(RichText::new(fmt_count(a + v)).color(TEXT).monospace().strong());
                            ui.label(RichText::new(fmt_size(sa + sv)).color(TEXT).monospace().strong());
                            ui.end_row();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = theme::SP4;
                                theme::icon(ui, Icon::Music, MUTED);
                                ui.label(RichText::new(t("Musik", "Music")).color(MUTED));
                            });
                            ui.label(RichText::new(fmt_count(a)).color(TEXT).monospace());
                            ui.label(RichText::new(fmt_size(sa)).color(MUTED).monospace());
                            ui.end_row();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = theme::SP4;
                                theme::icon(ui, Icon::Video, CYAN);
                                ui.label(RichText::new("Videos").color(MUTED));
                            });
                            ui.label(RichText::new(fmt_count(v)).color(CYAN).monospace());
                            ui.label(RichText::new(fmt_size(sv)).color(MUTED).monospace());
                            ui.end_row();
                            ui.label(RichText::new(t("Unvollständig", "Incomplete")).color(MUTED));
                            let link = ui
                                .add(egui::Label::new(RichText::new(fmt_count(untagged)).color(MAGENTA).monospace().underline()).sense(Sense::click()))
                                .on_hover_text(t("Klicken: nur Musik mit unvollständigen Tags anzeigen", "Click: show only music with incomplete tags"));
                            if link.clicked() {
                                self.tag_filter = TagFilter::Incomplete;
                                self.kind_filter = KindFilter::All;
                                self.tab = Tab::Library;
                                self.view_dirty = true;
                            }
                            ui.label("");
                            ui.end_row();
                        });
                    });
                });
            });
    }

    fn details_panel(&mut self, ui: &mut egui::Ui) {
        self.sync_editor();
        egui::Panel::right("details_panel")
            .resizable(true)
            .default_size(330.0)
            .size_range(280.0..=480.0)
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin { left: 12, right: 12, top: 12, bottom: 0 }))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.details_contents(ui));
            });
    }

    fn details_contents(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let busy = self.busy();
        let (na, nv) = self.selected_count();
        let n = na + nv;
        if n == 0 {
            theme::section_card(ui, t("Auswahl", "Selection"), |ui| {
                ui.label(RichText::new(t("Nichts ausgewählt.", "Nothing selected.")).color(MUTED));
                theme::hint(ui, t("Klicke Dateien in der Liste an. Mit Strg mehrere einzeln, mit Umschalt einen ganzen Bereich, Strg+A wählt alle sichtbaren.", "Click files in the list. Ctrl adds single files, Shift selects a range, Ctrl+A selects all visible files."));
            });
            theme::section_card(ui, t("Tags aus dem Internet", "Tags from the internet"), |ui| {
                theme::hint(
                    ui,
                    t(
                        "Wähle Songs in der Liste aus – oder einen ganzen Ordner – und hol dir Titel, Interpret, Album, Genre und Jahr automatisch.",
                        "Select songs in the list – or a whole folder – and get title, artist, album, genre and year automatically.",
                    ),
                );
                if ui.add_enabled(!busy, theme::secondary_button(t("Ordner wählen und nachschlagen …", "Choose a folder and look up …")).icon(Icon::Globe).full()).clicked() {
                    self.lookup_folder_dialog(&ctx);
                }
            });
            return;
        }

        // ----- selection, with the details of a single file
        theme::section_card(ui, t("Auswahl", "Selection"), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(fmt_count(n)).color(TEXT).font(theme::bold_font(20.0)));
                ui.label(RichText::new(if n == 1 { t("Datei ausgewählt", "file selected") } else { t("Dateien ausgewählt", "files selected") }).color(MUTED));
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::SP4;
                theme::icon(ui, Icon::Music, MUTED);
                ui.label(RichText::new(tf!("{} Musik", "{} music", fmt_count(na))).color(MUTED));
                ui.add_space(theme::SP8);
                theme::icon(ui, Icon::Video, CYAN);
                ui.label(RichText::new(tf!("{} Video", "{} video", fmt_count(nv))).color(MUTED));
            });
            if na > 1 {
                if ui
                    .add(theme::primary_button(&tf!("{} Titel abspielen", "Play {} tracks", fmt_count(na))).icon(Icon::Play).full())
                    .on_hover_text(t("Spielt die ausgewählte Musik im Player nacheinander ab", "Plays the selected music one after another"))
                    .clicked()
                {
                    let paths: Vec<PathBuf> = self.view.iter().map(|&i| &self.files[i]).filter(|f| f.selected && f.kind == Kind::Audio).map(|f| f.path.clone()).collect();
                    let start = paths.iter().position(|p| p.extension().is_some_and(|e| player::can_play(&e.to_string_lossy()))).unwrap_or(0);
                    self.play_list(paths, start);
                }
            }

            if n == 1 {
                if let Some(f) = self.files.iter().find(|f| f.selected) {
                    let f = f.clone();
                    ui.separator();
                    ui.add(egui::Label::new(RichText::new(&f.name).strong().color(TEXT)).wrap());
                    ui.add(egui::Label::new(RichText::new(f.folder()).monospace().size(11.5).color(FAINT)).wrap());
                    egui::Grid::new("info").num_columns(2).min_row_height(20.0).spacing([theme::SP12, theme::SP4]).show(ui, |ui| {
                        let row = |ui: &mut egui::Ui, k: &str, v: String| {
                            ui.label(RichText::new(k).color(MUTED));
                            ui.label(RichText::new(v).monospace().color(TEXT));
                            ui.end_row();
                        };
                        row(ui, t("Größe", "Size"), fmt_size(f.size));
                        if f.duration.is_some() {
                            row(ui, t("Dauer", "Length"), fmt_duration(f.duration));
                        }
                        if let Some(b) = f.bitrate {
                            row(ui, "Bitrate", format!("{b} kbit/s"));
                        }
                        row(ui, "Format", f.ext.to_uppercase());
                        row(ui, t("Geändert", "Modified"), fmt_date(f.modified));
                    });
                    if let Some(e) = &f.tag_error {
                        ui.horizontal_wrapped(|ui| {
                            theme::icon(ui, Icon::Warn, RED);
                            ui.label(RichText::new(tf!("Tags nicht lesbar: {}", "Tags unreadable: {}", e)).color(RED).size(12.5));
                        });
                    }
                    ui.horizontal(|ui| {
                        if f.kind == Kind::Audio && player::can_play(&f.ext) {
                            if ui.add(theme::primary_button(t("Abspielen", "Play")).icon(Icon::Play)).clicked() {
                                if let Some(row) = self.view.iter().position(|&i| self.files[i].path == f.path) {
                                    self.play_from_view(row);
                                } else {
                                    self.play_list(vec![f.path.clone()], 0);
                                }
                            }
                        } else if ui
                            .add(theme::secondary_button(t("Öffnen", "Open")).icon(Icon::Open))
                            .on_hover_text(t("Öffnet im Standardprogramm", "Opens in the default program"))
                            .clicked()
                        {
                            open_path(&f.path);
                        }
                        if ui.add(theme::secondary_button(t("Im Explorer", "Show in Explorer")).icon(Icon::Folder)).clicked() {
                            reveal_path(&f.path);
                        }
                    });
                }
            }
        });

        // ----- tag editor
        theme::section_card(ui, t("Tags bearbeiten", "Edit tags"), |ui| self.tag_editor(ui, na, busy));

        // ----- moving
        theme::section_card(ui, t("Verschieben", "Move"), |ui| {
            theme::field_label(ui, t("Zielordner", "Target folder"));
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(theme::secondary_button(t("Wählen …", "Choose …"))).clicked() {
                        if let Some(d) = rfd::FileDialog::new().set_title(t("Zielordner wählen", "Choose target folder")).pick_folder() {
                            self.settings.dest = d.display().to_string();
                        }
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.settings.dest)
                            .hint_text(t("Ordner wählen …", "Choose folder …"))
                            .font(egui::TextStyle::Monospace)
                            .desired_width(ui.available_width()),
                    );
                });
            });
            egui::ComboBox::from_id_salt("structure")
                .width(ui.available_width())
                .selected_text(self.settings.structure.label())
                .show_ui(ui, |ui| {
                    for s in [Structure::Flat, Structure::Artist, Structure::ArtistAlbum] {
                        ui.selectable_value(&mut self.settings.structure, s, s.label());
                    }
                });
            if self.settings.structure != Structure::Flat {
                theme::hint(ui, t("Videos landen im Unterordner „Videos“.", "Videos go to the subfolder “Videos”."));
            }
            let label = tf!("{} Datei(en) verschieben", "Move {} file(s)", fmt_count(n));
            if ui.add_enabled(!busy, theme::primary_button(&label).icon(Icon::Arrow).full()).clicked() {
                let paths = self.selected_paths();
                self.start_move(&ctx, paths);
            }
        });

        theme::section_card(ui, t("Löschen", "Delete"), |ui| {
            if ui.add_enabled(!busy, theme::danger_button(&tf!("{} in den Papierkorb", "{} to recycle bin", fmt_count(n))).icon(Icon::Trash).full()).clicked() {
                self.confirm = Some(Confirm::Trash(self.selected_paths()));
            }
            if ui
                .add_enabled(!busy, theme::danger_button(&tf!("{} endgültig löschen", "Delete {} permanently", fmt_count(n))).icon(Icon::Close).full())
                .on_hover_text(t("Löscht ohne Papierkorb – z. B. für Dateien auf einem NAS", "Deletes without the recycle bin – e.g. for files on a NAS"))
                .clicked()
            {
                self.confirm = Some(Confirm::Delete(self.selected_paths()));
            }
        });
    }

    /// The fields of the "Edit tags" card.
    fn tag_editor(&mut self, ui: &mut egui::Ui, na: usize, busy: bool) {
        let ctx = ui.ctx().clone();
        let targets = self.editor.targets.len();
        if targets == 0 {
            theme::hint(
                ui,
                if na > 0 {
                    t("Dieses Format (z. B. WMA) kann nicht beschriftet werden.", "Tags cannot be written to this format (e.g. WMA).")
                } else {
                    t("Tags gibt es nur für Musikdateien. Wähle Musik aus, um Titel, Interpret, Album und Genre zu ändern.", "Tags exist for music files only. Select music to change title, artist, album and genre.")
                },
            );
        } else {
            if targets > 1 {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SP4;
                    theme::icon(ui, Icon::Info, BLUE_LIGHT);
                    ui.label(
                        RichText::new(tf!(
                            "Änderungen gelten für alle {} Musikdateien. Felder, die du nicht anfasst, bleiben wie sie sind.",
                            "Changes apply to all {} music files. Fields you don't touch stay as they are.",
                            fmt_count(targets)
                        ))
                        .color(MUTED)
                        .size(12.5),
                    );
                });
            }
            let mut genres: Vec<String> = Vec::new();
            let labels = [t("Titel", "Title"), t("Interpret", "Artist"), "Album", "Genre"];
            for k in 0..4 {
                ui.add_space(-theme::SP4);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SP8;
                    let dirty = self.editor.fields[k].dirty;
                    ui.label(RichText::new(labels[k]).color(if dirty { YELLOW } else { MUTED }).size(12.5).strong());
                    if dirty {
                        ui.label(RichText::new(t("● geändert", "● changed")).color(YELLOW).size(11.5));
                    }
                });
                ui.add_space(-theme::SP4);
                let mut reset = false;
                ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = theme::SP4;
                    if ui
                        .add_enabled(self.editor.fields[k].dirty, theme::icon_button(Icon::Reset))
                        .on_hover_text(t("Änderung verwerfen", "Discard change"))
                        .clicked()
                    {
                        reset = true;
                    }
                    if k == 3 {
                        let mb = ui.menu_button("▾", |ui| {
                            egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                                if genres.is_empty() {
                                    let mut set: Vec<String> = model::common_genres().iter().map(|s| s.to_string()).collect();
                                    for f in &self.files {
                                        if !f.genre.is_empty() && !set.contains(&f.genre) {
                                            set.push(f.genre.clone());
                                        }
                                    }
                                    set.sort_by_key(|a| a.to_lowercase());
                                    genres = set;
                                }
                                for g in &genres {
                                    if ui.add(theme::menu_item(None, g)).clicked() {
                                        self.editor.fields[3].value = g.clone();
                                        self.editor.fields[3].dirty = true;
                                        ui.close();
                                    }
                                }
                            });
                        });
                        mb.response.on_hover_text(t("Genre aus Liste wählen", "Pick a genre from the list"));
                    }
                    let field = &mut self.editor.fields[k];
                    let hint = if field.mixed { t("‹ verschiedene Werte – bleibt unverändert ›", "‹ different values – stays unchanged ›") } else { t("leer", "empty") };
                    let r = ui.add_enabled(
                        !busy,
                        egui::TextEdit::singleline(&mut field.value).hint_text(hint).desired_width(ui.available_width()),
                    );
                    if r.changed() {
                        field.dirty = true;
                    }
                }));
                if reset {
                    self.editor.fields[k].dirty = false;
                    self.editor.version = 0;
                    let keep: Vec<(String, bool)> = self.editor.fields.iter().map(|f| (f.value.clone(), f.dirty)).collect();
                    self.sync_editor();
                    for (i, (v, d)) in keep.into_iter().enumerate() {
                        if d && i != k {
                            self.editor.fields[i].value = v;
                            self.editor.fields[i].dirty = true;
                        }
                    }
                }
                let field = &self.editor.fields[k];
                if field.dirty && field.value.trim().is_empty() {
                    ui.label(RichText::new(t("Wird beim Speichern gelöscht", "Will be removed when saving")).color(YELLOW).size(11.5));
                }
            }
            ui.add_space(theme::SP4);
            let any_dirty = self.editor.fields.iter().any(|f| f.dirty);
            ui.horizontal(|ui| {
                let label = if targets > 1 { tf!("Für {} Dateien speichern", "Save for {} files", fmt_count(targets)) } else { t("Speichern", "Save").into() };
                if ui.add_enabled(any_dirty && !busy, theme::primary_button(&label).icon(Icon::Save)).clicked() {
                    self.save_editor(&ctx);
                }
                if ui.add_enabled(any_dirty, theme::secondary_button(t("Verwerfen", "Discard"))).clicked() {
                    self.editor.version = 0;
                }
            });
            ui.separator();
            if ui
                .add_enabled(!busy, theme::secondary_button(t("Interpret & Titel aus Dateinamen", "Artist & title from file name")).icon(Icon::Sparkle).full())
                .on_hover_text(t("Liest „Interpret - Titel“ aus dem Dateinamen (z. B. „Künstler - Song.mp3“) und speichert es sofort für jede ausgewählte Musikdatei.", "Reads “Artist - Title” from the file name (e.g. “Artist - Song.mp3”) and saves it right away for every selected music file."))
                .clicked()
            {
                self.names_to_tags(&ctx);
            }
            let label = tf!("Tags aus dem Internet ({})", "Tags from the internet ({})", fmt_count(targets));
            if ui
                .add_enabled(!busy, theme::secondary_button(&label).icon(Icon::Globe).full())
                .on_hover_text(t(
                    "Sucht Titel, Interpret, Album, Genre und Jahr bei Apple Music und MusicBrainz. Du siehst alle Vorschläge, bevor etwas gespeichert wird.",
                    "Looks up title, artist, album, genre and year on Apple Music and MusicBrainz. You see every suggestion before anything is saved.",
                ))
                .clicked()
            {
                let paths = self.editor.targets.clone();
                self.start_lookup(&ctx, paths);
            }
        }
        if ui
            .add_enabled(!busy, theme::secondary_button(t("Ganzen Ordner im Internet nachschlagen …", "Look up a whole folder online …")).icon(Icon::Folder).full())
            .clicked()
        {
            self.lookup_folder_dialog(&ctx);
        }
    }

    fn library(&mut self, ui: &mut egui::Ui) {
        // tool bar: search, filters and selection buttons
        let narrow = ui.available_width() < 900.0;
        theme::toolbar(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(theme::SP8, theme::SP8);
                theme::icon(ui, Icon::Search, MUTED);
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text(t("Suchen: Titel, Interpret, Album, Genre, Pfad …", "Search: title, artist, album, genre, path …"))
                        .desired_width(if narrow { 170.0 } else { 260.0 }),
                );
                if r.changed() {
                    self.view_dirty = true;
                }
                if !self.filter.is_empty() && ui.add(theme::icon_button(Icon::Close)).clicked() {
                    self.filter.clear();
                    self.view_dirty = true;
                }
                ui.separator();
                ui.spacing_mut().item_spacing.x = theme::SP4;
                for (k, label, icon) in [
                    (KindFilter::All, t("Alle", "All"), None),
                    (KindFilter::Audio, t("Musik", "Music"), Some(Icon::Music)),
                    (KindFilter::Video, "Video", Some(Icon::Video)),
                ] {
                    let mut b = theme::secondary_button(label).selected(self.kind_filter == k);
                    if let Some(i) = icon {
                        b = b.icon(i);
                    }
                    if k == KindFilter::Video {
                        b = b.icon_color(CYAN);
                    }
                    if ui.add(b).clicked() {
                        self.kind_filter = k;
                        self.view_dirty = true;
                    }
                }
                ui.spacing_mut().item_spacing.x = theme::SP8;
                let active = self.tag_filter != TagFilter::All;
                let combo_w = if narrow { 170.0 } else { 210.0 };
                let need = 40.0 + combo_w + 30.0 + if active { 40.0 } else { 0.0 };
                if ui.available_size_before_wrap().x < need + 20.0 {
                    ui.end_row();
                } else {
                    ui.separator();
                }
                let before = self.tag_filter;
                // label, box and reset stay together when the bar wraps
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Tags:").color(if active { BLUE_LIGHT } else { MUTED }).strong());
                    egui::ComboBox::from_id_salt("tag_filter")
                        .width(combo_w)
                        .selected_text(RichText::new(self.tag_filter.label()).color(if active { MAGENTA } else { TEXT }))
                        .show_ui(ui, |ui| {
                            for tfv in TagFilter::ALL {
                                ui.selectable_value(&mut self.tag_filter, tfv, tfv.label());
                            }
                        })
                        .response
                        .on_hover_text(t("Filtert Musik nach fehlenden Tags", "Filters music by missing tags"));
                    if active && ui.add(theme::icon_button(Icon::Close)).on_hover_text(t("Tag-Filter zurücksetzen", "Reset tag filter")).clicked() {
                        self.tag_filter = TagFilter::All;
                    }
                });
                if self.tag_filter != before {
                    if self.tag_filter != TagFilter::All && self.kind_filter == KindFilter::Video {
                        self.kind_filter = KindFilter::All;
                    }
                    self.view_dirty = true;
                }
            });
            ui.add_space(theme::SP4);
            ui.horizontal(|ui| {
                let shown = self.view.len();
                let size: u64 = self.view.iter().map(|&i| self.files[i].size).sum();
                ui.label(RichText::new(tf!("{} von {} Dateien", "{} of {} files", fmt_count(shown), fmt_count(self.files.len()))).color(MUTED));
                ui.label(RichText::new(fmt_size(size)).color(FAINT).monospace());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(theme::secondary_button(t("Auswahl aufheben", "Clear selection"))).clicked() {
                        self.select_none();
                    }
                    if ui.add(theme::secondary_button(t("Alle sichtbaren auswählen", "Select all visible")).icon(Icon::Check)).clicked() {
                        self.select_all_visible();
                    }
                });
            });
        });
        ui.add_space(theme::SP8);

        if self.files.is_empty() {
            self.empty_state(ui);
            return;
        }

        let mut actions: Vec<RowAction> = Vec::new();
        let mut sort_click: Option<Col> = None;
        let files = &self.files;
        let view = &self.view;
        let (sort, asc) = (self.sort, self.sort_asc);
        let mods = ui.input(|i| i.modifiers);
        // flexible text columns share what is left after the fixed ones (and the cell margins)
        let flex = (ui.available_width() - 28.0 - 24.0 - 58.0 - 74.0 - 58.0 - 12.0 * 10.0 - 70.0).max(250.0);
        let now_playing = self.player.track.as_ref().map(|t| t.path.clone());
        let is_playing = self.player.is_playing();
        let scroll_to = self.scroll_to.take();

        let mut table = TableBuilder::new(ui);
        if let Some(row) = scroll_to {
            table = table.scroll_to_row(row, Some(egui::Align::Center));
        }
        let right = egui::Layout::right_to_left(egui::Align::Center);
        table
            .striped(true)
            .resizable(true)
            .sense(Sense::click())
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(28.0))
            .column(Column::exact(24.0))
            .column(Column::initial(flex * 0.27).at_least(80.0).clip(true))
            .column(Column::initial(flex * 0.18).at_least(60.0).clip(true))
            .column(Column::initial(flex * 0.18).at_least(60.0).clip(true))
            .column(Column::initial(flex * 0.11).at_least(50.0).clip(true))
            .column(Column::initial(58.0).at_least(44.0))
            .column(Column::initial(74.0).at_least(56.0))
            .column(Column::initial(58.0).at_least(48.0))
            .column(Column::remainder().at_least(60.0).clip(true))
            .min_scrolled_height(0.0)
            .header(32.0, |mut header| {
                header.col(|_| {});
                header.col(|_| {});
                for (c, name) in [
                    (Col::Title, t("Titel", "Title")),
                    (Col::Artist, t("Interpret", "Artist")),
                    (Col::Album, "Album"),
                    (Col::Genre, "Genre"),
                    (Col::Duration, t("Dauer", "Length")),
                    (Col::Size, t("Größe", "Size")),
                    (Col::Format, t("Typ", "Type")),
                    (Col::Folder, t("Ordner", "Folder")),
                ] {
                    header.col(|ui| {
                        let arrow = if sort == c { if asc { " ▲" } else { " ▼" } } else { "" };
                        let rt = RichText::new(format!("{name}{arrow}")).font(theme::bold_font(13.5)).color(if sort == c { YELLOW } else { TEXT });
                        let add = |ui: &mut egui::Ui| {
                            let r = ui.add(egui::Label::new(rt).sense(Sense::click()).selectable(false));
                            if r.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if r.clicked() {
                                sort_click = Some(c);
                            }
                        };
                        if matches!(c, Col::Duration | Col::Size) {
                            ui.with_layout(right, add);
                        } else {
                            add(ui);
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(theme::ROW_H, view.len(), |mut row| {
                    let pos = row.index();
                    let f = &files[view[pos]];
                    let sel = f.selected;
                    row.set_selected(sel);
                    row.col(|ui| {
                        if sel {
                            // blue marker on the left edge of the selected row
                            let r = ui.max_rect();
                            let bar = egui::Rect::from_min_size(egui::pos2(r.left() - 6.0, r.top() - 0.5), egui::vec2(3.0, r.height() + 1.0));
                            ui.painter().rect_filled(bar, 0.0, BLUE_LIGHT);
                        }
                        ui.spacing_mut().interact_size.y = 18.0;
                        let mut s = sel;
                        if ui.add(egui::Checkbox::without_text(&mut s)).clicked() {
                            actions.push(RowAction::Toggle(pos));
                        }
                    });
                    let current = now_playing.as_ref() == Some(&f.path);
                    row.col(|ui| {
                        if current {
                            player::state_icon(ui, is_playing)
                                .on_hover_text(t("Läuft gerade im Player", "Playing in the player"));
                        } else if f.kind == Kind::Audio {
                            theme::icon(ui, Icon::Music, if sel { TEXT } else { FAINT });
                        } else {
                            theme::icon(ui, Icon::Video, if sel { TEXT } else { CYAN });
                        }
                    });
                    row.col(|ui| {
                        let (t, real) = f.display_title();
                        let rt = if current && !sel {
                            RichText::new(t).color(GREEN).strong()
                        } else if real || sel {
                            RichText::new(t).color(TEXT)
                        } else {
                            RichText::new(t).color(FAINT).italics()
                        };
                        let rt = if !real && sel { rt.italics() } else { rt };
                        ui.add(egui::Label::new(rt).truncate().selectable(false));
                    });
                    for (k, v) in [&f.artist, &f.album, &f.genre].into_iter().enumerate() {
                        row.col(|ui| {
                            let c = if k == 0 || sel { TEXT } else { MUTED };
                            ui.add(egui::Label::new(RichText::new(v.as_str()).color(c)).truncate().selectable(false));
                        });
                    }
                    let side = if sel { TEXT } else { MUTED };
                    row.col(|ui| {
                        ui.with_layout(right, |ui| {
                            ui.add(egui::Label::new(RichText::new(fmt_duration(f.duration)).monospace().color(side)).selectable(false));
                        });
                    });
                    row.col(|ui| {
                        ui.with_layout(right, |ui| {
                            ui.add(egui::Label::new(RichText::new(fmt_size(f.size)).monospace().color(side)).selectable(false));
                        });
                    });
                    row.col(|ui| {
                        let c = if sel { TEXT } else if f.tag_error.is_some() { RED } else if f.kind == Kind::Audio { MUTED } else { CYAN };
                        theme::badge(ui, &f.ext.to_uppercase(), c);
                    });
                    row.col(|ui| {
                        ui.add(egui::Label::new(RichText::new(f.folder()).monospace().size(12.0).color(side)).truncate().selectable(false));
                    });
                    let resp = row.response();
                    if resp.double_clicked() {
                        actions.push(RowAction::Play(pos));
                    } else if resp.clicked() {
                        actions.push(RowAction::Click { pos, ctrl: mods.command, shift: mods.shift });
                    }
                    if resp.secondary_clicked() && !f.selected {
                        actions.push(RowAction::Click { pos, ctrl: false, shift: false });
                    }
                    let path = f.path.clone();
                    let audio = f.kind == Kind::Audio;
                    let playable = audio && player::can_play(&f.ext);
                    resp.context_menu(|ui| {
                        ui.set_min_width(250.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        if playable && ui.add(theme::menu_item(Some(Icon::Play), t("Im Player abspielen", "Play in the player"))).clicked() {
                            actions.push(RowAction::Play(pos));
                            ui.close();
                        }
                        let (open_label, open_icon) = if audio {
                            (t("Im Standardprogramm öffnen", "Open in default program"), Icon::Open)
                        } else {
                            (t("Video öffnen (Standardprogramm)", "Open video (default program)"), Icon::Video)
                        };
                        if ui.add(theme::menu_item(Some(open_icon), open_label)).clicked() {
                            actions.push(RowAction::Open(pos));
                            ui.close();
                        }
                        if ui.add(theme::menu_item(Some(Icon::Folder), t("Im Explorer zeigen", "Show in Explorer"))).clicked() {
                            actions.push(RowAction::Reveal(pos));
                            ui.close();
                        }
                        if ui.add(theme::menu_item(Some(Icon::Copy), t("Pfad kopieren", "Copy path"))).clicked() {
                            ui.ctx().copy_text(path.display().to_string());
                            actions.push(RowAction::CopyPath);
                            ui.close();
                        }
                        if audio {
                            menu_separator(ui);
                            if ui.add(theme::menu_item(Some(Icon::Globe), t("Tags im Internet suchen", "Look up tags online"))).clicked() {
                                actions.push(RowAction::Lookup(pos));
                                ui.close();
                            }
                            if ui.add(theme::menu_item(Some(Icon::Folder), t("Ganzen Ordner im Internet nachschlagen", "Look up the whole folder online"))).clicked() {
                                actions.push(RowAction::LookupFolder(pos));
                                ui.close();
                            }
                        }
                        menu_separator(ui);
                        if ui.add(theme::menu_item(Some(Icon::Trash), t("In den Papierkorb …", "Move to recycle bin …")).color(RED)).clicked() {
                            actions.push(RowAction::Trash(pos));
                            ui.close();
                        }
                    });
                });
            });

        if let Some(c) = sort_click {
            if self.sort == c {
                self.sort_asc = !self.sort_asc;
            } else {
                self.sort = c;
                self.sort_asc = true;
            }
            self.view_dirty = true;
        }
        let row_ctx = ui.ctx().clone();
        for a in actions {
            self.apply_row_action(&row_ctx, a);
        }
    }

    fn empty_state(&mut self, ui: &mut egui::Ui) {
        ui.add_space(theme::SP16 * 2.0);
        ui.vertical_centered(|ui| {
            ui.set_max_width(520.0);
            theme::card(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(theme::SP8);
                    if let Some(logo) = &self.logo {
                        ui.add(egui::Image::new(&logo.full).fit_to_exact_size(egui::vec2(300.0, 200.0)).corner_radius(8));
                    } else {
                        ui.label(RichText::new(t("PS C:\\> Get-Medien", "PS C:\\> Get-Media")).monospace().color(BLUE_LIGHT).size(22.0));
                    }
                    ui.add_space(theme::SP12);
                    ui.label(RichText::new(t("Noch keine Medien in der Bibliothek", "No media in the library yet")).font(theme::bold_font(18.0)).color(TEXT));
                    ui.add_space(theme::SP4);
                    ui.label(
                        RichText::new(t("Wähle links ein oder mehrere Laufwerke oder Ordner aus und starte die Suche. Musik- und Videodateien werden gefunden und ihre Tags ausgelesen.", "Choose one or more drives or folders on the left and start the search. Music and video files are found and their tags are read."))
                            .color(MUTED),
                    );
                    ui.add_space(theme::SP16);
                    let busy = self.busy();
                    if ui.add_enabled(!busy, theme::primary_button(t("Suche starten", "Start search")).icon(Icon::Search).min_width(200.0)).clicked() {
                        let ctx = ui.ctx().clone();
                        self.start_scan(&ctx);
                    }
                    ui.add_space(theme::SP12);
                    // the three things the app does, centred in one row
                    let items = [(Icon::Music, t("Tags bearbeiten", "Edit tags")), (Icon::Arrow, t("Verschieben", "Move")), (Icon::Dups, t("Duplikate finden", "Find duplicates"))];
                    let font = egui::FontId::proportional(13.0);
                    let widths: f32 = items.iter().map(|(_, s)| ui.painter().layout_no_wrap(s.to_string(), font.clone(), MUTED).size().x + 16.0 + 6.0).sum::<f32>() + 2.0 * 24.0;
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(widths, 20.0), Sense::hover());
                    let p = ui.painter();
                    let mut x = rect.left();
                    for (k, (icon, s)) in items.iter().enumerate() {
                        theme::paint_icon(p, egui::Rect::from_min_size(egui::pos2(x, rect.center().y - 8.0), egui::vec2(16.0, 16.0)), *icon, FAINT);
                        x += 22.0;
                        let g = p.layout_no_wrap(s.to_string(), font.clone(), MUTED);
                        let w = g.size().x;
                        p.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, MUTED);
                        x += w;
                        if k < 2 {
                            p.circle_filled(egui::pos2(x + 12.0, rect.center().y), 1.5, FAINT);
                            x += 24.0;
                        }
                    }
                    ui.add_space(theme::SP8);
                });
            });
        });
    }

    fn duplicates(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let busy = self.busy();
        theme::toolbar(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t("Vergleichen nach", "Compare by")).color(MUTED));
                egui::ComboBox::from_id_salt("dupmode")
                    .width(250.0)
                    .selected_text(self.settings.dup_mode.label())
                    .show_ui(ui, |ui| {
                        for m in [DupMode::Content, DupMode::TitleArtist, DupMode::FileName] {
                            ui.selectable_value(&mut self.settings.dup_mode, m, m.label());
                        }
                    });
                ui.label(RichText::new("in").color(MUTED));
                ui.spacing_mut().item_spacing.x = theme::SP4;
                for (k, label, icon) in [
                    (KindFilter::All, t("Allen", "All"), None),
                    (KindFilter::Audio, t("Musik", "Music"), Some(Icon::Music)),
                    (KindFilter::Video, "Video", Some(Icon::Video)),
                ] {
                    let mut b = theme::secondary_button(label).selected(self.dup_scope == k);
                    if let Some(i) = icon {
                        b = b.icon(i);
                    }
                    if k == KindFilter::Video {
                        b = b.icon_color(CYAN);
                    }
                    if ui.add(b).clicked() {
                        self.dup_scope = k;
                    }
                }
                ui.spacing_mut().item_spacing.x = theme::SP8;
                ui.add_space(theme::SP8);
                if ui.add_enabled(!busy && !self.files.is_empty(), theme::primary_button(t("Duplikate suchen", "Find duplicates")).icon(Icon::Dups)).clicked() {
                    let mode = self.settings.dup_mode;
                    let input = self
                        .files
                        .iter()
                        .filter(|f| match self.dup_scope {
                            KindFilter::All => true,
                            KindFilter::Audio => f.kind == Kind::Audio,
                            KindFilter::Video => f.kind == Kind::Video,
                        })
                        .map(|f| jobs::DupInput {
                            path: f.path.clone(),
                            size: f.size,
                            key: match mode {
                                DupMode::Content => String::new(),
                                DupMode::TitleArtist => {
                                    if f.title.trim().is_empty() {
                                        String::new()
                                    } else {
                                        format!("{}\u{1}{}", norm(&f.title), norm(&f.artist))
                                    }
                                }
                                DupMode::FileName => f.stem().to_lowercase(),
                            },
                        })
                        .collect();
                    self.job = Some(jobs::find_dups(&ctx, input, mode));
                }
            });
            let help = match self.settings.dup_mode {
                DupMode::Content => t("Findet Byte-für-Byte identische Dateien – egal wie sie heißen. Sicherste Methode.", "Finds byte-for-byte identical files – no matter their names. The safest method."),
                DupMode::TitleArtist => t("Findet Musik mit gleichem Titel und Interpret, auch in anderer Qualität oder anderem Format.", "Finds music with the same title and artist, also in another quality or format."),
                DupMode::FileName => t("Findet Dateien mit gleichem Namen (ohne Endung) in verschiedenen Ordnern.", "Finds files with the same name (without extension) in different folders."),
            };
            ui.add_space(theme::SP4);
            theme::hint(ui, help);
        });

        if self.files.is_empty() {
            ui.add_space(theme::SP16);
            ui.label(RichText::new(t("Starte zuerst links eine Suche, damit Dateien zum Vergleichen da sind.", "Start a search on the left first so there are files to compare.")).color(MUTED));
            return;
        }
        if !self.dups_searched {
            ui.add_space(theme::SP16 * 2.0);
            ui.vertical_centered(|ui| {
                theme::icon(ui, Icon::Dups, FAINT);
                ui.label(RichText::new(t("Noch nicht gesucht.", "Not searched yet.")).font(theme::bold_font(16.0)).color(TEXT));
                ui.label(RichText::new(tf!("{} Dateien stehen zum Vergleich bereit.", "{} files are ready to compare.", fmt_count(self.files.len()))).color(MUTED));
            });
            return;
        }
        if self.dups.is_empty() {
            ui.add_space(theme::SP16 * 2.0);
            ui.vertical_centered(|ui| {
                theme::icon(ui, Icon::Check, GREEN);
                ui.label(RichText::new(t("Keine Duplikate gefunden", "No duplicates found")).color(GREEN).font(theme::bold_font(18.0)));
            });
            return;
        }

        // summary and actions
        let extra: usize = self.dups.iter().map(|g| g.paths.len() - 1).sum();
        let wasted: u64 = self.dups.iter().map(|g| g.size * (g.paths.len() as u64 - 1)).sum();
        let marked = self.dup_marked.len();
        ui.add_space(theme::SP8);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SP4;
            ui.label(RichText::new(fmt_count(self.dups.len())).color(TEXT).monospace().strong());
            ui.label(RichText::new(t("Gruppen ·", "groups ·")).color(MUTED));
            ui.label(RichText::new(fmt_count(extra)).color(TEXT).monospace().strong());
            ui.label(RichText::new(t("überzählige Dateien ·", "surplus files ·")).color(MUTED));
            ui.label(RichText::new(fmt_size(wasted)).color(TEXT).monospace().strong());
            ui.label(RichText::new(t("könnten frei werden", "could be freed")).color(MUTED));
        });
        ui.add_space(theme::SP4);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(t("Automatisch markieren:", "Mark automatically:")).color(MUTED));
            if ui.add(theme::secondary_button(t("alle außer der ersten", "all but the first"))).clicked() {
                self.dup_marked.clear();
                for g in &self.dups {
                    for p in g.paths.iter().skip(1) {
                        self.dup_marked.insert(p.clone());
                    }
                }
            }
            if ui
                .add(theme::secondary_button(t("alle außer der besten", "all but the best")))
                .on_hover_text(t("Behält pro Gruppe die Datei mit der höchsten Bitrate bzw. Größe", "Keeps the file with the highest bitrate or size in each group"))
                .clicked()
            {
                self.dup_marked.clear();
                for g in &self.dups {
                    let best = g
                        .paths
                        .iter()
                        .max_by_key(|p| {
                            self.index
                                .get(*p)
                                .map(|&i| (self.files[i].bitrate.unwrap_or(0), self.files[i].size))
                                .unwrap_or((0, 0))
                        })
                        .cloned();
                    for p in &g.paths {
                        if Some(p) != best.as_ref() {
                            self.dup_marked.insert(p.clone());
                        }
                    }
                }
            }
            if ui.add(theme::secondary_button(t("Markierung aufheben", "Clear marks"))).clicked() {
                self.dup_marked.clear();
            }
            ui.separator();
            ui.label(RichText::new(tf!("{} markiert", "{} marked", fmt_count(marked))).color(TEXT).strong());
            if ui
                .add_enabled(marked > 0 && !busy, theme::secondary_button(t("Markierte verschieben", "Move marked")).icon(Icon::Arrow))
                .on_hover_text(t("Verschiebt in den Zielordner aus dem Bereich „Verschieben“ der Bibliothek", "Moves to the target folder from the “Move” area of the library"))
                .clicked()
            {
                let paths: Vec<PathBuf> = self.dup_marked.iter().cloned().collect();
                self.start_move(&ctx, paths);
            }
            if ui.add_enabled(marked > 0 && !busy, theme::danger_button(t("Markierte in den Papierkorb", "Marked to recycle bin")).icon(Icon::Trash)).clicked() {
                self.confirm = Some(Confirm::Trash(self.dup_marked.iter().cloned().collect()));
            }
            if ui
                .add_enabled(marked > 0 && !busy, theme::danger_button(t("Markierte endgültig löschen", "Delete marked permanently")).icon(Icon::Close))
                .on_hover_text(t("Löscht ohne Papierkorb – z. B. für Dateien auf einem NAS", "Deletes without the recycle bin – e.g. for files on a NAS"))
                .clicked()
            {
                self.confirm = Some(Confirm::Delete(self.dup_marked.iter().cloned().collect()));
            }
        });
        ui.add_space(theme::SP8);

        let mut toggles: Vec<PathBuf> = Vec::new();
        let mut play: Option<(Vec<PathBuf>, usize)> = None;
        let now_playing = self.player.track.as_ref().map(|t| t.path.clone());
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (gi, g) in self.dups.iter().enumerate().take(1000) {
                theme::card(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = theme::SP4;
                    ui.horizontal(|ui| {
                        let bar = egui::Rect::from_min_size(ui.cursor().min + egui::vec2(0.0, 2.0), egui::vec2(3.0, 16.0));
                        ui.painter().rect_filled(bar, 1.5, theme::BLUE);
                        ui.add_space(3.0 + theme::SP4);
                        ui.label(RichText::new(tf!("Gruppe {}", "Group {}", gi + 1)).color(BLUE_LIGHT).font(theme::bold_font(15.0)));
                        ui.label(RichText::new(tf!("{} Dateien · {} je Datei", "{} files · {} each", g.paths.len(), fmt_size(g.size))).color(MUTED));
                    });
                    for p in &g.paths {
                        let f = self.index.get(p).map(|&i| &self.files[i]);
                        ui.horizontal(|ui| {
                            let mut m = self.dup_marked.contains(p);
                            if ui.add(egui::Checkbox::without_text(&mut m)).clicked() {
                                toggles.push(p.clone());
                            }
                            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            let current = now_playing.as_ref() == Some(p);
                            let c = if m { RED } else if current { GREEN } else { TEXT };
                            let mut rt = RichText::new(name).color(c);
                            if m {
                                rt = rt.strikethrough();
                            }
                            ui.add(egui::Label::new(rt).truncate().selectable(false)).on_hover_text(p.display().to_string());
                            if let Some(f) = f {
                                ui.label(RichText::new(fmt_size(f.size)).monospace().color(MUTED).size(12.0));
                                if let Some(b) = f.bitrate {
                                    ui.label(RichText::new(format!("{b} kbit/s")).monospace().color(MUTED).size(12.0));
                                }
                                ui.label(RichText::new(fmt_duration(f.duration)).monospace().color(MUTED).size(12.0));
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = theme::SP4;
                                if ui.add(theme::icon_button(Icon::Folder).small()).on_hover_text(t("Im Explorer zeigen", "Show in Explorer")).clicked() {
                                    reveal_path(p);
                                }
                                let playable = p.extension().is_some_and(|e| player::can_play(&e.to_string_lossy()));
                                let tip = if playable { t("Im Player anhören – zum Vergleichen", "Listen in the player – to compare") } else { t("Im Standardprogramm öffnen", "Open in the default program") };
                                let mut b = theme::icon_button(Icon::Play).small();
                                if current {
                                    b = b.icon_color(GREEN);
                                }
                                if ui.add(b).on_hover_text(tip).clicked() {
                                    if playable {
                                        let i = g.paths.iter().position(|x| x == p).unwrap_or(0);
                                        play = Some((g.paths.clone(), i));
                                    } else {
                                        open_path(p);
                                    }
                                }
                                let folder = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
                                ui.add(egui::Label::new(RichText::new(folder).monospace().size(11.5).color(FAINT)).truncate());
                            });
                        });
                    }
                });
                ui.add_space(theme::SP8);
            }
            if self.dups.len() > 1000 {
                ui.label(RichText::new(tf!("… und {} weitere Gruppen (die ersten 1000 werden angezeigt)", "… and {} more groups (the first 1000 are shown)", self.dups.len() - 1000)).color(MUTED));
            }
        });
        for p in toggles {
            if !self.dup_marked.remove(&p) {
                self.dup_marked.insert(p);
            }
        }
        if let Some((paths, i)) = play {
            self.play_list(paths, i);
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(Confirm::Trash(paths) | Confirm::Delete(paths)) = &self.confirm {
            let permanent = matches!(self.confirm, Some(Confirm::Delete(_)));
            let n = paths.len();
            let size: u64 = paths.iter().filter_map(|p| self.index.get(p)).map(|&i| self.files[i].size).sum();
            let mut decision: Option<bool> = None;
            let resp = egui::Modal::new(egui::Id::unique("confirm_trash"))
                .frame(dialog_frame())
                .show(ctx, |ui| {
                    ui.set_width(460.0);
                    ui.spacing_mut().item_spacing.y = theme::SP8;
                    ui.horizontal(|ui| {
                        if permanent {
                            ui.add_sized([20.0, 20.0], |ui: &mut egui::Ui| theme::icon(ui, Icon::Warn, RED));
                            ui.label(RichText::new(t("Endgültig löschen?", "Delete permanently?")).color(RED).font(theme::bold_font(18.0)));
                        } else {
                            ui.add_sized([20.0, 20.0], |ui: &mut egui::Ui| theme::icon(ui, Icon::Trash, TEXT));
                            ui.label(RichText::new(t("In den Papierkorb legen?", "Move to recycle bin?")).color(TEXT).font(theme::bold_font(18.0)));
                        }
                    });
                    if permanent {
                        ui.label(tf!(
                            "{} Datei(en) mit zusammen {} werden endgültig gelöscht.",
                            "{} file(s) totalling {} will be deleted permanently.",
                            fmt_count(n),
                            fmt_size(size)
                        ));
                        ui.label(
                            RichText::new(t("Sie landen NICHT im Papierkorb und lassen sich nicht wiederherstellen.", "They do NOT go to the recycle bin and cannot be restored."))
                                .color(RED)
                                .strong(),
                        );
                    } else {
                        ui.label(tf!("{} Datei(en) mit zusammen {} werden in den Papierkorb gelegt.", "{} file(s) totalling {} will be moved to the recycle bin.", fmt_count(n), fmt_size(size)));
                        ui.label(RichText::new(t("Du kannst sie dort jederzeit wiederherstellen. Auf einem NAS gibt es oft keinen Papierkorb – dann „Endgültig löschen“ nutzen.", "You can restore them from there at any time. A NAS often has no recycle bin – then use “Delete permanently”.")).color(MUTED));
                    }
                    egui::Frame::new()
                        .fill(theme::INPUT)
                        .stroke(egui::Stroke::new(1.0, theme::LINE))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::same(theme::SP8 as i8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for p in paths.iter().take(6) {
                                ui.add(egui::Label::new(RichText::new(p.display().to_string()).monospace().size(11.5).color(MUTED)).truncate());
                            }
                            if n > 6 {
                                ui.label(RichText::new(tf!("… und {} weitere", "… and {} more", n - 6)).color(FAINT));
                            }
                        });
                    ui.add_space(theme::SP4);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (label, icon) = if permanent { (t("Ja, endgültig löschen", "Yes, delete permanently"), Icon::Close) } else { (t("In den Papierkorb", "To recycle bin"), Icon::Trash) };
                        if ui.add(theme::danger_button(label).icon(icon)).clicked() {
                            decision = Some(true);
                        }
                        if ui.add(theme::secondary_button(t("Abbrechen", "Cancel"))).clicked() {
                            decision = Some(false);
                        }
                    });
                });
            if resp.should_close() && decision.is_none() {
                decision = Some(false);
            }
            match decision {
                Some(true) => {
                    let paths = paths.clone();
                    self.confirm = None;
                    self.job = Some(if permanent {
                        jobs::delete_files(ctx, paths)
                    } else {
                        jobs::trash_files(ctx, paths)
                    });
                }
                Some(false) => self.confirm = None,
                None => {}
            }
        }

        self.settings_window(ctx);

        if self.show_log {
            let mut open = true;
            egui::Window::new(RichText::new(t("Protokoll", "Log")).font(theme::bold_font(15.0)).color(TEXT))
                .open(&mut open)
                .default_size([640.0, 360.0])
                .frame(dialog_frame())
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(theme::INPUT)
                        .stroke(egui::Stroke::new(1.0, theme::LINE))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::same(theme::SP8 as i8))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = theme::SP4;
                                for l in &self.log {
                                    let (c, icon) = level_style(l.level);
                                    ui.horizontal_wrapped(|ui| {
                                        theme::icon(ui, icon, c);
                                        let tc = if l.level == Level::Error { RED } else { TEXT };
                                        ui.label(RichText::new(&l.text).size(13.0).color(tc));
                                    });
                                }
                            });
                        });
                });
            self.show_log = open;
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let mut open = true;
        let before = self.settings.lang;
        egui::Window::new(RichText::new(t("Einstellungen", "Settings")).font(theme::bold_font(15.0)).color(TEXT))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(380.0)
            .frame(dialog_frame())
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(12.0, -52.0))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = theme::SP8;
                theme::section_card(ui, t("Sprache", "Language"), |ui| {
                    ui.spacing_mut().item_spacing.y = theme::SP4;
                    let system = if i18n::system_is_german() { "Deutsch" } else { "English" };
                    let auto = tf!("Automatisch (System: {})", "Automatic (system: {})", system);
                    for (choice, label) in [
                        (LangChoice::Auto, auto),
                        (LangChoice::German, "Deutsch".to_string()),
                        (LangChoice::English, "English".to_string()),
                    ] {
                        ui.radio_value(&mut self.settings.lang, choice, label);
                    }
                    theme::hint(ui, t("Automatisch: Deutsch bei deutschem System, sonst Englisch.", "Automatic: German on a German system, English otherwise."));
                });

                theme::section_card(ui, t("Suche", "Search"), |ui| {
                    ui.add_enabled_ui(!self.busy(), |ui| {
                        ui.checkbox(&mut self.settings.skip_system, t("Systemordner überspringen", "Skip system folders"));
                    });
                });

                ui.label(RichText::new(format!("Media Donkey · {}", env!("CARGO_PKG_VERSION"))).color(FAINT).size(12.0));
            });
        if self.settings.lang != before {
            i18n::apply(self.settings.lang);
            self.editor.version = 0;
        }
        self.show_settings = open;
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if self.confirm.is_none() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space)) {
            self.player_cmd(player::Cmd::PlayPause);
        }
        if self.tab != Tab::Library {
            return;
        }
        let (all, esc) = ctx.input(|i| (i.modifiers.command && i.key_pressed(egui::Key::A), i.key_pressed(egui::Key::Escape)));
        if all {
            self.select_all_visible();
        }
        if esc {
            self.select_none();
        }
    }

    fn screenshot_step(&mut self, ctx: &egui::Context) {
        let radio_busy = self.radio_busy();
        let Some(shot) = self.shot.as_mut() else { return };
        ctx.request_repaint();
        let ready = ((self.job.is_none() || self.demo_busy) && !radio_busy) || self.frame >= 900;
        if self.frame >= 120 && ready && !shot.requested {
            shot.requested = true;
            let slot = shot.image.clone();
            let c2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                *slot.lock().unwrap() = Some(img);
                c2.request_repaint();
            });
        }
        let img = shot.image.lock().unwrap().take();
        if let Some(img) = img {
            let [w, h] = img.resolution();
            let mut bytes = Vec::with_capacity(w * h * 4);
            for p in img.pixels() {
                let [r, g, b, _] = p.to_array();
                bytes.extend_from_slice(&[r, g, b, 255]);
            }
            if let Some(dir) = shot.path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = image::save_buffer(&shot.path, &bytes, w as u32, h as u32, image::ExtendedColorType::Rgba8) {
                eprintln!("Screenshot konnte nicht gespeichert werden: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.frame > 1200 {
            eprintln!("Screenshot: kein Bild erhalten");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.frame += 1;
        if let Some([w, h]) = self.start_size {
            // wait a few frames until the window has the asked-for size, so the list
            // columns are measured for it
            let now = ctx.content_rect().size();
            if self.frame == 1 {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
            }
            if (now.x - w).abs() > 2.0 && self.frame < 60 {
                ctx.request_repaint();
                return;
            }
            self.start_size = None;
        }
        self.poll_job();
        self.radio_poll();
        if self.view_dirty && (self.job.is_none() || self.view_time.elapsed().as_millis() > 400) {
            self.rebuild_view();
        }
        if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        self.handle_keys(&ctx);

        self.top_bar(ui);
        self.player_panel(ui);
        self.tab_bar(ui);
        self.status_bar(ui);
        if self.tab != Tab::Radio {
            // drives and folders don't matter for the radio
            self.sources_panel(ui);
        }
        if self.tab == Tab::Library {
            self.details_panel(ui);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::same(12)))
            .show(ui, |ui| match self.tab {
                Tab::Library => self.library(ui),
                Tab::Radio => self.radio_view(ui),
                Tab::Duplicates => self.duplicates(ui),
                Tab::Cd => self.cd_view(ui),
            });
        self.dialogs(&ctx);
        self.review_window(&ctx);
        self.screenshot_step(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.shot.is_some() {
            // a picture run changes nothing the person has saved
            return;
        }
        self.settings.player = self.player.settings();
        eframe::set_value(storage, SETTINGS_KEY, &self.settings);
        self.save_library();
    }

    fn persist_egui_memory(&self) -> bool {
        self.shot.is_none()
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::BG.to_normalized_gamma_f32()
    }
}

/// `\\?\C:\x` → `C:\x`
fn strip_unc(p: PathBuf) -> PathBuf {
    let s = p.display().to_string();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Colour and symbol of a log line: green = success, red = problem.
fn level_style(l: Level) -> (Color32, Icon) {
    match l {
        Level::Ok => (GREEN, Icon::Check),
        Level::Info => (BLUE_LIGHT, Icon::Info),
        Level::Warn => (RED, Icon::Warn),
        Level::Error => (RED, Icon::Error),
    }
}

/// The frame of windows and dialogs: card surface, outline, soft shadow.
fn dialog_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(theme::CARD)
        .stroke(egui::Stroke::new(1.0, theme::LINE))
        .corner_radius(theme::CARD_RADIUS)
        .inner_margin(egui::Margin::same(theme::SP16 as i8))
        .shadow(egui::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(150) })
}

/// A thin line between groups of menu entries.
fn menu_separator(ui: &mut egui::Ui) {
    ui.add_space(theme::SP4);
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, theme::LINE);
    ui.add_space(theme::SP4);
}

fn open_path(p: &Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(p).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(p).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(p).spawn();
    }
}

fn reveal_path(p: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let shown = p.display().to_string();
        if shown.contains('"') {
            if let Some(d) = p.parent() {
                let _ = std::process::Command::new("explorer").arg(d).spawn();
            }
        } else {
            let _ = std::process::Command::new("explorer")
                .raw_arg(format!("/select,\"{shown}\""))
                .spawn();
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg("-R").arg(p).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(d) = p.parent() {
            let _ = std::process::Command::new("xdg-open").arg(d).spawn();
        }
    }
}
