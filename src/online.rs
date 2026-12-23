//! Looking up tags on the internet.
//!
//! Three free sources without an account:
//! - Deezer: fast (many requests per second), knows album, year and genre –
//!   used first for songs;
//! - Apple Music (iTunes search): reliable, but only about 20 requests a
//!   minute – used when Deezer finds nothing good;
//! - MusicBrainz, the open music database: one request a second and often
//!   overloaded – last resort for songs, but the source for audio CDs
//!   (it recognises them by their disc ID).
//! Each service has its own speed limit; several songs are looked up at
//! once and share these limits.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::cd::Toc;
use crate::i18n::t;
use crate::tf;

const UA: &str = "MediaDonkeyDesktop/0.1.0 ( local-music-organizer )";
const MB: &str = "https://musicbrainz.org/ws/2/";
const ITUNES: &str = "https://itunes.apple.com/";
const DEEZER: &str = "https://api.deezer.com/";

pub const SRC_APPLE: &str = "Apple Music";
pub const SRC_MB: &str = "MusicBrainz";
pub const SRC_DEEZER: &str = "Deezer";

/// From this score on a match is good enough to stop asking other services.
const GOOD: u32 = 75;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Candidate {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub year: Option<u32>,
    pub track: Option<u32>,
    pub track_total: Option<u32>,
    pub length_s: Option<u32>,
    /// How well it fits the file, 0–100.
    pub score: u32,
    pub source: &'static str,
    /// Deezer's ids, to fetch album details.
    pub album_id: Option<u64>,
    pub track_id: Option<u64>,
}

/// What we know about a file before looking it up.
#[derive(Clone, Debug, Default)]
pub struct Query {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Folder names that may hold artist and album: (parent, grandparent).
    pub folders: (String, String),
    pub duration: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Svc {
    Deezer,
    Apple,
    Mb,
}

enum Fail {
    /// The service asks us to slow down or is overloaded.
    Busy,
    Other(String),
}

/// At most `max` requests in any `window`, and at least `gap` between two.
struct Limiter {
    max: usize,
    window: Duration,
    gap: Duration,
    times: Mutex<VecDeque<Instant>>,
}

impl Limiter {
    fn new(max: usize, window: Duration, gap: Duration) -> Self {
        Self { max, window, gap, times: Mutex::new(VecDeque::new()) }
    }

    fn acquire(&self) {
        loop {
            let wait = {
                let mut q = self.times.lock().unwrap();
                let now = Instant::now();
                while q.front().is_some_and(|f| now.duration_since(*f) >= self.window) {
                    q.pop_front();
                }
                let since_last = q.back().map(|b| now.duration_since(*b)).unwrap_or(self.gap);
                if q.len() < self.max && since_last >= self.gap {
                    q.push_back(now);
                    return;
                }
                if q.len() >= self.max {
                    self.window.saturating_sub(now.duration_since(*q.front().unwrap()))
                } else {
                    self.gap - since_last
                }
            };
            std::thread::sleep(wait.clamp(Duration::from_millis(5), Duration::from_millis(500)));
        }
    }
}

#[derive(Clone, Debug)]
struct AlbumInfo {
    genre: String,
    year: Option<u32>,
    total: Option<u32>,
    track_ids: Vec<u64>,
    compilation: bool,
}

/// Shared by all lookups of one run (cheap to clone, safe across threads).
#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    deezer: Arc<Limiter>,
    apple: Arc<Limiter>,
    mb: Arc<Limiter>,
    mb_busy: Arc<AtomicU32>,
    apple_busy: Arc<AtomicU32>,
    albums: Arc<Mutex<HashMap<u64, Option<AlbumInfo>>>>,
    country: &'static str,
}

impl Client {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .user_agent(UA)
            .build();
        Self {
            agent: config.into(),
            // Deezer allows 50 requests in 5 s; stay a bit below
            deezer: Arc::new(Limiter::new(40, Duration::from_secs(5), Duration::from_millis(40))),
            // Apple: about 20 a minute
            apple: Arc::new(Limiter::new(18, Duration::from_secs(60), Duration::from_millis(300))),
            // MusicBrainz: one a second
            mb: Arc::new(Limiter::new(1, Duration::from_millis(1100), Duration::from_millis(1100))),
            mb_busy: Arc::new(AtomicU32::new(0)),
            apple_busy: Arc::new(AtomicU32::new(0)),
            albums: Arc::new(Mutex::new(HashMap::new())),
            country: if crate::i18n::is_de() { "DE" } else { "US" },
        }
    }

    fn get(&self, url: &str, svc: Svc) -> Result<Value, Fail> {
        match svc {
            Svc::Deezer => self.deezer.acquire(),
            Svc::Apple => self.apple.acquire(),
            Svc::Mb => self.mb.acquire(),
        }
        let mut resp = self.agent.get(url).call().map_err(|e| Fail::Other(net_error(&e.to_string())))?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_string().map_err(|e| Fail::Other(e.to_string()))?;
        if status == 503 || status == 429 || (status == 403 && svc != Svc::Deezer) {
            return Err(Fail::Busy);
        }
        if status == 404 {
            return Ok(Value::Null);
        }
        if status >= 400 {
            return Err(Fail::Other(format!("HTTP {status}")));
        }
        let v: Value = serde_json::from_str(&body).map_err(|e| Fail::Other(e.to_string()))?;
        // Deezer reports "too many requests" inside the answer
        if svc == Svc::Deezer {
            if let Some(code) = v["error"]["code"].as_u64() {
                return Err(if code == 4 { Fail::Busy } else { Fail::Other(v["error"]["message"].as_str().unwrap_or("Deezer").to_string()) });
            }
        }
        Ok(v)
    }

    /// A request that waits and tries again a few times while the service is busy.
    fn get_patient(&self, url: &str, svc: Svc, tries: u32) -> Result<Value, String> {
        for i in 0..tries {
            match self.get(url, svc) {
                Ok(v) => return Ok(v),
                Err(Fail::Busy) => std::thread::sleep(Duration::from_millis(if svc == Svc::Deezer { 800 } else { 2000 + 2000 * i as u64 })),
                Err(Fail::Other(e)) => return Err(e),
            }
        }
        Err(match svc {
            Svc::Mb => t("MusicBrainz ist gerade überlastet – bitte später nochmal versuchen", "MusicBrainz is busy right now – please try again later").into(),
            Svc::Apple => t("Apple Music bittet um eine Pause – bitte später nochmal versuchen", "Apple Music asks for a break – please try again later").into(),
            Svc::Deezer => t("Deezer bittet um eine Pause – bitte gleich nochmal versuchen", "Deezer asks for a break – please try again shortly").into(),
        })
    }

    // ------------------------------------------------------------ songs

    /// Find matching songs, best first.
    pub fn find_song(&self, q: &Query) -> Result<Vec<Candidate>, String> {
        let (artist, title) = clean_query(q);
        if title.is_empty() {
            return Err(t("Kein Titel bekannt – nichts zu suchen", "No title known – nothing to search for").into());
        }
        let fa = folder_artist(q);
        let mut found: Vec<Candidate> = Vec::new();
        let mut errors = Vec::new();
        let best = |f: &[Candidate]| f.iter().map(|c| c.score).max().unwrap_or(0);

        // 1) Deezer: exact artist + title, folder as artist, free text, title only
        let mut tries: Vec<String> = Vec::new();
        if !artist.is_empty() {
            tries.push(format!("artist:\"{}\" track:\"{}\"", dz(&artist), dz(&title)));
        }
        for f in folder_names(q).into_iter().take(2) {
            if !same(&f, &artist) {
                tries.push(format!("artist:\"{}\" track:\"{}\"", dz(&f), dz(&title)));
            }
        }
        if !artist.is_empty() {
            tries.push(format!("{} {}", dz(&artist), dz(&title)));
        }
        tries.push(format!("track:\"{}\"", dz(&title)));
        for query in tries {
            let url = format!("{DEEZER}search?q={}&limit=15", enc(&query));
            match self.get_patient(&url, Svc::Deezer, 3) {
                Ok(v) => found.extend(v["data"].as_array().into_iter().flatten().filter_map(from_deezer)),
                Err(e) => {
                    errors.push(e);
                    break;
                }
            }
            score_all(&mut found, q, &artist, &title);
            if best(&found) >= GOOD {
                break;
            }
        }

        // 2) Apple Music when Deezer had nothing good
        if best(&found) < GOOD && self.apple_busy.load(Ordering::Relaxed) < 3 {
            let a = if artist.is_empty() { fa.clone() } else { artist.clone() };
            let term = if a.is_empty() { title.clone() } else { format!("{a} {title}") };
            let url = format!("{ITUNES}search?term={}&media=music&entity=song&limit=12&country={}", enc(&term), self.country);
            match self.get(&url, Svc::Apple) {
                Ok(v) => {
                    self.apple_busy.store(0, Ordering::Relaxed);
                    found.extend(v["results"].as_array().into_iter().flatten().map(from_itunes));
                }
                Err(Fail::Busy) => {
                    self.apple_busy.fetch_add(1, Ordering::Relaxed);
                }
                Err(Fail::Other(e)) => errors.push(e),
            }
            score_all(&mut found, q, &artist, &title);
        }

        // 3) MusicBrainz as last resort, skipped while it is overloaded
        if best(&found) < 60 && self.mb_busy.load(Ordering::Relaxed) < 2 {
            let mut query = format!("recording:\"{}\" AND video:false", lucene(&title));
            let a = if artist.is_empty() { fa.clone() } else { artist.clone() };
            if !a.is_empty() {
                query.push_str(&format!(" AND artist:\"{}\"", lucene(&a)));
            }
            let url = format!("{MB}recording/?query={}&limit=15&fmt=json", enc(&query));
            match self.get(&url, Svc::Mb) {
                Ok(v) => {
                    self.mb_busy.store(0, Ordering::Relaxed);
                    found.extend(v["recordings"].as_array().into_iter().flatten().filter_map(|r| from_mb_recording(r, &title)));
                }
                Err(Fail::Busy) => {
                    self.mb_busy.fetch_add(1, Ordering::Relaxed);
                }
                Err(Fail::Other(_)) => {
                    self.mb_busy.fetch_add(1, Ordering::Relaxed);
                }
            }
            score_all(&mut found, q, &artist, &title);
        }

        found.sort_by(|a, b| b.score.cmp(&a.score).then(a.year.unwrap_or(9999).cmp(&b.year.unwrap_or(9999))));
        let mut seen = std::collections::HashSet::new();
        found.retain(|c| seen.insert((norm(&c.title), norm(&c.artist), norm(&c.album))));
        found.truncate(6);

        // album details (genre, year, track number) for the best Deezer matches
        for c in found.iter_mut().filter(|c| c.source == SRC_DEEZER).take(4) {
            if let Some(info) = c.album_id.and_then(|id| self.deezer_album(id)) {
                c.genre = info.genre.clone();
                c.year = info.year;
                c.track_total = info.total;
                c.track = c.track_id.and_then(|tid| info.track_ids.iter().position(|x| *x == tid)).map(|p| p as u32 + 1);
                if info.compilation {
                    c.score = c.score.saturating_sub(6);
                }
            }
        }
        // equally good: the older release is usually the original album
        found.sort_by(|a, b| b.score.cmp(&a.score).then(a.year.unwrap_or(9999).cmp(&b.year.unwrap_or(9999))));
        // borrow a genre from another match of the same artist
        let snapshot = found.clone();
        for c in found.iter_mut().filter(|c| c.genre.is_empty()) {
            if let Some(g) = snapshot
                .iter()
                .filter(|o| !o.genre.is_empty() && similarity(&o.artist, &c.artist) > 0.8)
                .max_by_key(|o| o.score)
                .map(|o| o.genre.clone())
            {
                c.genre = g;
            }
        }
        if found.is_empty() {
            if let Some(e) = errors.into_iter().next() {
                return Err(e);
            }
        }
        Ok(found)
    }

    /// Genre, year and track list of a Deezer album (asked once per album).
    fn deezer_album(&self, id: u64) -> Option<AlbumInfo> {
        if let Some(hit) = self.albums.lock().unwrap().get(&id) {
            return hit.clone();
        }
        let info = self.get_patient(&format!("{DEEZER}album/{id}"), Svc::Deezer, 3).ok().filter(|v| !v.is_null()).map(|v| AlbumInfo {
            genre: v["genres"]["data"].as_array().and_then(|g| g.first()).and_then(|g| g["name"].as_str()).unwrap_or("").to_string(),
            year: year_of(v["release_date"].as_str().unwrap_or("")),
            total: v["nb_tracks"].as_u64().map(|n| n as u32),
            track_ids: v["tracks"]["data"].as_array().into_iter().flatten().filter_map(|t| t["id"].as_u64()).collect(),
            compilation: v["record_type"] == "compile",
        });
        self.albums.lock().unwrap().insert(id, info.clone());
        info
    }

    // ------------------------------------------------------------ CDs

    /// Look an audio CD up on MusicBrainz; the genre comes from Apple Music.
    pub fn find_cd(&self, toc: &Toc) -> Result<Vec<CdRelease>, String> {
        let id = toc.disc_id();
        let n = toc.audio_tracks().len();
        let url = format!(
            "{MB}discid/{id}?toc={}&inc=recordings+artist-credits+release-groups&fmt=json",
            toc.toc_param()
        );
        let v = self.get_patient(&url, Svc::Mb, 4)?;
        let releases: Vec<&Value> = match v.get("releases").and_then(|r| r.as_array()) {
            Some(list) => list.iter().collect(),
            None => Vec::new(),
        };
        let mut out = Vec::new();
        for r in releases {
            // the medium that is this disc: same disc ID, otherwise same number of tracks
            let media: Vec<&Value> = r["media"].as_array().map(|m| m.iter().collect()).unwrap_or_default();
            let medium = media
                .iter()
                .find(|m| m["discs"].as_array().is_some_and(|d| d.iter().any(|x| x["id"] == id.as_str())))
                .or_else(|| media.iter().find(|m| m["track-count"].as_u64() == Some(n as u64)))
                .copied();
            let Some(medium) = medium else { continue };
            let album_artist = credit(&r["artist-credit"]);
            let tracks: Vec<CdTrackInfo> = medium["tracks"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|tr| {
                    let a = credit(&tr["artist-credit"]);
                    CdTrackInfo {
                        title: tr["title"].as_str().unwrap_or("").to_string(),
                        artist: if a.is_empty() { album_artist.clone() } else { a },
                    }
                })
                .collect();
            let disc_no = medium["position"].as_u64().unwrap_or(1);
            let mut title = r["title"].as_str().unwrap_or("").to_string();
            if media.len() > 1 {
                title = format!("{title} (CD {disc_no})");
            }
            out.push(CdRelease {
                title,
                artist: album_artist,
                year: year_of(r["date"].as_str().unwrap_or("")),
                genre: String::new(),
                country: r["country"].as_str().unwrap_or("").to_string(),
                tracks,
                source: SRC_MB,
            });
        }
        // a genre for each album from Apple Music
        let mut cache: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        for rel in &mut out {
            let key = format!("{} {}", rel.artist, rel.title);
            if let Some(g) = cache.get(&key) {
                rel.genre = g.clone();
                continue;
            }
            if let Ok(g) = self.album_genre(&rel.artist, &rel.title) {
                rel.genre = g.clone();
                cache.insert(key, g);
            }
        }
        Ok(out)
    }

    /// Genre (and year, if missing) of an album from Apple Music.
    pub fn album_genre(&self, artist: &str, album: &str) -> Result<String, String> {
        let term = format!("{artist} {}", strip_brackets(album));
        let url = format!("{ITUNES}search?term={}&media=music&entity=album&limit=8&country={}", enc(&term), self.country);
        let v = self.get_patient(&url, Svc::Apple, 2)?;
        let best = v["results"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                let s = similarity(r["artistName"].as_str().unwrap_or(""), artist) * 0.5
                    + similarity(&clean_album(r["collectionName"].as_str().unwrap_or("")), album) * 0.5;
                (s, r["primaryGenreName"].as_str().unwrap_or("").to_string())
            })
            .filter(|(s, g)| *s > 0.6 && !g.is_empty())
            .max_by(|a, b| a.0.total_cmp(&b.0));
        best.map(|b| b.1).ok_or_else(|| String::new())
    }
}

#[derive(Clone, Debug, Default)]
pub struct CdTrackInfo {
    pub title: String,
    pub artist: String,
}

#[derive(Clone, Debug, Default)]
pub struct CdRelease {
    pub title: String,
    pub artist: String,
    pub year: Option<u32>,
    pub genre: String,
    pub country: String,
    pub tracks: Vec<CdTrackInfo>,
    pub source: &'static str,
}

impl CdRelease {
    pub fn label(&self) -> String {
        let mut s = format!("{} – {}", self.artist, self.title);
        let mut extra = Vec::new();
        if let Some(y) = self.year {
            extra.push(y.to_string());
        }
        if !self.country.is_empty() {
            extra.push(self.country.clone());
        }
        if !extra.is_empty() {
            s.push_str(&format!(" ({})", extra.join(", ")));
        }
        s
    }
}

// ------------------------------------------------------------ parsing

fn from_itunes(r: &Value) -> Candidate {
    Candidate {
        title: r["trackName"].as_str().unwrap_or("").to_string(),
        artist: r["artistName"].as_str().unwrap_or("").to_string(),
        album: clean_album(r["collectionName"].as_str().unwrap_or("")),
        genre: r["primaryGenreName"].as_str().unwrap_or("").to_string(),
        year: year_of(r["releaseDate"].as_str().unwrap_or("")),
        track: r["trackNumber"].as_u64().map(|n| n as u32),
        track_total: r["trackCount"].as_u64().map(|n| n as u32),
        length_s: r["trackTimeMillis"].as_u64().map(|ms| (ms / 1000) as u32),
        score: 0,
        source: SRC_APPLE,
        ..Default::default()
    }
}

fn from_deezer(r: &Value) -> Option<Candidate> {
    // the short title leaves out "(Remastered 2011)" and the like
    let title = r["title_short"].as_str().filter(|s| !s.is_empty()).or_else(|| r["title"].as_str())?;
    Some(Candidate {
        title: title.to_string(),
        artist: r["artist"]["name"].as_str().unwrap_or("").to_string(),
        album: r["album"]["title"].as_str().unwrap_or("").to_string(),
        length_s: r["duration"].as_u64().map(|s| s as u32),
        source: SRC_DEEZER,
        album_id: r["album"]["id"].as_u64(),
        track_id: r["id"].as_u64(),
        ..Default::default()
    })
}

/// Quotes would end a Deezer search field early.
fn dz(s: &str) -> String {
    s.replace('"', " ").trim().to_string()
}

fn from_mb_recording(r: &Value, wanted_title: &str) -> Option<Candidate> {
    let title = r["title"].as_str()?.to_string();
    let dis = r["disambiguation"].as_str().unwrap_or("").to_lowercase();
    // live/remix/demo versions only when asked for
    let wanted = wanted_title.to_lowercase();
    if ["live", "remix", "demo", "instrumental", "karaoke"].iter().any(|w| dis.contains(w) && !wanted.contains(w)) {
        return None;
    }
    // the best release: official studio album, oldest first
    let releases = r["releases"].as_array()?;
    let rank = |rel: &Value| {
        let rg = &rel["release-group"];
        let mut s = 0i32;
        if rel["status"] == "Official" {
            s += 4;
        }
        if rg["primary-type"] == "Album" {
            s += 3;
        } else if rg["primary-type"] == "Single" || rg["primary-type"] == "EP" {
            s += 1;
        }
        if rg["secondary-types"].as_array().is_none_or(|a| a.is_empty()) {
            s += 3;
        }
        s
    };
    let best = releases.iter().max_by(|a, b| {
        rank(a).cmp(&rank(b)).then_with(|| {
            // older date wins
            let da = a["date"].as_str().filter(|d| !d.is_empty()).unwrap_or("9999");
            let db = b["date"].as_str().filter(|d| !d.is_empty()).unwrap_or("9999");
            db.cmp(da)
        })
    })?;
    // bootlegs and promos only: not a reliable source for album tags
    if best["status"] != "Official" {
        return None;
    }
    let medium = best["media"].as_array().and_then(|m| m.first());
    let track = medium
        .and_then(|m| m["track"].as_array())
        .and_then(|t| t.first())
        .and_then(|t| t["number"].as_str())
        .and_then(|n| n.parse().ok());
    let track_total = medium.and_then(|m| m["track-count"].as_u64()).map(|n| n as u32);
    let year = year_of(best["date"].as_str().unwrap_or("")).or_else(|| year_of(r["first-release-date"].as_str().unwrap_or("")));
    Some(Candidate {
        title,
        artist: credit(&r["artist-credit"]),
        album: best["title"].as_str().unwrap_or("").to_string(),
        genre: String::new(),
        year,
        track,
        track_total,
        length_s: r["length"].as_u64().map(|ms| (ms / 1000) as u32),
        score: 0,
        source: SRC_MB,
        ..Default::default()
    })
}

/// "Artist feat. Other" from a MusicBrainz artist credit.
fn credit(v: &Value) -> String {
    v.as_array()
        .map(|parts| {
            parts
                .iter()
                .map(|p| format!("{}{}", p["name"].as_str().unwrap_or(""), p["joinphrase"].as_str().unwrap_or("")))
                .collect::<String>()
        })
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn year_of(date: &str) -> Option<u32> {
    date.get(0..4).and_then(|y| y.parse().ok()).filter(|y| (1900..=2100).contains(y))
}

/// Apple adds " - Single" / " - EP" to album names.
fn clean_album(s: &str) -> String {
    s.trim_end_matches(" - Single").trim_end_matches(" - EP").trim().to_string()
}

// ------------------------------------------------------------ matching

/// Strip a leading track number ("01 ", "01 - ", "1. ") and spare spaces.
pub fn strip_track_no(s: &str) -> String {
    let s = s.trim();
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 3 {
        let rest = s[digits..].trim_start_matches(['.', ' ', '-', '_', ')']).trim();
        if !rest.is_empty() {
            return rest.to_string();
        }
    }
    s.to_string()
}

/// Artist and title to search with, cleaned from what the file has.
fn clean_query(q: &Query) -> (String, String) {
    let mut title = strip_track_no(&q.title);
    let mut artist = strip_track_no(&q.artist);
    // tags that are only numbers or copies of the title are no artist
    if artist.chars().all(|c| c.is_ascii_digit() || c.is_whitespace()) || same(&artist, &title) {
        artist.clear();
    }
    if let Some((a, t)) = title.split_once(" - ") {
        if artist.is_empty() {
            artist = a.trim().to_string();
            title = t.trim().to_string();
        }
    }
    (artist, strip_brackets(&title))
}

/// A folder name that might be the artist: the grandparent when the parent
/// looks like an album, otherwise the parent.
fn folder_artist(q: &Query) -> String {
    let (parent, grand) = (&q.folders.0, &q.folders.1);
    let generic = |s: &str| {
        let l = s.to_lowercase();
        l.is_empty() || ["musik", "music", "audio", "mp3", "downloads", "daten", "sonstiges", "various", "diverse"].contains(&l.as_str()) || l.len() < 2
    };
    let pick = if !generic(grand) && !generic(parent) && !q.album.is_empty() && similarity(parent, &q.album) > 0.6 {
        grand
    } else if !generic(parent) {
        parent
    } else {
        grand
    };
    if generic(pick) { String::new() } else { strip_brackets(&strip_track_no(pick)) }
}

/// All folder names that might be the artist, likeliest first
/// (e.g. "Queen\A Night at the Opera\…" gives both names).
fn folder_names(q: &Query) -> Vec<String> {
    let mut out = Vec::new();
    let first = folder_artist(q);
    if !first.is_empty() {
        out.push(first);
    }
    for f in [&q.folders.0, &q.folders.1] {
        let l = f.to_lowercase();
        let generic = l.len() < 2 || ["musik", "music", "audio", "mp3", "downloads", "daten", "sonstiges", "various", "diverse"].contains(&l.as_str());
        let name = strip_brackets(&strip_track_no(f));
        if !generic && !out.iter().any(|o| same(o, &name)) {
            out.push(name);
        }
    }
    out
}

fn strip_brackets(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.is_empty() { s.trim().to_string() } else { out }
}

pub fn norm(s: &str) -> String {
    let lower = s.to_lowercase().replace('&', " and ").replace('ß', "ss");
    strip_brackets(&lower)
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn same(a: &str, b: &str) -> bool {
    !a.is_empty() && norm(a) == norm(b)
}

/// How alike two names are, 0..1 (shared words, ignoring case and brackets).
pub fn similarity(a: &str, b: &str) -> f32 {
    let (a, b) = (norm(a), norm(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let wa: Vec<&str> = a.split(' ').collect();
    let wb: Vec<&str> = b.split(' ').collect();
    let common = wa.iter().filter(|w| wb.contains(w)).count() as f32;
    let dice = 2.0 * common / (wa.len() + wb.len()) as f32;
    let contains = if a.contains(&b) || b.contains(&a) { 0.85 } else { 0.0 };
    dice.max(contains)
}

fn score_all(found: &mut [Candidate], q: &Query, artist: &str, title: &str) {
    let folders = folder_names(q);
    for c in found.iter_mut() {
        let ts = similarity(title, &c.title);
        let as_ = if !artist.is_empty() {
            similarity(artist, &c.artist)
        } else if !folders.is_empty() {
            folders.iter().map(|f| similarity(f, &c.artist)).fold(0.0, f32::max)
        } else {
            0.5
        };
        let dur = match (q.duration, c.length_s) {
            (Some(a), Some(b)) => {
                let d = a.abs_diff(b);
                if d <= 3 { 1.0 } else if d <= 10 { 0.5 } else if d <= 30 { 0.1 } else { 0.0 }
            }
            _ => 0.5,
        };
        let mut s = ts * 50.0 + as_ * 35.0 + dur * 15.0;
        if !q.album.is_empty() && similarity(&q.album, &c.album) > 0.7 {
            s += 5.0;
        } else if folders.iter().any(|f| similarity(f, &c.album) > 0.8) {
            // the folder is named like this album
            s += 5.0;
        }
        // prefer the original album over compilations and live versions
        let al = c.album.to_lowercase();
        let album_wanted = q.album.to_lowercase();
        for hint in [
            "live", "greatest hits", "best of", "soundtrack", "the hits", "karaoke", "bravo hits", "remix", "collection", "essential",
            "anthology", "platinum", "gold", "the very best", "hits", "compilation", "kuschelrock", "dance hits", "unplugged", "anniversary", "expanded", "deluxe", "edition", "remaster", "mtv", "this is it", "acoustic", "version",
        ] {
            if al.contains(hint) && !album_wanted.contains(hint) {
                s -= 6.0;
                break;
            }
        }
        let tl = c.title.to_lowercase();
        let title_wanted = title.to_lowercase();
        for hint in ["live", "remix", "edit)", "version", "remaster", "demo", "instrumental", "karaoke", "acoustic"] {
            if tl.contains(hint) && !title_wanted.contains(hint) {
                s -= 4.0;
                break;
            }
        }
        c.score = s.clamp(0.0, 100.0).round() as u32;
    }
}

/// Explain a network failure in plain words.
fn net_error(e: &str) -> String {
    let l = e.to_lowercase();
    if l.contains("dns") || l.contains("resolve") || l.contains("connect") || l.contains("host") {
        tf!("Keine Internetverbindung ({})", "No internet connection ({})", e)
    } else if l.contains("timeout") || l.contains("timed out") {
        t("Zeitüberschreitung – der Dienst antwortet nicht", "Timeout – the service doesn't answer").into()
    } else {
        e.to_string()
    }
}

/// Escape quotes for a MusicBrainz search.
fn lucene(s: &str) -> String {
    s.replace('\\', " ").replace('"', " ")
}

/// Percent-encode a URL part.
pub fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_messy_tags() {
        let q = Query { title: "03 Hört euch den hier an".into(), artist: "03".into(), ..Default::default() };
        assert_eq!(clean_query(&q), (String::new(), "Hört euch den hier an".into()));
        let q = Query { title: "Fettes Brot - Jein (Remastered)".into(), ..Default::default() };
        assert_eq!(clean_query(&q), ("Fettes Brot".into(), "Jein".into()));
        let q = Query {
            title: "Crash".into(),
            artist: "01 12 Stones".into(),
            ..Default::default()
        };
        assert_eq!(clean_query(&q).0, "12 Stones");
    }

    #[test]
    fn folder_gives_artist() {
        let q = Query {
            title: "x".into(),
            album: "Lauschgift".into(),
            folders: ("Lauschgift".into(), "Die Fantastischen Vier".into()),
            ..Default::default()
        };
        assert_eq!(folder_artist(&q), "Die Fantastischen Vier");
        let q = Query { folders: ("Eminem".into(), "Audio".into()), ..Default::default() };
        assert_eq!(folder_artist(&q), "Eminem");
        let q = Query { folders: ("Musik".into(), "Daten".into()), ..Default::default() };
        assert_eq!(folder_artist(&q), "");
    }

    #[test]
    fn ranking_prefers_the_right_song() {
        let q = Query { title: "Bohemian Rhapsody".into(), artist: "Queen".into(), duration: Some(355), ..Default::default() };
        let mut list = vec![
            Candidate { title: "Bohemian Rhapsody".into(), artist: "Queen".into(), album: "Live Killers".into(), length_s: Some(360), ..Default::default() },
            Candidate { title: "Bohemian Rhapsody".into(), artist: "Queen".into(), album: "A Night at the Opera".into(), length_s: Some(354), ..Default::default() },
            Candidate { title: "Bohemian Like You".into(), artist: "The Dandy Warhols".into(), album: "x".into(), length_s: Some(210), ..Default::default() },
        ];
        score_all(&mut list, &q, "Queen", "Bohemian Rhapsody");
        assert!(list[1].score > list[0].score);
        assert!(list[0].score > list[2].score + 30);
        assert!(list[1].score >= 95);
    }

    #[test]
    fn parses_service_answers() {
        let it: Value = serde_json::from_str(
            r#"{"trackName":"Jein","artistName":"Fettes Brot","collectionName":"Jein - Single","primaryGenreName":"Hip-Hop/Rap","releaseDate":"1996-02-12T08:00:00Z","trackNumber":1,"trackCount":4,"trackTimeMillis":263000}"#,
        )
        .unwrap();
        let c = from_itunes(&it);
        assert_eq!((c.album.as_str(), c.genre.as_str(), c.year, c.track, c.length_s), ("Jein", "Hip-Hop/Rap", Some(1996), Some(1), Some(263)));

        let mb: Value = serde_json::from_str(
            r#"{"title":"Jein","length":263000,"disambiguation":"","artist-credit":[{"name":"Fettes Brot","joinphrase":" feat. "},{"name":"Gast"}],
            "releases":[
              {"title":"Jein (Live)","status":"Official","date":"2001","release-group":{"primary-type":"Album","secondary-types":["Live"]},"media":[{"track":[{"number":"5"}],"track-count":20}]},
              {"title":"Außen Top Hits, innen Geschmack","status":"Official","date":"1996-03-04","release-group":{"primary-type":"Album"},"media":[{"track":[{"number":"7"}],"track-count":14}]}
            ]}"#,
        )
        .unwrap();
        let c = from_mb_recording(&mb, "Jein").unwrap();
        assert_eq!(c.artist, "Fettes Brot feat. Gast");
        assert_eq!(c.album, "Außen Top Hits, innen Geschmack");
        assert_eq!((c.year, c.track, c.track_total), (Some(1996), Some(7), Some(14)));
        let live: Value = serde_json::from_str(r#"{"title":"Jein","disambiguation":"live, 2001","releases":[]}"#).unwrap();
        assert!(from_mb_recording(&live, "Jein").is_none());
    }

    #[test]
    fn url_parts_are_encoded() {
        assert_eq!(enc("AC/DC & Ö"), "AC%2FDC%20%26%20%C3%96");
    }

    /// Asks the real services; run by hand with `cargo test online -- --ignored`.
    #[test]
    #[ignore]
    fn live_lookup() {
        let c = Client::new();
        let q = Query { title: "Bohemian Rhapsody".into(), artist: "Queen".into(), duration: Some(355), ..Default::default() };
        let r = c.find_song(&q).unwrap();
        for x in &r {
            eprintln!("{:>3} {:<12} {} – {} – {} ({:?}) [{}]", x.score, x.source, x.artist, x.title, x.album, x.year, x.genre);
        }
        assert!(r[0].score >= 90 && r[0].artist == "Queen" && !r[0].genre.is_empty());
    }
}

#[cfg(test)]
mod live_cd {
    /// Asks MusicBrainz for its sample disc; run by hand with `-- --ignored`.
    #[test]
    #[ignore]
    fn live_cd_lookup() {
        let offsets = [150u32, 15363, 32314, 46592, 63414, 80489];
        let toc = crate::cd::Toc {
            first: 1,
            last: 6,
            tracks: offsets.iter().enumerate().map(|(i, o)| crate::cd::TocTrack { number: i as u8 + 1, lba: o - 150, audio: true }).collect(),
            leadout: 95462 - 150,
        };
        let r = super::Client::new().find_cd(&toc).unwrap();
        for rel in &r {
            eprintln!("{} [{}] {:?}", rel.label(), rel.genre, rel.tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>());
        }
        assert!(!r.is_empty());
        assert_eq!(r[0].tracks.len(), 6);
        assert!(r[0].tracks.iter().all(|t| !t.title.is_empty()));
    }
}

#[cfg(test)]
mod live_speed {
    use super::*;

    /// Ten well-known songs with messy tags, looked up like the app does
    /// (several at once); run by hand with `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn ten_songs_quickly() {
        let q = |title: &str, artist: &str, parent: &str, grand: &str, dur: u32| Query {
            title: title.into(),
            artist: artist.into(),
            album: String::new(),
            folders: (parent.into(), grand.into()),
            duration: Some(dur),
        };
        let songs = vec![
            q("03 Bohemian Rhapsody", "03", "A Night at the Opera", "Queen", 355),
            q("Billie Jean", "Michael Jackson", "", "", 294),
            q("01 Smells Like Teen Spirit", "", "Nevermind", "Nirvana", 301),
            q("Africa", "Toto", "Musik", "Daten", 295),
            q("Hotel California (Remastered)", "Eagles", "", "", 391),
            q("Wonderwall", "01", "Oasis", "Audio", 258),
            q("Rolling in the Deep", "Adele", "21", "Adele", 228),
            q("Take On Me", "a-ha", "", "", 225),
            q("Seven Nation Army", "The White Stripes", "", "", 232),
            q("Clocks", "Coldplay", "", "", 307),
        ];
        let client = Client::new();
        let t0 = Instant::now();
        let results: Vec<(usize, Result<Vec<Candidate>, String>, f32)> = std::thread::scope(|s| {
            let handles: Vec<_> = songs
                .iter()
                .enumerate()
                .map(|(i, sq)| {
                    let c = client.clone();
                    s.spawn(move || {
                        let t = Instant::now();
                        (i, c.find_song(sq), t.elapsed().as_secs_f32())
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let total = t0.elapsed().as_secs_f32();
        let mut good = 0;
        for (i, r, secs) in &results {
            match r {
                Ok(c) if !c.is_empty() => {
                    let b = &c[0];
                    if b.score >= 80 {
                        good += 1;
                    }
                    eprintln!("{secs:5.1}s {:>3} [{}] {} – {} – {} ({:?}) #{:?} [{}]", b.score, b.source, b.artist, b.title, b.album, b.year, b.track, b.genre);
                }
                Ok(_) => eprintln!("{secs:5.1}s song {i}: no match"),
                Err(e) => eprintln!("{secs:5.1}s song {i}: {e}"),
            }
        }
        eprintln!("total {total:.1}s, {good}/10 good");
        assert!(total < 30.0, "took {total:.1}s");
        assert!(good >= 8);
    }
}
