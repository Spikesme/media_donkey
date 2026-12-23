//! Work that runs in the background: searching drives, saving tags, moving,
//! recycling and comparing files.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use eframe::egui;
use rayon::prelude::*;

use crate::i18n::t;
use crate::model::{self, Kind, MediaFile, TagEdit};
use crate::{cd, encode, online, tf};

pub enum Msg {
    Status(String),
    Progress { done: usize, total: usize },
    Found(Vec<MediaFile>),
    ScanDone { cancelled: bool, secs: f32, roots: Vec<PathBuf> },
    TagsSaved(Vec<(PathBuf, Result<MediaFile, String>)>),
    Moved(Vec<(PathBuf, Result<PathBuf, String>)>),
    /// Results of removing files; `true` when deleted for good instead of recycled.
    Trashed(Vec<(PathBuf, Result<(), String>)>, bool),
    Dups { groups: Vec<DupGroup>, cancelled: bool },
    /// Tag suggestions from the internet.
    Lookup { results: Vec<LookupResult>, cancelled: bool },
    /// An audio CD was read (and looked up).
    CdInfo(Result<CdDisc, String>),
    /// Tracks were ripped from a CD.
    Ripped { results: Vec<(PathBuf, Result<MediaFile, String>)>, cancelled: bool, warnings: Vec<String> },
}

pub struct LookupInput {
    pub path: PathBuf,
    pub query: online::Query,
}

pub struct LookupResult {
    pub path: PathBuf,
    pub cands: Vec<online::Candidate>,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CdDisc {
    pub drive: char,
    pub toc: cd::Toc,
    pub releases: Vec<online::CdRelease>,
    pub lookup_error: Option<String>,
}

pub struct RipTrack {
    pub number: u8,
    pub lba: u32,
    pub sectors: u32,
    pub path: PathBuf,
    pub tags: TagEdit,
}

#[derive(Clone, Debug)]
pub struct DupGroup {
    pub paths: Vec<PathBuf>,
    pub size: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum DupMode {
    Content,
    TitleArtist,
    FileName,
}

impl DupMode {
    pub fn label(self) -> &'static str {
        match self {
            DupMode::Content => t("Gleicher Inhalt (exakte Kopie)", "Same content (exact copy)"),
            DupMode::TitleArtist => t("Gleicher Titel + Interpret", "Same title + artist"),
            DupMode::FileName => t("Gleicher Dateiname", "Same file name"),
        }
    }
}

pub struct Job {
    pub title: String,
    pub rx: Receiver<Msg>,
    pub cancel: Arc<AtomicBool>,
    pub status: String,
    pub done: usize,
    pub total: usize,
}

fn start(title: &str, ctx: &egui::Context, f: impl FnOnce(Sender<Msg>, Arc<AtomicBool>, Repaint) + Send + 'static) -> Job {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let repaint = Repaint(ctx.clone());
    std::thread::spawn(move || f(tx, c2, repaint));
    Job {
        title: title.to_string(),
        rx,
        cancel,
        status: String::new(),
        done: 0,
        total: 0,
    }
}

#[derive(Clone)]
pub struct Repaint(egui::Context);
impl Repaint {
    fn send(&self, tx: &Sender<Msg>, m: Msg) {
        let _ = tx.send(m);
        self.0.request_repaint();
    }
}

// ---------------------------------------------------------------- scanning

const SKIP_DIRS: &[&str] = &[
    "windows",
    "$recycle.bin",
    "system volume information",
    "programdata",
    "appdata",
    "$winreagent",
    "$windows.~bt",
    "$windows.~ws",
    "recovery",
    "msocache",
    "node_modules",
    "proc",
    "sys",
    "dev",
];

pub struct ScanOptions {
    pub roots: Vec<PathBuf>,
    pub audio: bool,
    pub video: bool,
    pub skip_system: bool,
}

pub fn scan(ctx: &egui::Context, opts: ScanOptions) -> Job {
    start(t("Suche nach Medien", "Searching for media"), ctx, move |tx, cancel, rp| {
        let t0 = Instant::now();
        let mut paths: Vec<PathBuf> = Vec::new();
        let mut seen_dirs = 0usize;
        for root in &opts.roots {
            let mut stack = vec![root.clone()];
            while let Some(dir) = stack.pop() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                seen_dirs += 1;
                if seen_dirs % 200 == 1 {
                    rp.send(&tx, Msg::Status(tf!("Durchsuche {}", "Searching {}", dir.display())));
                    rp.send(&tx, Msg::Progress { done: paths.len(), total: 0 });
                }
                let Ok(rd) = std::fs::read_dir(&dir) else { continue };
                for entry in rd.flatten() {
                    let Ok(ft) = entry.file_type() else { continue };
                    if ft.is_symlink() {
                        continue;
                    }
                    let p = entry.path();
                    if ft.is_dir() {
                        if opts.skip_system {
                            let name = entry.file_name().to_string_lossy().to_lowercase();
                            if name.starts_with('.') || SKIP_DIRS.contains(&name.as_str()) {
                                continue;
                            }
                        }
                        stack.push(p);
                    } else if let Some(k) = model::kind_of(&p) {
                        if (k == Kind::Audio && opts.audio) || (k == Kind::Video && opts.video) {
                            paths.push(p);
                        }
                    }
                }
            }
        }
        // overlapping roots (e.g. D:\ and D:\Musik) must not give doubles
        let mut uniq = HashSet::new();
        paths.retain(|p| uniq.insert(p.clone()));
        let total = paths.len();
        rp.send(&tx, Msg::Status(tf!("Lese Tags von {} Dateien", "Reading tags of {} files", model::fmt_count(total))));
        rp.send(&tx, Msg::Progress { done: 0, total });
        let done = std::sync::atomic::AtomicUsize::new(0);
        paths.par_chunks(48).for_each(|chunk| {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let batch: Vec<MediaFile> = chunk.iter().filter_map(|p| model::read_media(p)).collect();
            let d = done.fetch_add(chunk.len(), Ordering::Relaxed) + chunk.len();
            let _ = tx.send(Msg::Found(batch));
            rp.send(&tx, Msg::Progress { done: d, total });
        });
        rp.send(
            &tx,
            Msg::ScanDone {
                cancelled: cancel.load(Ordering::Relaxed),
                secs: t0.elapsed().as_secs_f32(),
                roots: opts.roots.clone(),
            },
        );
    })
}

// ---------------------------------------------------------------- tags

pub fn save_tags(ctx: &egui::Context, edits: Vec<(PathBuf, TagEdit)>) -> Job {
    start(t("Tags speichern", "Saving tags"), ctx, move |tx, cancel, rp| {
        let total = edits.len();
        let mut out = Vec::new();
        for (i, (path, edit)) in edits.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            rp.send(&tx, Msg::Status(tf!("Speichere {}", "Saving {}", file_name(&path))));
            let r = model::write_tags(&path, &edit).and_then(|_| {
                model::read_media(&path).ok_or_else(|| t("Datei nach dem Speichern nicht lesbar", "File not readable after saving").into())
            });
            out.push((path, r));
            rp.send(&tx, Msg::Progress { done: i + 1, total });
        }
        rp.send(&tx, Msg::TagsSaved(out));
    })
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

// ---------------------------------------------------------------- moving

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Structure {
    Flat,
    Artist,
    ArtistAlbum,
}

impl Structure {
    pub fn label(self) -> &'static str {
        match self {
            Structure::Flat => t("Direkt in den Zielordner", "Straight into the target folder"),
            Structure::Artist => t("Unterordner: Interpret", "Subfolder: artist"),
            Structure::ArtistAlbum => t("Unterordner: Interpret \\ Album", "Subfolders: artist \\ album"),
        }
    }
}

pub struct MoveItem {
    pub from: PathBuf,
    pub artist: String,
    pub album: String,
    pub kind: Kind,
}

fn free_target(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
    for n in 2.. {
        let cand = dir.join(format!("{stem} ({n}){ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    unreachable!()
}

fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    // another drive: copy, then remove the original
    std::fs::copy(from, to).map_err(|e| tf!("Kopieren fehlgeschlagen: {}", "Copying failed: {}", e))?;
    let a = std::fs::metadata(from).map(|m| m.len()).unwrap_or(0);
    let b = std::fs::metadata(to).map(|m| m.len()).unwrap_or(1);
    if a != b {
        let _ = std::fs::remove_file(to);
        return Err(t("Kopie unvollständig", "Copy incomplete").into());
    }
    std::fs::remove_file(from).map_err(|e| tf!("Original konnte nicht entfernt werden: {}", "Original could not be removed: {}", e))
}

pub fn move_files(ctx: &egui::Context, items: Vec<MoveItem>, dest: PathBuf, structure: Structure) -> Job {
    start(t("Dateien verschieben", "Moving files"), ctx, move |tx, cancel, rp| {
        let total = items.len();
        let mut out = Vec::new();
        for (i, it) in items.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            rp.send(&tx, Msg::Status(tf!("Verschiebe {}", "Moving {}", file_name(&it.from))));
            let mut dir = dest.clone();
            if it.kind == Kind::Audio || structure == Structure::Flat {
                match structure {
                    Structure::Flat => {}
                    Structure::Artist => dir.push(model::safe_name(&it.artist)),
                    Structure::ArtistAlbum => {
                        dir.push(model::safe_name(&it.artist));
                        dir.push(model::safe_name(&it.album));
                    }
                }
            } else {
                dir.push("Videos");
            }
            let r = (|| {
                std::fs::create_dir_all(&dir).map_err(|e| tf!("Ordner anlegen: {}", "Creating folder: {}", e))?;
                let name = file_name(&it.from);
                if it.from.parent() == Some(dir.as_path()) {
                    return Ok(it.from.clone());
                }
                let to = free_target(&dir, &name);
                move_file(&it.from, &to)?;
                Ok(to)
            })();
            out.push((it.from, r));
            rp.send(&tx, Msg::Progress { done: i + 1, total });
        }
        rp.send(&tx, Msg::Moved(out));
    })
}

pub fn trash_files(ctx: &egui::Context, paths: Vec<PathBuf>) -> Job {
    start(t("In den Papierkorb legen", "Moving to recycle bin"), ctx, move |tx, _cancel, rp| {
        let total = paths.len();
        let mut out = Vec::new();
        for (i, p) in paths.into_iter().enumerate() {
            rp.send(&tx, Msg::Status(tf!("Papierkorb: {}", "Recycle bin: {}", file_name(&p))));
            let r = trash::delete(&p).map_err(|e| e.to_string());
            out.push((p, r));
            rp.send(&tx, Msg::Progress { done: i + 1, total });
        }
        rp.send(&tx, Msg::Trashed(out, false));
    })
}

/// Delete for good, without the recycle bin (works on network drives and NAS shares).
pub fn delete_files(ctx: &egui::Context, paths: Vec<PathBuf>) -> Job {
    start(t("Endgültig löschen", "Deleting permanently"), ctx, move |tx, cancel, rp| {
        let total = paths.len();
        let mut out = Vec::new();
        for (i, p) in paths.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            rp.send(&tx, Msg::Status(tf!("Lösche {}", "Deleting {}", file_name(&p))));
            let mut r = std::fs::remove_file(&p);
            if r.is_err() {
                // a write-protected file: lift the protection and try once more
                if let Ok(meta) = std::fs::metadata(&p) {
                    let mut perm = meta.permissions();
                    if perm.readonly() {
                        #[allow(clippy::permissions_set_readonly_false)]
                        perm.set_readonly(false);
                        let _ = std::fs::set_permissions(&p, perm);
                        r = std::fs::remove_file(&p);
                    }
                }
            }
            out.push((p, r.map_err(|e| e.to_string())));
            rp.send(&tx, Msg::Progress { done: i + 1, total });
        }
        rp.send(&tx, Msg::Trashed(out, true));
    })
}

// ---------------------------------------------------------------- duplicates

pub struct DupInput {
    pub path: PathBuf,
    pub size: u64,
    pub key: String,
}

fn hash_part(p: &Path, size: u64) -> Option<[u8; 32]> {
    const PART: u64 = 64 * 1024;
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; PART as usize];
    let n = f.read(&mut buf).ok()?;
    h.update(&buf[..n]);
    if size > PART * 2 {
        f.seek(SeekFrom::Start(size - PART)).ok()?;
        let n = f.read(&mut buf).ok()?;
        h.update(&buf[..n]);
    }
    Some(*h.finalize().as_bytes())
}

fn hash_full(p: &Path, cancel: &AtomicBool) -> Option<[u8; 32]> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(*h.finalize().as_bytes())
}

pub fn find_dups(ctx: &egui::Context, files: Vec<DupInput>, mode: DupMode) -> Job {
    start(t("Duplikate suchen", "Finding duplicates"), ctx, move |tx, cancel, rp| {
        let mut groups: Vec<DupGroup> = Vec::new();
        match mode {
            DupMode::TitleArtist | DupMode::FileName => {
                let mut map: HashMap<String, Vec<&DupInput>> = HashMap::new();
                for f in &files {
                    if !f.key.is_empty() {
                        map.entry(f.key.clone()).or_default().push(f);
                    }
                }
                for (_, v) in map {
                    if v.len() > 1 {
                        groups.push(DupGroup {
                            size: v.iter().map(|f| f.size).max().unwrap_or(0),
                            paths: v.iter().map(|f| f.path.clone()).collect(),
                        });
                    }
                }
            }
            DupMode::Content => {
                // 1) same size  2) same start+end  3) same full content
                let mut by_size: HashMap<u64, Vec<&DupInput>> = HashMap::new();
                for f in &files {
                    if f.size > 0 {
                        by_size.entry(f.size).or_default().push(f);
                    }
                }
                let cands: Vec<Vec<&DupInput>> = by_size.into_values().filter(|v| v.len() > 1).collect();
                let total: usize = cands.iter().map(|v| v.len()).sum();
                rp.send(&tx, Msg::Status(tf!("Vergleiche {} Dateien mit gleicher Größe", "Comparing {} files of equal size", model::fmt_count(total))));
                rp.send(&tx, Msg::Progress { done: 0, total });
                let done = std::sync::atomic::AtomicUsize::new(0);
                let found: Vec<DupGroup> = cands
                    .par_iter()
                    .flat_map_iter(|v| {
                        let mut out = Vec::new();
                        if cancel.load(Ordering::Relaxed) {
                            return out.into_iter();
                        }
                        let size = v[0].size;
                        let mut by_part: HashMap<[u8; 32], Vec<&DupInput>> = HashMap::new();
                        for f in v {
                            if let Some(h) = hash_part(&f.path, size) {
                                by_part.entry(h).or_default().push(f);
                            }
                        }
                        for (_, w) in by_part {
                            if w.len() < 2 {
                                continue;
                            }
                            let mut by_full: HashMap<[u8; 32], Vec<PathBuf>> = HashMap::new();
                            if size <= 128 * 1024 {
                                // the part hash already covered the whole file
                                by_full.insert([0; 32], w.iter().map(|f| f.path.clone()).collect());
                            } else {
                                for f in &w {
                                    if let Some(h) = hash_full(&f.path, &cancel) {
                                        by_full.entry(h).or_default().push(f.path.clone());
                                    }
                                }
                            }
                            for (_, paths) in by_full {
                                if paths.len() > 1 {
                                    out.push(DupGroup { paths, size });
                                }
                            }
                        }
                        let d = done.fetch_add(v.len(), Ordering::Relaxed) + v.len();
                        rp.send(&tx, Msg::Progress { done: d, total });
                        rp.send(&tx, Msg::Status(tf!("Vergleiche Inhalte … {}", "Comparing contents … {}", file_name(&v[0].path))));
                        out.into_iter()
                    })
                    .collect();
                groups = found;
            }
        }
        groups.sort_by(|a, b| {
            (b.size * (b.paths.len() as u64 - 1)).cmp(&(a.size * (a.paths.len() as u64 - 1)))
        });
        for g in &mut groups {
            g.paths.sort();
        }
        rp.send(&tx, Msg::Dups { groups, cancelled: cancel.load(Ordering::Relaxed) });
    })
}

// ---------------------------------------------------------------- internet tags

pub fn lookup_tags(ctx: &egui::Context, items: Vec<LookupInput>) -> Job {
    start(t("Tags im Internet suchen", "Looking up tags online"), ctx, move |tx, cancel, rp| {
        let client = online::Client::new();
        let total = items.len();
        rp.send(&tx, Msg::Progress { done: 0, total });
        // several songs at once; the client keeps each service's speed limit
        let next = std::sync::atomic::AtomicUsize::new(0);
        let done = std::sync::atomic::AtomicUsize::new(0);
        let slots: Vec<std::sync::Mutex<Option<LookupResult>>> = (0..total).map(|_| std::sync::Mutex::new(None)).collect();
        std::thread::scope(|s| {
            for _ in 0..total.min(6) {
                let (client, tx, rp) = (client.clone(), tx.clone(), rp.clone());
                let (items, next, done, slots, cancel) = (&items, &next, &done, &slots, &cancel);
                s.spawn(move || loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(it) = items.get(i) else { break };
                    rp.send(&tx, Msg::Status(tf!("Suche {}", "Looking up {}", file_name(&it.path))));
                    let r = match client.find_song(&it.query) {
                        Ok(cands) => LookupResult { path: it.path.clone(), cands, error: None },
                        Err(e) => LookupResult { path: it.path.clone(), cands: Vec::new(), error: Some(e) },
                    };
                    *slots[i].lock().unwrap() = Some(r);
                    let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                    rp.send(&tx, Msg::Progress { done: d, total });
                });
            }
        });
        let out: Vec<LookupResult> = slots.into_iter().filter_map(|m| m.into_inner().unwrap()).collect();
        rp.send(&tx, Msg::Lookup { results: out, cancelled: cancel.load(Ordering::Relaxed) });
    })
}

// ---------------------------------------------------------------- audio CDs

/// Read the CD's table of contents and look it up on the internet.
pub fn read_cd(ctx: &egui::Context, drive: char, online_lookup: bool) -> Job {
    start(t("Audio-CD einlesen", "Reading audio CD"), ctx, move |tx, _cancel, rp| {
        rp.send(&tx, Msg::Status(tf!("Lese Inhaltsverzeichnis von {}:", "Reading table of contents of {}:", drive)));
        let toc = match cd::read_toc(drive) {
            Ok(t) => t,
            Err(e) => {
                rp.send(&tx, Msg::CdInfo(Err(e)));
                return;
            }
        };
        if toc.audio_tracks().is_empty() {
            rp.send(&tx, Msg::CdInfo(Err(t("Auf dieser CD sind keine Musiktitel (nur Daten).", "This CD has no music tracks (data only).").into())));
            return;
        }
        let (releases, lookup_error) = if online_lookup {
            rp.send(&tx, Msg::Status(t("Suche die CD bei MusicBrainz …", "Looking the CD up on MusicBrainz …").into()));
            match online::Client::new().find_cd(&toc) {
                Ok(r) => (r, None),
                Err(e) => (Vec::new(), Some(e)),
            }
        } else {
            (Vec::new(), None)
        };
        rp.send(&tx, Msg::CdInfo(Ok(CdDisc { drive, toc, releases, lookup_error })));
    })
}

/// A free file name: adds " (2)", " (3)" … when the name is taken.
fn free_path(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    for n in 2..1000 {
        let c = p.with_file_name(format!("{stem} ({n}).{ext}"));
        if !c.exists() {
            return c;
        }
    }
    p.to_path_buf()
}

/// Read tracks from the CD, save them in `format` with tags.
pub fn rip(ctx: &egui::Context, drive: char, tracks: Vec<RipTrack>, format: encode::Format) -> Job {
    start(t("CD rippen", "Ripping CD"), ctx, move |tx, cancel, rp| {
        let mut results = Vec::new();
        let mut warnings = Vec::new();
        let total_secs: usize = tracks.iter().map(|t| (t.sectors / cd::SECTORS_PER_SEC) as usize).sum::<usize>().max(1);
        let mut done_secs = 0usize;
        rp.send(&tx, Msg::Progress { done: 0, total: total_secs });
        let dev = match cd::Drive::open(drive) {
            Ok(d) => d,
            Err(e) => {
                rp.send(&tx, Msg::Ripped { results: vec![(PathBuf::new(), Err(e))], cancelled: false, warnings });
                return;
            }
        };
        let n_tracks = tracks.len();
        'tracks: for (k, tr) in tracks.into_iter().enumerate() {
            let mut raw = vec![0u8; tr.sectors as usize * cd::SECTOR_BYTES];
            let mut bad = 0u32;
            let chunk = 20u32;
            let mut s = 0u32;
            while s < tr.sectors {
                if cancel.load(Ordering::Relaxed) {
                    break 'tracks;
                }
                let n = chunk.min(tr.sectors - s);
                let off = s as usize * cd::SECTOR_BYTES;
                let buf = &mut raw[off..off + n as usize * cd::SECTOR_BYTES];
                if !(0..3).any(|_| dev.read_audio(tr.lba + s, n, buf).is_ok()) {
                    // go sector by sector; what stays unreadable becomes silence
                    for j in 0..n {
                        let o = j as usize * cd::SECTOR_BYTES;
                        let one = &mut buf[o..o + cd::SECTOR_BYTES];
                        if !(0..4).any(|_| dev.read_audio(tr.lba + s + j, 1, one).is_ok()) {
                            one.fill(0);
                            bad += 1;
                        }
                    }
                }
                s += n;
                if bad == s && s >= 150 {
                    // the first two seconds were all unreadable: the CD can't be read
                    results.push((
                        tr.path.clone(),
                        Err(t("Die CD lässt sich nicht lesen – ist sie eingelegt und sauber?", "The CD can't be read – is it inserted and clean?").into()),
                    ));
                    break 'tracks;
                }
                if s % (chunk * 15) < chunk || s >= tr.sectors {
                    let secs = done_secs + (s / cd::SECTORS_PER_SEC) as usize;
                    let pct = s as u64 * 100 / tr.sectors.max(1) as u64;
                    rp.send(&tx, Msg::Status(tf!("Titel {} von {} · lese CD {} %", "Track {} of {} · reading CD {} %", k + 1, n_tracks, pct)));
                    rp.send(&tx, Msg::Progress { done: secs.min(total_secs), total: total_secs });
                }
            }
            if bad > 0 {
                warnings.push(tf!(
                    "Titel {}: {} Sektoren nicht lesbar (Kratzer?) – dort ist Stille",
                    "Track {}: {} sectors unreadable (scratches?) – silence there",
                    tr.number,
                    bad
                ));
            }
            rp.send(&tx, Msg::Status(tf!("Titel {} von {} · speichere als {}", "Track {} of {} · saving as {}", k + 1, n_tracks, format.ext().to_uppercase())));
            let samples = encode::cd_bytes_to_samples(&raw);
            drop(raw);
            let path = free_path(&tr.path);
            let r = path
                .parent()
                .map(|d| std::fs::create_dir_all(d).map_err(|e| e.to_string()))
                .unwrap_or(Ok(()))
                .and_then(|_| encode::write(&path, &samples, format))
                .and_then(|_| model::write_tags(&path, &tr.tags))
                .and_then(|_| model::read_media(&path).ok_or_else(|| t("Datei nach dem Speichern nicht lesbar", "File not readable after saving").into()));
            if r.is_err() {
                let _ = std::fs::remove_file(&path);
            }
            results.push((path, r));
            done_secs += (tr.sectors / cd::SECTORS_PER_SEC) as usize;
            rp.send(&tx, Msg::Progress { done: done_secs.min(total_secs), total: total_secs });
        }
        rp.send(&tx, Msg::Ripped { results, cancelled: cancel.load(Ordering::Relaxed), warnings });
    })
}

// ---------------------------------------------------------------- drives

pub fn list_drives() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        for l in b'C'..=b'Z' {
            let p = PathBuf::from(format!("{}:\\", l as char));
            if std::fs::metadata(&p).is_ok() {
                out.push(p);
            }
        }
    }
    #[cfg(not(windows))]
    {
        out.push(PathBuf::from("/"));
        if let Some(home) = std::env::var_os("HOME") {
            out.push(PathBuf::from(home));
        }
        for base in ["/media", "/mnt", "/Volumes"] {
            if let Ok(rd) = std::fs::read_dir(base) {
                for e in rd.flatten() {
                    out.push(e.path());
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_and_dups() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("shots")
            .join(format!("jobtest-{stamp}"));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::create_dir_all(dir.join("ziel")).unwrap();
        let big: Vec<u8> = (0..400_000u32).map(|i| (i % 251) as u8).collect();
        let mut other = big.clone();
        other[200_000] ^= 1; // same size, same start and end, different middle
        std::fs::write(dir.join("a").join("x.mp3"), &big).unwrap();
        std::fs::write(dir.join("a").join("y.mp3"), &big).unwrap();
        std::fs::write(dir.join("a").join("z.mp3"), &other).unwrap();
        std::fs::write(dir.join("ziel").join("x.mp3"), b"schon da").unwrap();

        assert_eq!(free_target(&dir.join("ziel"), "x.mp3"), dir.join("ziel").join("x (2).mp3"));

        let ctx = egui::Context::default();
        let input: Vec<DupInput> = ["x.mp3", "y.mp3", "z.mp3"]
            .iter()
            .map(|n| DupInput { path: dir.join("a").join(n), size: big.len() as u64, key: String::new() })
            .collect();
        let job = find_dups(&ctx, input, DupMode::Content);
        let groups = loop {
            if let Msg::Dups { groups, .. } = job.rx.recv().unwrap() {
                break groups;
            }
        };
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].paths, vec![dir.join("a").join("x.mp3"), dir.join("a").join("y.mp3")]);

        let items = vec![MoveItem {
            from: dir.join("a").join("x.mp3"),
            artist: "AC/DC".into(),
            album: "Live".into(),
            kind: Kind::Audio,
        }];
        let job = move_files(&ctx, items, dir.join("ziel"), Structure::ArtistAlbum);
        let res = loop {
            if let Msg::Moved(r) = job.rx.recv().unwrap() {
                break r;
            }
        };
        let to = res[0].1.clone().unwrap();
        assert_eq!(to, dir.join("ziel").join("AC_DC").join("Live").join("x.mp3"));
        assert!(to.exists());
        assert!(!dir.join("a").join("x.mp3").exists());

        let job = delete_files(&ctx, vec![dir.join("a").join("y.mp3")]);
        let res = loop {
            if let Msg::Trashed(r, permanent) = job.rx.recv().unwrap() {
                assert!(permanent);
                break r;
            }
        };
        assert!(res[0].1.is_ok());
        assert!(!dir.join("a").join("y.mp3").exists());
    }
}
