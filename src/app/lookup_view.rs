//! Tags from the internet: pick files (one, many or a whole folder), look
//! them up, then review the suggestions before anything is saved.

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};

use super::{App, Level};
use crate::i18n::t;
use crate::jobs::{self, LookupInput, LookupResult};
use crate::model::{self, Kind, TagEdit, fmt_count};
use crate::online::{self, Candidate, Query};
use crate::theme::{self, Icon, BLUE_LIGHT, FAINT, GREEN, MUTED, RED, TEXT, YELLOW};
use crate::tf;

const F_TITLE: usize = 0;
const F_ARTIST: usize = 1;
const F_ALBUM: usize = 2;
const F_GENRE: usize = 3;
const F_YEAR: usize = 4;
const F_TRACK: usize = 5;

/// Scores from here on count as a safe match.
const SAFE: u32 = 80;

pub struct Row {
    path: PathBuf,
    name: String,
    /// Title, artist, album, genre as they are now.
    current: [String; 4],
    cands: Vec<Candidate>,
    pick: usize,
    on: bool,
    error: Option<String>,
}

impl Row {
    fn cand(&self) -> Option<&Candidate> {
        self.cands.get(self.pick)
    }
}

pub struct Review {
    rows: Vec<Row>,
    /// Which fields to take over: title, artist, album, genre, year, track no.
    fields: [bool; 6],
    only_empty: bool,
    cancelled: bool,
}

impl Review {
    fn new(rows: Vec<Row>, cancelled: bool) -> Self {
        Self { rows, fields: [true, true, true, true, true, false], only_empty: false, cancelled }
    }

    /// The tag change for one row, or None when nothing would change.
    fn edit_for(&self, r: &Row) -> Option<TagEdit> {
        let c = r.cand()?;
        let mut e = TagEdit::default();
        let pick = |on: bool, cur: &str, new: &str| -> Option<String> {
            if !on || new.trim().is_empty() || (self.only_empty && !cur.trim().is_empty()) || cur.trim() == new.trim() {
                None
            } else {
                Some(new.trim().to_string())
            }
        };
        e.title = pick(self.fields[F_TITLE], &r.current[0], &c.title);
        e.artist = pick(self.fields[F_ARTIST], &r.current[1], &c.artist);
        e.album = pick(self.fields[F_ALBUM], &r.current[2], &c.album);
        e.genre = pick(self.fields[F_GENRE], &r.current[3], &c.genre);
        if self.fields[F_YEAR] {
            e.year = c.year;
        }
        if self.fields[F_TRACK] {
            e.track = c.track;
            e.track_total = c.track_total;
        }
        (!e.is_empty()).then_some(e)
    }
}

/// Folder names above a file: (parent, grandparent).
fn folders(p: &Path) -> (String, String) {
    let name = |x: Option<&Path>| x.and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let parent = p.parent();
    (name(parent), name(parent.and_then(|d| d.parent())))
}

impl App {
    /// Look up tags for these files (music files whose tags can be written).
    pub(super) fn start_lookup(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        if self.busy() {
            return;
        }
        let mut items = Vec::new();
        for p in paths {
            let Some(&i) = self.index.get(&p) else { continue };
            let f = &self.files[i];
            if f.kind != Kind::Audio || !f.editable() {
                continue;
            }
            let (g_artist, g_title) = model::guess_from_name(&f.stem());
            let title = if f.title.trim().is_empty() { g_title.unwrap_or_default() } else { f.title.clone() };
            let artist = if f.artist.trim().is_empty() { g_artist.unwrap_or_default() } else { f.artist.clone() };
            items.push(LookupInput {
                path: p.clone(),
                query: Query { title, artist, album: f.album.clone(), folders: folders(&p), duration: f.duration },
            });
        }
        if items.is_empty() {
            self.log(Level::Warn, t("Keine Musikdateien zum Nachschlagen ausgewählt.", "No music files selected to look up.").into());
            return;
        }
        let mins = (items.len() as f32 * 0.25 / 60.0).ceil() as usize;
        let msg = if items.len() > 200 {
            tf!(
                "Suche Tags für {} Dateien im Internet – das dauert etwa {} Min. Abbrechen zeigt die bisherigen Treffer.",
                "Looking up tags for {} files online – takes about {} min. Cancel shows the matches so far.",
                fmt_count(items.len()),
                mins
            )
        } else {
            tf!("Suche Tags für {} Datei(en) im Internet …", "Looking up tags for {} file(s) online …", items.len())
        };
        self.log(Level::Info, msg);
        self.job = Some(jobs::lookup_tags(ctx, items));
    }

    /// Ask for a folder and look up all music in the library below it.
    pub(super) fn lookup_folder_dialog(&mut self, ctx: &egui::Context) {
        let Some(dir) = rfd::FileDialog::new().set_title(t("Ordner für die Tag-Suche wählen", "Choose a folder to look up")).pick_folder() else { return };
        self.lookup_folder(ctx, &dir);
    }

    pub(super) fn lookup_folder(&mut self, ctx: &egui::Context, dir: &Path) {
        let paths: Vec<PathBuf> = self.files.iter().filter(|f| f.kind == Kind::Audio && f.path.starts_with(dir)).map(|f| f.path.clone()).collect();
        if paths.is_empty() {
            self.log(
                Level::Warn,
                tf!(
                    "In {} ist noch keine Musik in der Bibliothek – Ordner links hinzufügen und suchen.",
                    "No music from {} in the library yet – add the folder on the left and search.",
                    dir.display()
                ),
            );
            return;
        }
        self.start_lookup(ctx, paths);
    }

    pub(super) fn open_review(&mut self, results: Vec<LookupResult>, cancelled: bool) {
        let rows: Vec<Row> = results
            .into_iter()
            .map(|r| {
                let f = self.index.get(&r.path).map(|&i| &self.files[i]);
                let current = f.map(|f| [f.title.clone(), f.artist.clone(), f.album.clone(), f.genre.clone()]).unwrap_or_default();
                let on = r.cands.first().is_some_and(|c| c.score >= SAFE);
                Row {
                    name: r.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    path: r.path,
                    current,
                    cands: r.cands,
                    pick: 0,
                    on,
                    error: r.error,
                }
            })
            .collect();
        let found = rows.iter().filter(|r| !r.cands.is_empty()).count();
        let safe = rows.iter().filter(|r| r.on).count();
        self.log(
            Level::Ok,
            tf!(
                "Tag-Suche fertig: {} von {} gefunden, {} sichere Treffer – bitte prüfen und speichern",
                "Tag lookup done: {} of {} found, {} safe matches – please review and save",
                found,
                rows.len(),
                safe
            ),
        );
        if let Some(e) = rows.iter().filter_map(|r| r.error.as_ref()).next() {
            if found == 0 {
                self.log(Level::Error, e.clone());
            }
        }
        self.lookup = Some(Review::new(rows, cancelled));
    }

    /// Sample suggestions for screenshots and checks.
    pub(super) fn demo_review(&mut self) {
        let mk = |title: &str, artist: &str, album: &str, genre: &str, year: u32, score: u32, src| Candidate {
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            genre: genre.into(),
            year: Some(year),
            track: Some(3),
            track_total: Some(12),
            length_s: Some(220),
            score,
            source: src,
            ..Default::default()
        };
        let rows = vec![
            Row {
                path: PathBuf::from("Z:\\Musik\\01 Morgenlicht.mp3"),
                name: "01 Morgenlicht.mp3".into(),
                current: ["01 Morgenlicht".into(), "01".into(), String::new(), "Blues".into()],
                cands: vec![
                    mk("Morgenlicht", "Die Leuchtfeuer", "Blaue Stunde", "Pop", 2019, 97, online::SRC_APPLE),
                    mk("Morgenlicht", "Die Leuchtfeuer", "Hafenlieder (Live)", "Pop", 2021, 81, online::SRC_MB),
                ],
                pick: 0,
                on: true,
                error: None,
            },
            Row {
                path: PathBuf::from("Z:\\Musik\\Konsole 7 - Gelbe Linie.mp3"),
                name: "Konsole 7 - Gelbe Linie.mp3".into(),
                current: ["Gelbe Linie".into(), "Konsole 7".into(), "Strom".into(), String::new()],
                cands: vec![mk("Gelbe Linie", "Konsole 7", "Strom", "Electronic", 2016, 94, online::SRC_APPLE)],
                pick: 0,
                on: true,
                error: None,
            },
            Row {
                path: PathBuf::from("Z:\\Musik\\track_0815.mp3"),
                name: "track_0815.mp3".into(),
                current: [String::new(), String::new(), String::new(), String::new()],
                cands: vec![mk("Track 0815", "Nummer Fünf", "Zahlenspiele", "Hip-Hop/Rap", 2008, 52, online::SRC_APPLE)],
                pick: 0,
                on: false,
                error: None,
            },
            Row {
                path: PathBuf::from("Z:\\Musik\\aufnahme_neu.mp3"),
                name: "aufnahme_neu.mp3".into(),
                current: Default::default(),
                cands: Vec::new(),
                pick: 0,
                on: false,
                error: Some("Kein Treffer".into()),
            },
        ];
        self.lookup = Some(Review::new(rows, false));
    }

    pub(super) fn review_window(&mut self, ctx: &egui::Context) {
        let Some(review) = self.lookup.as_mut() else { return };
        let mut open = true;
        let mut save = false;
        let mut close = false;
        let screen = ctx.content_rect();
        egui::Window::new(RichText::new(t("Tags aus dem Internet – Vorschläge prüfen", "Tags from the internet – review suggestions")).font(theme::bold_font(15.0)).color(TEXT))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .frame(super::dialog_frame())
            .default_size([(screen.width() - 120.0).min(1180.0), (screen.height() - 200.0).min(620.0)])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let total = review.rows.len();
                let found = review.rows.iter().filter(|r| !r.cands.is_empty()).count();
                let on = review.rows.iter().filter(|r| r.on).count();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SP4;
                    ui.label(RichText::new(tf!("{} Dateien geprüft", "{} files checked", fmt_count(total))).color(TEXT));
                    ui.label(RichText::new(tf!("· {} gefunden", "· {} found", fmt_count(found))).color(GREEN));
                    if found < total {
                        ui.label(RichText::new(tf!("· {} ohne Treffer", "· {} without match", fmt_count(total - found))).color(RED));
                    }
                    if review.cancelled {
                        ui.label(RichText::new(t("· Suche abgebrochen – Rest nicht geprüft", "· search cancelled – rest not checked")).color(MUTED));
                    }
                    ui.label(RichText::new(t("· Quellen: Apple Music, MusicBrainz", "· Sources: Apple Music, MusicBrainz")).color(FAINT).size(12.5));
                });
                ui.add_space(theme::SP4);
                theme::toolbar(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(t("Übernehmen:", "Take over:")).color(BLUE_LIGHT).strong());
                        let names = [t("Titel", "Title"), t("Interpret", "Artist"), "Album", "Genre", t("Jahr", "Year"), t("Track-Nr.", "Track no.")];
                        for (i, n) in names.iter().enumerate() {
                            ui.checkbox(&mut review.fields[i], *n);
                        }
                        ui.separator();
                        ui.checkbox(&mut review.only_empty, t("Nur leere Felder füllen", "Fill empty fields only"))
                            .on_hover_text(t("Vorhandene Titel/Interpret/Album/Genre bleiben unverändert", "Existing title/artist/album/genre stay as they are"));
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(theme::secondary_button(&tf!("Alle sicheren Treffer (≥ {} %)", "All safe matches (≥ {} %)", SAFE)).icon(Icon::Check)).clicked() {
                            for r in &mut review.rows {
                                r.on = r.cand().is_some_and(|c| c.score >= SAFE);
                            }
                        }
                        if ui.add(theme::secondary_button(t("Alle mit Treffer", "All with a match"))).clicked() {
                            for r in &mut review.rows {
                                r.on = r.cand().is_some();
                            }
                        }
                        if ui.add(theme::secondary_button(t("Keine", "None"))).clicked() {
                            for r in &mut review.rows {
                                r.on = false;
                            }
                        }
                        ui.label(RichText::new(t("Gelb = wird geändert · grau = bleibt", "Yellow = will change · grey = stays")).color(FAINT).size(12.5));
                    });
                });
                ui.add_space(theme::SP8);

                // footer first, so the table gets the rest of the height
                let changes = review.rows.iter().filter(|r| r.on && review.edit_for(r).is_some()).count();
                egui::Panel::bottom("review_footer").show_separator_line(false).frame(egui::Frame::new()).show(ui, |ui| {
                    ui.add_space(theme::SP12);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(tf!("{} markiert", "{} ticked", on)).color(MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label = tf!("{} Dateien speichern", "Save {} files", fmt_count(changes));
                            if ui.add_enabled(changes > 0, theme::primary_button(&label).icon(Icon::Save).min_width(200.0)).clicked() {
                                save = true;
                            }
                            if ui.add(theme::secondary_button(t("Schließen ohne Speichern", "Close without saving"))).clicked() {
                                close = true;
                            }
                        });
                    });
                });
                review_table(ui, review);
            });
        if save {
            self.apply_review(ctx);
        } else if close || !open {
            self.lookup = None;
        }
    }

    fn apply_review(&mut self, ctx: &egui::Context) {
        let Some(review) = self.lookup.take() else { return };
        let edits: Vec<(PathBuf, TagEdit)> = review.rows.iter().filter(|r| r.on).filter_map(|r| review.edit_for(r).map(|e| (r.path.clone(), e))).collect();
        if edits.is_empty() || self.busy() {
            return;
        }

        self.job = Some(jobs::save_tags(ctx, edits));
    }
}

fn review_table(ui: &mut egui::Ui, review: &mut Review) {
    let fields = review.fields;
    let only_empty = review.only_empty;
    TableBuilder::new(ui)
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(24.0))
        .column(Column::initial(190.0).at_least(100.0).clip(true))
        .column(Column::exact(64.0))
        .column(Column::initial(170.0).at_least(80.0).clip(true))
        .column(Column::initial(150.0).at_least(80.0).clip(true))
        .column(Column::initial(170.0).at_least(80.0).clip(true))
        .column(Column::initial(100.0).at_least(60.0).clip(true))
        .column(Column::exact(46.0))
        .column(Column::remainder().at_least(150.0))
        .auto_shrink([false, false])
        .header(32.0, |mut h| {
            for name in ["", t("Datei", "File"), t("Treffer", "Match"), t("Titel", "Title"), t("Interpret", "Artist"), "Album", "Genre", t("Jahr", "Year"), t("Vorschlag", "Suggestion")] {
                h.col(|ui| {
                    ui.label(RichText::new(name).font(theme::bold_font(13.5)).color(TEXT));
                });
            }
        })
        .body(|body| {
            body.rows(theme::ROW_H + 4.0, review.rows.len(), |mut row| {
                let r = &mut review.rows[row.index()];
                row.set_selected(r.on);
                let has = !r.cands.is_empty();
                row.col(|ui| {
                    ui.spacing_mut().interact_size.y = 18.0;
                    ui.add_enabled(has, egui::Checkbox::without_text(&mut r.on));
                });
                row.col(|ui| {
                    ui.add(egui::Label::new(RichText::new(&r.name).size(12.5).color(if r.on { TEXT } else { MUTED })).truncate()).on_hover_text(r.path.display().to_string());
                });
                let cand = r.cand().cloned();
                row.col(|ui| match &cand {
                    Some(c) => {
                        // green = safe match, red = doubtful
                        let col = if c.score >= SAFE { GREEN } else { RED };
                        ui.label(RichText::new(format!("{} %", c.score)).monospace().strong().color(col))
                            .on_hover_text(tf!("Quelle: {}", "Source: {}", c.source));
                    }
                    None => {
                        let l = ui.label(RichText::new(t("keiner", "none")).color(RED));
                        if let Some(e) = &r.error {
                            l.on_hover_text(e);
                        }
                    }
                });
                let Some(c) = cand else {
                    for _ in 0..6 {
                        row.col(|_| {});
                    }
                    return;
                };
                let cells = [(F_TITLE, &c.title), (F_ARTIST, &c.artist), (F_ALBUM, &c.album), (F_GENRE, &c.genre)];
                let stays = if r.on { MUTED } else { FAINT };
                for (fi, new) in cells {
                    let cur = r.current[fi].clone();
                    row.col(|ui| {
                        let changes = fields[fi] && !new.trim().is_empty() && cur.trim() != new.trim() && !(only_empty && !cur.trim().is_empty());
                        // yellow = unsaved change; paler while the row is not ticked
                        let (text, col) = if changes { (new.as_str(), if r.on { YELLOW } else { YELLOW.gamma_multiply(0.6) }) } else if cur.is_empty() { ("–", stays) } else { (cur.as_str(), stays) };
                        let l = ui.add(egui::Label::new(RichText::new(text).color(col)).truncate());
                        if changes {
                            l.on_hover_text(if cur.is_empty() { t("vorher: leer", "before: empty").to_string() } else { tf!("vorher: {}", "before: {}", cur) });
                        }
                    });
                }
                row.col(|ui| {
                    let y = c.year.map(|y| y.to_string()).unwrap_or_else(|| "–".into());
                    ui.label(RichText::new(y).monospace().color(if fields[F_YEAR] && c.year.is_some() { TEXT } else { FAINT }));
                });
                row.col(|ui| {
                    let label = |c: &Candidate| {
                        let y = c.year.map(|y| format!(" ({y})")).unwrap_or_default();
                        format!("{} %  {} – {}{y}", c.score, c.artist, c.album)
                    };
                    if r.cands.len() > 1 {
                        let mut pick = r.pick;
                        ui.spacing_mut().interact_size.y = 26.0;
                        egui::ComboBox::from_id_salt(("cand", row_id(&r.path)))
                            .width(ui.available_width() - 6.0)
                            .selected_text(RichText::new(label(&r.cands[r.pick])).size(12.5))
                            .show_ui(ui, |ui| {
                                for (i, c) in r.cands.iter().enumerate() {
                                    ui.selectable_value(&mut pick, i, format!("{}  [{}]", label(c), c.source));
                                }
                            });
                        if pick != r.pick {
                            r.pick = pick;
                            r.on = true;
                        }
                    } else {
                        ui.label(RichText::new(format!("{}  ·  {}", c.source, t("einziger Treffer", "only match"))).size(12.5).color(FAINT));
                    }
                });
            });
        });
}

fn row_id(p: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    h.finish()
}
