//! Media files: what we know about each file, reading and writing tags.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use lofty::config::{ParseOptions, ParsingMode, WriteOptions};
use lofty::file::{AudioFile, TaggedFile, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::{Accessor, Tag};
use serde::{Deserialize, Serialize};

pub const AUDIO_EXT: &[&str] = &[
    "mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "aac", "wma", "aiff", "aif", "ape", "wv",
    "mpc",
];
pub const VIDEO_EXT: &[&str] = &[
    "mp4", "m4v", "mkv", "avi", "mov", "wmv", "webm", "flv", "mpg", "mpeg", "ts", "m2ts", "3gp",
    "vob",
];
/// Video containers whose length can be read.
const VIDEO_READABLE: &[&str] = &["mp4", "m4v", "mov", "3gp"];
/// Music formats whose tags can be written.
const AUDIO_WRITABLE: &[&str] = &[
    "mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "aac", "aiff", "aif", "ape", "wv", "mpc",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
pub enum Kind {
    Audio,
    Video,
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if AUDIO_EXT.contains(&ext.as_str()) {
        Some(Kind::Audio)
    } else if VIDEO_EXT.contains(&ext.as_str()) {
        Some(Kind::Video)
    } else {
        None
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MediaFile {
    pub path: PathBuf,
    pub name: String,
    pub ext: String,
    pub kind: Kind,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: Option<u64>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    /// Seconds.
    pub duration: Option<u32>,
    /// kbit/s.
    pub bitrate: Option<u32>,
    pub tag_error: Option<String>,
    #[serde(skip)]
    pub selected: bool,
    #[serde(skip)]
    pub search: String,
}

impl MediaFile {
    pub fn editable(&self) -> bool {
        self.kind == Kind::Audio && AUDIO_WRITABLE.contains(&self.ext.as_str())
    }

    pub fn folder(&self) -> String {
        self.path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    }

    pub fn stem(&self) -> String {
        self.path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    /// Title to show: the tag title, or the file name if there is none.
    pub fn display_title(&self) -> (String, bool) {
        if self.title.trim().is_empty() {
            (self.stem(), false)
        } else {
            (self.title.clone(), true)
        }
    }

    pub fn refresh_search(&mut self) {
        self.search = format!(
            "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}",
            self.title, self.artist, self.album, self.genre, self.path.display()
        )
        .to_lowercase();
    }
}

fn secs(t: SystemTime) -> Option<u64> {
    t.duration_since(SystemTime::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// Read a file's size, date and (for music) its tags.
pub fn read_media(path: &Path) -> Option<MediaFile> {
    let kind = kind_of(path)?;
    let meta = std::fs::metadata(path).ok()?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut f = MediaFile {
        path: path.to_path_buf(),
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        ext: ext.clone(),
        kind,
        size: meta.len(),
        modified: meta.modified().ok().and_then(secs),
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        genre: String::new(),
        duration: None,
        bitrate: None,
        tag_error: None,
        selected: false,
        search: String::new(),
    };
    let readable = match kind {
        Kind::Audio => ext != "wma",
        Kind::Video => VIDEO_READABLE.contains(&ext.as_str()),
    };
    if readable && meta.len() > 0 {
        match open_tagged(path, false) {
            Ok(tf) => {
                let props = tf.properties();
                let d = props.duration().as_secs();
                if d > 0 {
                    f.duration = Some(d as u32);
                }
                f.bitrate = props.audio_bitrate().or(props.overall_bitrate());
                if kind == Kind::Audio {
                    if let Some(tag) = tf.primary_tag().or(tf.first_tag()) {
                        f.title = tag.title().map(|s| s.trim().to_string()).unwrap_or_default();
                        f.artist = tag.artist().map(|s| s.trim().to_string()).unwrap_or_default();
                        f.album = tag.album().map(|s| s.trim().to_string()).unwrap_or_default();
                        f.genre = tag.genre().map(|s| s.trim().to_string()).unwrap_or_default();
                    }
                }
            }
            Err(e) => {
                if kind == Kind::Audio {
                    // last resort for MP3: read the ID3 tag on its own
                    match read_id3(path) {
                        Some((t, a, al, g)) => {
                            f.title = t;
                            f.artist = a;
                            f.album = al;
                            f.genre = g;
                        }
                        None if ext == "mp3" || starts_with_id3(path) => {
                            // no tag at all is fine: one can be written
                        }
                        None => f.tag_error = Some(e),
                    }
                }
            }
        }
    }
    f.refresh_search();
    Some(f)
}

/// Lenient reading options: skips junk before the first audio frame,
/// tolerates small errors and looks at the content, not only the file ending.
fn tolerant(read_properties: bool, read_cover_art: bool) -> ParseOptions {
    ParseOptions::new()
        .parsing_mode(ParsingMode::Relaxed)
        .max_junk_bytes(8 * 1024 * 1024)
        .read_properties(read_properties)
        .read_cover_art(read_cover_art)
}

/// Open a file with lofty, trying more and more forgiving ways.
fn open_tagged(path: &Path, for_writing: bool) -> Result<TaggedFile, String> {
    let first = match Probe::open(path)
        .map_err(|e| e.to_string())
        .and_then(|p| p.options(tolerant(true, for_writing)).read().map_err(|e| e.to_string()))
    {
        Ok(tf) => return Ok(tf),
        Err(e) => e,
    };
    // the content may be another format than the ending says (e.g. an M4A named .mp3)
    for props in [true, false] {
        let r = Probe::open(path)
            .map_err(|e| e.to_string())
            .and_then(|p| p.options(tolerant(props, for_writing)).guess_file_type().map_err(|e| e.to_string()))
            .and_then(|p| p.read().map_err(|e| e.to_string()));
        if let Ok(tf) = r {
            return Ok(tf);
        }
    }
    Err(first)
}

fn starts_with_id3(path: &Path) -> bool {
    use std::io::Read;
    let mut b = [0u8; 3];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut b))
        .map(|_| &b == b"ID3")
        .unwrap_or(false)
}

fn read_id3(path: &Path) -> Option<(String, String, String, String)> {
    use id3::TagLike;
    let tag = id3::partial_tag_ok(id3::v1v2::read_from_path(path)).ok()?;
    let s = |v: Option<&str>| v.map(|s| s.trim().to_string()).unwrap_or_default();
    Some((
        s(tag.title()),
        s(tag.artist()),
        s(tag.album()),
        tag.genre_parsed().map(|g| g.trim().to_string()).unwrap_or_default(),
    ))
}

/// Write the tags straight into the ID3 block, without needing to understand the audio.
fn write_id3(path: &Path, edit: &TagEdit) -> Result<(), String> {
    use id3::TagLike;
    let existing = id3::no_tag_ok(id3::partial_tag_ok(id3::Tag::read_from_path(path)))
        .map_err(|e| crate::tf!("ID3-Tag beschädigt: {}", "ID3 tag damaged: {}", e))?;
    let (mut tag, version) = match existing {
        Some(t) => {
            let v = t.version();
            (t, if v == id3::Version::Id3v22 { id3::Version::Id3v23 } else { v })
        }
        None => (id3::Tag::new(), id3::Version::Id3v23),
    };
    let clean = |v: &String| {
        let v = v.trim();
        (!v.is_empty()).then(|| v.to_string())
    };
    if let Some(v) = &edit.title {
        match clean(v) {
            Some(v) => tag.set_title(v),
            None => tag.remove_title(),
        }
    }
    if let Some(v) = &edit.artist {
        match clean(v) {
            Some(v) => tag.set_artist(v),
            None => tag.remove_artist(),
        }
    }
    if let Some(v) = &edit.album {
        match clean(v) {
            Some(v) => tag.set_album(v),
            None => tag.remove_album(),
        }
    }
    if let Some(v) = &edit.genre {
        match clean(v) {
            Some(v) => tag.set_genre(v),
            None => tag.remove_genre(),
        }
    }
    if let Some(y) = edit.year {
        tag.set_year(y as i32);
    }
    if let Some(n) = edit.track {
        tag.set_track(n);
    }
    if let Some(n) = edit.track_total {
        tag.set_total_tracks(n);
    }
    tag.write_to_path(path, version).map_err(|e| e.to_string())
}

/// Which tags to change. `None` leaves a tag as it is; an empty string removes it.
#[derive(Clone, Debug, Default)]
pub struct TagEdit {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    /// Year of release; only written when set.
    pub year: Option<u32>,
    /// Track number on the album; only written when set.
    pub track: Option<u32>,
    pub track_total: Option<u32>,
}

impl TagEdit {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.artist.is_none()
            && self.album.is_none()
            && self.genre.is_none()
            && self.year.is_none()
            && self.track.is_none()
    }
}

pub fn write_tags(path: &Path, edit: &TagEdit) -> Result<(), String> {
    let is_mp3 = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
    match write_tags_lofty(path, edit) {
        Ok(()) => Ok(()),
        Err(e) if is_mp3 || starts_with_id3(path) => {
            write_id3(path, edit).map_err(|e2| format!("{e} / {e2}"))
        }
        Err(e) => Err(e),
    }
}

fn write_tags_lofty(path: &Path, edit: &TagEdit) -> Result<(), String> {
    let mut tf = open_tagged(path, true)?;
    if tf.primary_tag().is_none() {
        let tt = tf.primary_tag_type();
        tf.insert_tag(Tag::new(tt));
    }
    let tag = tf
        .primary_tag_mut()
        .ok_or_else(|| crate::i18n::t("Kein Tag-Bereich in dieser Datei", "No tag area in this file").to_string())?;
    let clean = |v: &String| {
        let v = v.trim();
        (!v.is_empty()).then(|| v.to_string())
    };
    if let Some(v) = &edit.title {
        match clean(v) {
            Some(v) => tag.set_title(v),
            None => tag.remove_title(),
        }
    }
    if let Some(v) = &edit.artist {
        match clean(v) {
            Some(v) => tag.set_artist(v),
            None => tag.remove_artist(),
        }
    }
    if let Some(v) = &edit.album {
        match clean(v) {
            Some(v) => tag.set_album(v),
            None => tag.remove_album(),
        }
    }
    if let Some(v) = &edit.genre {
        match clean(v) {
            Some(v) => tag.set_genre(v),
            None => tag.remove_genre(),
        }
    }
    if let Some(y) = edit.year {
        tag.set_date(lofty::tag::items::Timestamp { year: y as u16, ..Default::default() });
    }
    if let Some(n) = edit.track {
        tag.set_track(n);
    }
    if let Some(n) = edit.track_total {
        tag.set_track_total(n);
    }
    tf.save_to_path(path, WriteOptions::default())
        .map_err(|e| e.to_string())
}

/// Try to read "Artist - Title" from a file name.
pub fn guess_from_name(stem: &str) -> (Option<String>, Option<String>) {
    // strip a leading track number like "01 ", "01. ", "01 - "
    let mut s = stem.trim();
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 3 {
        let rest = s[digits..].trim_start_matches(['.', ' ', '-', '_', ')']);
        if !rest.is_empty() {
            s = rest;
        }
    }
    let s = s.replace('_', " ");
    if let Some((a, t)) = s.split_once(" - ") {
        let a = a.trim();
        let t = t.trim();
        (
            (!a.is_empty()).then(|| a.to_string()),
            (!t.is_empty()).then(|| t.to_string()),
        )
    } else {
        (None, Some(s.trim().to_string()))
    }
}

pub fn fmt_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        let s = format!("{:.1} {}", v, UNITS[u]);
        if crate::i18n::is_de() { s.replace('.', ",") } else { s }
    }
}

pub fn fmt_duration(secs: Option<u32>) -> String {
    match secs {
        None => String::new(),
        Some(s) if s >= 3600 => format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60),
        Some(s) => format!("{}:{:02}", s / 60, s % 60),
    }
}

pub fn fmt_count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(if crate::i18n::is_de() { '.' } else { ',' });
        }
        out.push(c);
    }
    out
}

/// Date as DD.MM.YYYY from seconds since 1970 (UTC).
pub fn fmt_date(secs: Option<u64>) -> String {
    let Some(secs) = secs else { return String::new() };
    let days = (secs / 86400) as i64;
    // civil from days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    if crate::i18n::is_de() { format!("{d:02}.{m:02}.{y}") } else { format!("{y}-{m:02}-{d:02}") }
}

/// Make a string safe to use as a folder name.
pub fn safe_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let t = cleaned.trim().trim_end_matches('.').trim().to_string();
    if t.is_empty() { crate::i18n::t("Unbekannt", "Unknown").into() } else { t }
}

pub fn common_genres() -> &'static [&'static str] {
    if crate::i18n::is_de() { COMMON_GENRES } else { COMMON_GENRES_EN }
}

const COMMON_GENRES_EN: &[&str] = &[
    "Pop", "Rock", "Hip-Hop", "Rap", "Electronic", "Dance", "House", "Techno", "Trance", "Jazz",
    "Blues", "Classical", "Metal", "Hard Rock", "Punk", "Indie", "Alternative", "Soul", "R&B",
    "Funk", "Reggae", "Country", "Folk", "Schlager", "Easy Listening", "Soundtrack", "Ambient",
    "Audiobook", "Podcast", "Other",
];

const COMMON_GENRES: &[&str] = &[
    "Pop", "Rock", "Hip-Hop", "Rap", "Elektro", "Dance", "House", "Techno", "Trance", "Jazz",
    "Blues", "Klassik", "Metal", "Hard Rock", "Punk", "Indie", "Alternative", "Soul", "R&B",
    "Funk", "Reggae", "Country", "Folk", "Schlager", "Volksmusik", "Soundtrack", "Ambient",
    "Hörbuch", "Podcast", "Sonstiges",
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tiny but valid WAV file: `secs` seconds of a quiet tone, varied by `seed`.
    pub fn write_wav(path: &Path, secs: u32, seed: u32) {
        let rate = 8000u32;
        let n = rate * secs;
        let mut data = Vec::with_capacity(n as usize * 2);
        for i in 0..n {
            let v = (((i * (seed + 3)) % 64) as i16 - 32) * 40;
            data.extend_from_slice(&v.to_le_bytes());
        }
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * 2).to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(&data);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b).unwrap();
    }

    fn tags(t: &str, a: &str, al: &str, g: &str) -> TagEdit {
        TagEdit {
            title: Some(t.into()),
            artist: Some(a.into()),
            album: Some(al.into()),
            genre: Some(g.into()),
            ..Default::default()
        }
    }

    #[test]
    fn write_and_read_tags() {
        let dir = std::env::temp_dir().join("medien-manager-test");
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("Künstler - Lied.wav");
        write_wav(&p, 2, 1);
        let f = read_media(&p).unwrap();
        assert_eq!(f.kind, Kind::Audio);
        assert_eq!(f.duration, Some(2));
        assert!(f.title.is_empty());
        assert!(f.editable());

        write_tags(&p, &tags("Lied", "Künstler", "Album Eins", "Rock")).unwrap();
        let f = read_media(&p).unwrap();
        assert_eq!((f.title.as_str(), f.artist.as_str(), f.album.as_str(), f.genre.as_str()), ("Lied", "Künstler", "Album Eins", "Rock"));

        // change only the genre, remove the album
        let e = TagEdit { genre: Some("Pop".into()), album: Some(String::new()), ..Default::default() };
        write_tags(&p, &e).unwrap();
        let f = read_media(&p).unwrap();
        assert_eq!(f.title, "Lied");
        assert_eq!(f.genre, "Pop");
        assert!(f.album.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_mp3_still_gets_tags() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("shots").join("broken-mp3");
        std::fs::create_dir_all(&dir).unwrap();
        // no MPEG frames at all: the strict reader gives "failed to parse Mpeg file"
        for (name, data) in [("leer.mp3", vec![0u8; 20_000]), ("muell.mp3", (0..50_000u32).map(|i| (i * 7 % 13) as u8).collect())] {
            let p = dir.join(name);
            std::fs::write(&p, &data).unwrap();
            let f = read_media(&p).unwrap();
            assert!(f.tag_error.is_none(), "{name}: {:?}", f.tag_error);
            write_tags(&p, &tags("Ego Trip", "Papa Roach", "Ego Trip", "Rock")).unwrap();
            let f = read_media(&p).unwrap();
            assert_eq!((f.title.as_str(), f.artist.as_str(), f.album.as_str(), f.genre.as_str()), ("Ego Trip", "Papa Roach", "Ego Trip", "Rock"));
            // a second change keeps the other fields
            write_tags(&p, &TagEdit { genre: Some("Nu Metal".into()), ..Default::default() }).unwrap();
            let f = read_media(&p).unwrap();
            assert_eq!((f.title.as_str(), f.genre.as_str()), ("Ego Trip", "Nu Metal"));
        }
    }

    #[test]
    fn names_and_formats() {
        assert_eq!(guess_from_name("01 - Band - Song"), (Some("Band".into()), Some("Song".into())));
        assert_eq!(guess_from_name("Nur Titel"), (None, Some("Nur Titel".into())));
        assert_eq!(fmt_size(1536), "1,5 KB");
        assert_eq!(fmt_count(1234567), "1.234.567");
        assert_eq!(fmt_duration(Some(3725)), "1:02:05");
        assert_eq!(fmt_date(Some(0)), "01.01.1970");
        assert_eq!(safe_name("AC/DC: Live?"), "AC_DC_ Live_");
    }

    /// Writes sample files for trying the program: `cargo test make_demo -- --ignored`
    #[test]
    #[ignore]
    fn make_demo() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("shots").join("demo");
        let _ = std::fs::remove_dir_all(&dir);
        let songs = [
            ("Morgenlicht", "Blaue Stunde", "Nachtfahrt", "Pop", 3),
            ("Neonregen", "Blaue Stunde", "Nachtfahrt", "Pop", 4),
            ("Stromlinie", "Konsole 7", "Prompt", "Elektro", 5),
            ("Gelbe Linie", "Konsole 7", "Prompt", "Elektro", 3),
            ("Hafenwind", "Die Leuchtfeuer", "Küste", "Rock", 6),
            ("Sturmwarnung", "Die Leuchtfeuer", "Küste", "Rock", 4),
            ("Kaffee um Vier", "Trio Ostwind", "Live im Keller", "Jazz", 7),
        ];
        for (i, (t, a, al, g, s)) in songs.iter().enumerate() {
            let p = dir.join("Musik").join(format!("{a} - {t}.wav"));
            write_wav(&p, *s, i as u32);
            write_tags(&p, &tags(t, a, al, g)).unwrap();
        }
        // untagged file and an exact copy in another folder
        write_wav(&dir.join("Downloads").join("track_0815.wav"), 2, 9);
        std::fs::create_dir_all(dir.join("Sicherung")).unwrap();
        std::fs::copy(
            dir.join("Musik").join("Blaue Stunde - Neonregen.wav"),
            dir.join("Sicherung").join("Blaue Stunde - Neonregen.wav"),
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("Videos")).unwrap();
        std::fs::write(dir.join("Videos").join("Urlaub 2026.mkv"), vec![0u8; 300_000]).unwrap();
    }
}
