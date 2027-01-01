//! Web radio: the station directory of radio-browser.info (search, genres,
//! countries) and the stream reader that feeds a station into the player.
//!
//! Everything here blocks and runs on background threads. The stream is
//! downloaded by its own thread into a buffer; the player's decoder reads
//! from that buffer through `StreamReader`. Song titles sent inside the
//! stream (ICY metadata) are taken out and shown in the player.

use std::collections::VecDeque;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::i18n::t;
use crate::online::enc;
use crate::tf;

/// Mirrors of the directory; the first one that answers is kept.
const SERVERS: [&str; 5] = ["de1", "de2", "fi1", "at1", "all"];
static SERVER: AtomicUsize = AtomicUsize::new(0);

/// Codecs the built-in player can decode.
const PLAYABLE: [&str; 5] = ["MP3", "AAC", "AAC+", "OGG", "FLAC"];

/// Stop downloading ahead when this much is waiting in the buffer.
const MAX_BUFFER: usize = 2 * 1024 * 1024;
/// Collect this much before starting to play.
const PREBUFFER: usize = 48 * 1024;
/// The decoder must find sound within this much data when it starts.
const PROBE_LIMIT: u64 = 256 * 1024;
/// When no data arrives for this long, the stream counts as ended.
const READ_WAIT: Duration = Duration::from_secs(15);

fn user_agent() -> String {
    format!("MediaDonkey/{} (+https://github.com/Spikesme/media_donkey)", env!("CARGO_PKG_VERSION"))
}

// ------------------------------------------------------------ stations

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Station {
    pub id: String,
    pub name: String,
    pub url: String,
    pub homepage: String,
    /// Comma separated genres.
    pub tags: String,
    pub country: String,
    pub countrycode: String,
    pub language: String,
    pub codec: String,
    pub bitrate: u32,
    pub votes: u64,
    pub clicks: u64,
}

impl Station {
    fn from_json(v: &Value) -> Option<Station> {
        let s = |k: &str| v[k].as_str().unwrap_or("").trim().to_string();
        let n = |k: &str| v[k].as_u64().unwrap_or(0);
        let url = match s("url_resolved") {
            u if u.is_empty() => s("url"),
            u => u,
        };
        let name = s("name");
        if url.is_empty() || name.is_empty() || n("hls") != 0 {
            return None;
        }
        Some(Station {
            id: s("stationuuid"),
            name,
            url,
            homepage: s("homepage"),
            tags: s("tags"),
            country: s("country"),
            countrycode: s("countrycode").to_uppercase(),
            language: s("language"),
            codec: s("codec").to_uppercase(),
            bitrate: n("bitrate") as u32,
            votes: n("votes"),
            clicks: n("clickcount"),
        })
    }

    pub fn playable(&self) -> bool {
        self.codec.is_empty() || PLAYABLE.contains(&self.codec.as_str())
    }

    /// The genres, tidied up for the list.
    pub fn genres(&self) -> String {
        self.tags.split(',').map(str::trim).filter(|g| !g.is_empty()).take(6).collect::<Vec<_>>().join(", ")
    }
}

/// How the search results are sorted.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Order {
    #[default]
    Popular,
    Votes,
    Trend,
    Name,
    Bitrate,
}

impl Order {
    pub const ALL: [Order; 5] = [Order::Popular, Order::Votes, Order::Trend, Order::Name, Order::Bitrate];

    pub fn label(self) -> &'static str {
        match self {
            Order::Popular => t("Beliebtheit", "Popularity"),
            Order::Votes => t("Bewertungen", "Votes"),
            Order::Trend => t("Im Trend", "Trending"),
            Order::Name => "Name",
            Order::Bitrate => t("Tonqualität", "Sound quality"),
        }
    }

    fn api(self) -> (&'static str, bool) {
        match self {
            Order::Popular => ("clickcount", true),
            Order::Votes => ("votes", true),
            Order::Trend => ("clicktrend", true),
            Order::Name => ("name", false),
            Order::Bitrate => ("bitrate", true),
        }
    }
}

/// What the person keeps between runs: favourites and the last filters.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RadioSettings {
    pub favs: Vec<Station>,
    pub genre: String,
    pub country: String,
    pub codec: String,
    pub order: Order,
}

#[derive(Clone, Debug, Default)]
pub struct Query {
    pub name: String,
    pub genre: String,
    pub country: String,
    pub codec: String,
    pub order: Order,
}

#[derive(Clone, Debug)]
pub struct Genre {
    pub name: String,
    pub count: u32,
}

#[derive(Clone, Debug)]
pub struct Country {
    pub code: String,
    pub name: String,
    pub count: u32,
}

/// Short country names in the app's language. The directory only has long
/// English names ("The United Kingdom Of Great Britain And Northern Ireland").
pub fn country_name(code: &str, fallback: &str) -> String {
    const NAMES: &[(&str, &str, &str)] = &[
        ("DE", "Deutschland", "Germany"),
        ("AT", "Österreich", "Austria"),
        ("CH", "Schweiz", "Switzerland"),
        ("US", "USA", "USA"),
        ("GB", "Großbritannien", "United Kingdom"),
        ("FR", "Frankreich", "France"),
        ("IT", "Italien", "Italy"),
        ("ES", "Spanien", "Spain"),
        ("NL", "Niederlande", "Netherlands"),
        ("BE", "Belgien", "Belgium"),
        ("LU", "Luxemburg", "Luxembourg"),
        ("DK", "Dänemark", "Denmark"),
        ("SE", "Schweden", "Sweden"),
        ("NO", "Norwegen", "Norway"),
        ("FI", "Finnland", "Finland"),
        ("PL", "Polen", "Poland"),
        ("CZ", "Tschechien", "Czechia"),
        ("HU", "Ungarn", "Hungary"),
        ("GR", "Griechenland", "Greece"),
        ("PT", "Portugal", "Portugal"),
        ("IE", "Irland", "Ireland"),
        ("RU", "Russland", "Russia"),
        ("UA", "Ukraine", "Ukraine"),
        ("TR", "Türkei", "Türkiye"),
        ("CA", "Kanada", "Canada"),
        ("MX", "Mexiko", "Mexico"),
        ("BR", "Brasilien", "Brazil"),
        ("AR", "Argentinien", "Argentina"),
        ("AU", "Australien", "Australia"),
        ("NZ", "Neuseeland", "New Zealand"),
        ("JP", "Japan", "Japan"),
        ("CN", "China", "China"),
        ("IN", "Indien", "India"),
        ("KR", "Südkorea", "South Korea"),
        ("ZA", "Südafrika", "South Africa"),
        ("RO", "Rumänien", "Romania"),
        ("RS", "Serbien", "Serbia"),
        ("HR", "Kroatien", "Croatia"),
        ("IR", "Iran", "Iran"),
        ("TW", "Taiwan", "Taiwan"),
        ("BO", "Bolivien", "Bolivia"),
        ("VE", "Venezuela", "Venezuela"),
        ("KP", "Nordkorea", "North Korea"),
        ("MD", "Moldau", "Moldova"),
        ("TZ", "Tansania", "Tanzania"),
    ];
    if let Some((_, de, en)) = NAMES.iter().find(|(c, _, _)| *c == code) {
        return t(de, en).to_string();
    }
    let name = fallback.trim();
    let name = name.strip_prefix("The ").unwrap_or(name);
    if name.is_empty() { code.to_string() } else { name.to_string() }
}

// ------------------------------------------------------------ directory

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(12)))
            .http_status_as_error(false)
            .user_agent(user_agent())
            .build()
            .into()
    })
}

/// A request to the directory, trying the next mirror when one fails.
fn api(path: &str) -> Result<Value, String> {
    let start = SERVER.load(Ordering::Relaxed);
    let mut last = String::new();
    for k in 0..SERVERS.len() {
        let i = (start + k) % SERVERS.len();
        let url = format!("https://{}.api.radio-browser.info{}", SERVERS[i], path);
        match agent().get(&url).call() {
            Ok(mut r) if r.status().as_u16() == 200 => {
                let body = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
                let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
                SERVER.store(i, Ordering::Relaxed);
                return Ok(v);
            }
            Ok(r) => last = format!("HTTP {}", r.status().as_u16()),
            Err(e) => last = e.to_string(),
        }
    }
    Err(tf!("Radio-Verzeichnis nicht erreichbar ({})", "Radio directory not reachable ({})", last))
}

/// Search the directory.
pub fn search(q: &Query) -> Result<Vec<Station>, String> {
    let (order, reverse) = q.order.api();
    let mut path = format!("/json/stations/search?limit=300&hidebroken=true&order={order}&reverse={reverse}");
    if !q.name.trim().is_empty() {
        path.push_str(&format!("&name={}", enc(q.name.trim())));
    }
    if !q.genre.is_empty() {
        path.push_str(&format!("&tag={}&tagExact=true", enc(&q.genre)));
    }
    if !q.country.is_empty() {
        path.push_str(&format!("&countrycode={}", enc(&q.country)));
    }
    if !q.codec.is_empty() {
        path.push_str(&format!("&codec={}", enc(&q.codec)));
    }
    let v = api(&path)?;
    let mut seen = std::collections::HashSet::new();
    Ok(v.as_array()
        .map(|a| a.iter().filter_map(Station::from_json).filter(|s| s.playable() && seen.insert(s.url.clone())).collect())
        .unwrap_or_default())
}

/// The most used genres.
pub fn genres() -> Result<Vec<Genre>, String> {
    let v = api("/json/tags?order=stationcount&reverse=true&limit=250&hidebroken=true")?;
    let mut out: Vec<Genre> = v
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|g| {
                    let name = g["name"].as_str()?.trim().to_lowercase();
                    let count = g["stationcount"].as_u64()? as u32;
                    (count >= 40 && (2..=24).contains(&name.chars().count())).then_some(Genre { name, count })
                })
                .collect()
        })
        .unwrap_or_default();
    out.dedup_by(|a, b| a.name == b.name);
    Ok(out)
}

/// Countries with stations, most stations first.
pub fn countries() -> Result<Vec<Country>, String> {
    let v = api("/json/countries?order=stationcount&reverse=true&hidebroken=true")?;
    Ok(v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    let code = c["iso_3166_1"].as_str()?.trim().to_uppercase();
                    let name = c["name"].as_str()?.trim().to_string();
                    let count = c["stationcount"].as_u64()? as u32;
                    (count >= 10 && code.len() == 2).then_some(Country { code, name, count })
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Tell the directory a station was played (it asks apps to do this; it
/// keeps the popularity list useful). Errors don't matter.
pub fn count_click(id: &str) {
    if !id.is_empty() {
        let _ = api(&format!("/json/url/{}", enc(id)));
    }
}

// ------------------------------------------------------------ stream

#[derive(Default)]
struct Buf {
    data: VecDeque<u8>,
    /// The connection ended.
    eof: bool,
    /// The player stopped listening.
    closed: bool,
    error: Option<String>,
    /// While the decoder starts: it may read up to here, then it sees the end.
    /// Some streams never decode, and the decoder would try forever. 0 = no limit.
    limit: u64,
    /// Bytes the decoder has read so far.
    taken: u64,
}

#[derive(Default)]
struct Shared {
    buf: Mutex<Buf>,
    cv: Condvar,
}

/// Kept by the player: stops the download and shows the song title.
#[derive(Clone)]
pub struct StreamHandle {
    shared: Arc<Shared>,
    title: Arc<Mutex<String>>,
}

impl StreamHandle {
    pub fn close(&self) {
        self.shared.buf.lock().unwrap().closed = true;
        self.shared.cv.notify_all();
    }

    /// The song the station says it is playing (may be empty).
    pub fn title(&self) -> String {
        self.title.lock().unwrap().clone()
    }

    /// Why the connection ended, if it broke.
    pub fn error(&self) -> Option<String> {
        self.shared.buf.lock().unwrap().error.clone()
    }
}

/// What the decoder reads from. It waits for data when the buffer is empty.
pub struct StreamReader {
    shared: Arc<Shared>,
    pos: u64,
}

impl Read for StreamReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let deadline = Instant::now() + READ_WAIT;
        let mut b = self.shared.buf.lock().unwrap();
        let mut want = out.len();
        if b.limit > 0 {
            let room = b.limit.saturating_sub(self.pos) as usize;
            if room == 0 {
                return Ok(0);
            }
            want = want.min(room);
        }
        let out = &mut out[..want];
        loop {
            if b.closed {
                return Ok(0);
            }
            if !b.data.is_empty() {
                break;
            }
            if b.eof {
                return Ok(0);
            }
            let now = Instant::now();
            if now >= deadline {
                b.error.get_or_insert_with(|| t("Keine Daten mehr vom Sender", "No more data from the station").into());
                return Ok(0);
            }
            b = self.shared.cv.wait_timeout(b, deadline - now).unwrap().0;
        }
        let n = out.len().min(b.data.len());
        for (o, v) in out.iter_mut().zip(b.data.drain(..n)) {
            *o = v;
        }
        b.taken += n as u64;
        drop(b);
        self.shared.cv.notify_all();
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for StreamReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        match pos {
            SeekFrom::Current(0) => Ok(self.pos),
            _ => Err(io::Error::new(io::ErrorKind::Unsupported, "a live stream cannot seek")),
        }
    }
}

impl Drop for StreamReader {
    fn drop(&mut self) {
        self.shared.buf.lock().unwrap().closed = true;
        self.shared.cv.notify_all();
    }
}

/// A station that is connected and ready to be handed to the player.
pub struct Connected {
    pub decoder: rodio::Decoder<StreamReader>,
    pub handle: StreamHandle,
    /// Format as reported by the server, e.g. "MP3".
    pub codec: String,
    /// The station's name as its server sends it (may be empty).
    pub server_name: String,
}

fn stream_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .user_agent(user_agent())
        .build()
        .into()
}

/// File type hint for the decoder, from the server's content type or the directory's codec.
fn format_hint(ctype: &str, codec: &str) -> (&'static str, &'static str) {
    let c = ctype.to_ascii_lowercase();
    if c.contains("mpeg") || c.contains("mp3") {
        ("mp3", "MP3")
    } else if c.contains("aac") || c.contains("mp4") {
        ("aac", "AAC")
    } else if c.contains("ogg") || c.contains("opus") || c.contains("vorbis") {
        ("ogg", "OGG")
    } else if c.contains("flac") {
        ("flac", "FLAC")
    } else {
        match codec {
            "AAC" | "AAC+" => ("aac", "AAC"),
            "OGG" => ("ogg", "OGG"),
            "FLAC" => ("flac", "FLAC"),
            _ => ("mp3", "MP3"),
        }
    }
}

fn is_playlist(ctype: &str, url: &str) -> bool {
    let c = ctype.to_ascii_lowercase();
    let u = url.to_ascii_lowercase();
    let u = u.split(['?', '#']).next().unwrap_or("");
    c.contains("mpegurl") || c.contains("scpls") || u.ends_with(".m3u") || u.ends_with(".pls") || u.ends_with(".m3u8")
}

/// The first stream address in an M3U or PLS play list.
fn playlist_entry(text: &str) -> Option<String> {
    if text.contains("#EXT-X-") {
        // HLS: made of many small pieces, the player can't follow that
        return None;
    }
    text.lines()
        .map(str::trim)
        .map(|l| match l.split_once('=') {
            Some((k, v)) if k.to_ascii_lowercase().starts_with("file") => v.trim(),
            _ => l,
        })
        .find(|l| l.starts_with("http://") || l.starts_with("https://"))
        .map(str::to_string)
}

/// Connect to a station and get it ready to play. Blocks for a few seconds.
pub fn connect(url: &str, codec: &str) -> Result<Connected, String> {
    let agent = stream_agent();
    let mut url = url.to_string();
    for _ in 0..3 {
        let resp = agent
            .get(&url)
            .header("Icy-MetaData", "1")
            .call()
            .map_err(|e| tf!("Sender nicht erreichbar: {}", "Station not reachable: {}", e))?;
        let status = resp.status().as_u16();
        if status >= 400 {
            return Err(tf!("Sender antwortet mit Fehler {}", "Station answers with error {}", status));
        }
        let header = |k: &str| resp.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").trim().to_string();
        let ctype = header("content-type");
        if is_playlist(&ctype, &url) {
            let mut body = resp.into_body();
            let text = body.with_config().limit(256 * 1024).read_to_string().map_err(|e| e.to_string())?;
            url = playlist_entry(&text).ok_or_else(|| {
                t("Dieser Sender nutzt ein Format (HLS), das der Player nicht abspielen kann", "This station uses a format (HLS) the player can't play").to_string()
            })?;
            continue;
        }
        if ctype.to_ascii_lowercase().starts_with("text/html") {
            return Err(t("Der Sender liefert eine Webseite statt Musik", "The station returns a web page instead of music").into());
        }
        let metaint: usize = header("icy-metaint").parse().unwrap_or(0);
        let server_name = header("icy-name");
        let (hint, codec_name) = format_hint(&ctype, codec);

        let shared = Arc::new(Shared::default());
        let title = Arc::new(Mutex::new(String::new()));
        let handle = StreamHandle { shared: shared.clone(), title: title.clone() };
        let reader = resp.into_body().into_reader();
        {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("radio-download".into())
                .spawn(move || download(reader, metaint, &shared, &title))
                .map_err(|e| e.to_string())?;
        }

        // let some data arrive first, so the start doesn't stutter
        let deadline = Instant::now() + Duration::from_secs(8);
        {
            let mut b = shared.buf.lock().unwrap();
            while b.data.len() < PREBUFFER && !b.eof && Instant::now() < deadline {
                b = shared.cv.wait_timeout(b, Duration::from_millis(100)).unwrap().0;
            }
            if b.data.is_empty() {
                let e = b.error.clone();
                drop(b);
                handle.close();
                return Err(e.unwrap_or_else(|| t("Der Sender schickt keine Daten", "The station sends no data").into()));
            }
        }

        shared.buf.lock().unwrap().limit = PROBE_LIMIT;
        let mut builder = rodio::Decoder::builder()
            .with_data(StreamReader { shared: shared.clone(), pos: 0 })
            .with_seekable(false)
            .with_hint(hint);
        if ctype.starts_with("audio/") {
            builder = builder.with_mime_type(&ctype);
        }
        let built = builder.build();
        let used_up = {
            let mut b = shared.buf.lock().unwrap();
            b.limit = 0;
            b.taken >= PROBE_LIMIT
        };
        // reading up to the limit means no sound was found in it
        return match built {
            Ok(decoder) if !used_up => Ok(Connected { decoder, handle, codec: codec_name.to_string(), server_name }),
            _ => {
                handle.close();
                Err(tf!(
                    "Der Player kann diesen {}-Stream nicht abspielen – bitte einen anderen Sender wählen",
                    "The player can't play this {} stream – please choose another station",
                    codec_name
                ))
            }
        };
    }
    Err(t("Zu viele Weiterleitungen", "Too many redirects").into())
}

/// The download thread: fills the buffer and takes out the song titles.
fn download(mut reader: impl Read, metaint: usize, shared: &Shared, title: &Mutex<String>) {
    let mut chunk = vec![0u8; 16 * 1024];
    let mut audio_left = metaint;
    let mut meta_left: Option<usize> = None;
    let mut meta = Vec::new();
    loop {
        {
            let mut b = shared.buf.lock().unwrap();
            while b.data.len() > MAX_BUFFER && !b.closed {
                b = shared.cv.wait_timeout(b, Duration::from_millis(200)).unwrap().0;
            }
            if b.closed {
                return;
            }
        }
        let n = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                shared.buf.lock().unwrap().error = Some(tf!("Verbindung abgebrochen: {}", "Connection lost: {}", e));
                break;
            }
        };
        let mut audio = Vec::with_capacity(n);
        if metaint == 0 {
            audio.extend_from_slice(&chunk[..n]);
        } else {
            // the stream is: metaint bytes of sound, one length byte, length × 16 bytes of text, ...
            let mut i = 0;
            while i < n {
                match meta_left {
                    None if audio_left > 0 => {
                        let take = audio_left.min(n - i);
                        audio.extend_from_slice(&chunk[i..i + take]);
                        audio_left -= take;
                        i += take;
                    }
                    None => {
                        let len = chunk[i] as usize * 16;
                        i += 1;
                        if len == 0 {
                            audio_left = metaint;
                        } else {
                            meta.clear();
                            meta_left = Some(len);
                        }
                    }
                    Some(left) => {
                        let take = left.min(n - i);
                        meta.extend_from_slice(&chunk[i..i + take]);
                        i += take;
                        if take == left {
                            meta_left = None;
                            audio_left = metaint;
                            if let Some(s) = stream_title(&meta) {
                                *title.lock().unwrap() = s;
                            }
                        } else {
                            meta_left = Some(left - take);
                        }
                    }
                }
            }
        }
        if !audio.is_empty() {
            shared.buf.lock().unwrap().data.extend(audio);
            shared.cv.notify_all();
        }
    }
    shared.buf.lock().unwrap().eof = true;
    shared.cv.notify_all();
}

/// `StreamTitle='Artist - Song';StreamUrl='';` → `Artist - Song`
fn stream_title(meta: &[u8]) -> Option<String> {
    let end = meta.iter().position(|&b| b == 0).unwrap_or(meta.len());
    let raw = &meta[..end];
    // mostly UTF-8; older servers send Latin-1
    let text = match std::str::from_utf8(raw) {
        Ok(s) => s.to_string(),
        Err(_) => raw.iter().map(|&b| b as char).collect(),
    };
    let start = text.find("StreamTitle='")? + "StreamTitle='".len();
    let rest = &text[start..];
    let stop = rest.find("';").unwrap_or(rest.len());
    Some(rest[..stop].trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_song_titles() {
        assert_eq!(stream_title(b"StreamTitle='Artist - Song';StreamUrl='';\0\0").as_deref(), Some("Artist - Song"));
        assert_eq!(stream_title(b"StreamTitle='It's me';").as_deref(), Some("It's me"));
        assert_eq!(stream_title(b"StreamTitle='';").as_deref(), Some(""));
        assert_eq!(stream_title(b"nothing"), None);
        // Latin-1
        assert_eq!(stream_title(b"StreamTitle='Caf\xe9';").as_deref(), Some("Café"));
    }

    #[test]
    fn strips_metadata_from_the_stream() {
        // 4 bytes sound, meta block of 16 bytes, 4 bytes sound, empty meta block, 2 bytes sound
        let mut data = b"abcd".to_vec();
        data.push(1);
        let mut m = b"StreamTitle='X';".to_vec();
        m.resize(16, 0);
        data.extend(m);
        data.extend(b"efgh");
        data.push(0);
        data.extend(b"ij");
        let shared = Shared::default();
        let title = Mutex::new(String::new());
        // a reader that hands out 3 bytes at a time, so blocks are split
        struct Slow(Vec<u8>, usize);
        impl Read for Slow {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                let n = 3.min(self.0.len() - self.1).min(out.len());
                out[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
                self.1 += n;
                Ok(n)
            }
        }
        download(Slow(data, 0), 4, &shared, &title);
        let b = shared.buf.lock().unwrap();
        assert_eq!(b.data.iter().copied().collect::<Vec<u8>>(), b"abcdefghij");
        assert!(b.eof);
        assert_eq!(*title.lock().unwrap(), "X");
    }

    /// Needs the internet: `cargo test live_radio -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_radio() {
        assert!(genres().unwrap().len() > 20);
        assert!(countries().unwrap().iter().any(|c| c.code == "DE"));
        for codec in ["MP3", "AAC", "AAC+", "OGG"] {
            let q = Query { genre: "jazz".into(), codec: codec.into(), ..Default::default() };
            let list = search(&q).unwrap();
            println!("{codec}: {} stations", list.len());
            // the first station that answers must give real sound
            let mut ok = false;
            for st in list.iter().take(4) {
                let t0 = Instant::now();
                match connect(&st.url, &st.codec) {
                    Ok(c) => {
                        let n = c.decoder.take(48_000 * 2).filter(|s| s.abs() > 0.001).count();
                        println!("  {} ({}): connected in {:.1}s, {} audible samples, title: {:?}", st.name, c.codec, t0.elapsed().as_secs_f32(), n, c.handle.title());
                        c.handle.close();
                        if n > 1000 {
                            ok = true;
                            break;
                        }
                    }
                    Err(e) => println!("  {}: {e}", st.name),
                }
            }
            assert!(ok, "no {codec} station played");
        }
    }

    #[test]
    fn finds_playlist_entries() {
        assert_eq!(playlist_entry("#EXTM3U\n#EXTINF:-1,Radio\nhttp://a.b/stream\n").as_deref(), Some("http://a.b/stream"));
        assert_eq!(playlist_entry("[playlist]\nNumberOfEntries=1\nFile1=https://x.y/live\n").as_deref(), Some("https://x.y/live"));
        assert_eq!(playlist_entry("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nhttps://x/a.m3u8"), None);
        assert!(is_playlist("audio/x-mpegurl", "http://a"));
        assert!(is_playlist("", "http://a/listen.pls?x=1"));
        assert!(!is_playlist("audio/mpeg", "http://a/stream"));
        assert_eq!(format_hint("audio/aacp", "").0, "aac");
        assert_eq!(format_hint("application/octet-stream", "OGG").0, "ogg");
    }
}
