//! The "Audio-CD" area: read a CD, fill in album and titles (from the
//! internet or by hand), and save the tracks as MP3, FLAC or WAV.

use std::path::PathBuf;

use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};

use super::{App, Level};
use crate::encode::Format;
use crate::i18n::t;
use crate::jobs::{self, CdDisc, RipTrack};
use crate::model::{self, TagEdit, fmt_count, fmt_size};
use crate::online::{self, CdRelease};
use crate::theme::{self, Icon, BLUE_LIGHT, FAINT, GREEN, MAGENTA, MUTED, RED, TEXT};
use crate::{cd, tf};

#[derive(Default)]
pub struct TrackRow {
    pub on: bool,
    pub title: String,
    pub artist: String,
}

#[derive(Default)]
pub struct CdState {
    pub drives: Vec<char>,
    pub drive: Option<char>,
    pub disc: Option<CdDisc>,
    pub release: usize,
    pub artist: String,
    pub album: String,
    pub year: String,
    pub genre: String,
    pub various: bool,
    pub tracks: Vec<TrackRow>,
    pub error: Option<String>,
    pub drives_checked: bool,
}

impl CdState {
    pub fn refresh_drives(&mut self) {
        self.drives = cd::drives();
        if self.drive.is_none_or(|d| !self.drives.contains(&d)) {
            self.drive = self.drives.first().copied();
        }
        self.drives_checked = true;
    }

    /// Take over album, artist and titles from a found release.
    pub fn apply_release(&mut self, i: usize) {
        let Some(disc) = &self.disc else { return };
        let Some(r) = disc.releases.get(i) else { return };
        let r: CdRelease = r.clone();
        self.release = i;
        self.artist = r.artist.clone();
        self.album = r.title.clone();
        self.year = r.year.map(|y| y.to_string()).unwrap_or_default();
        if !r.genre.is_empty() {
            self.genre = r.genre.clone();
        }
        self.various = r.tracks.iter().any(|t| !t.artist.is_empty() && online::norm(&t.artist) != online::norm(&r.artist));
        for (k, row) in self.tracks.iter_mut().enumerate() {
            if let Some(info) = r.tracks.get(k) {
                row.title = info.title.clone();
                row.artist = info.artist.clone();
            }
        }
    }

    pub fn set_disc(&mut self, disc: CdDisc) {
        let n = disc.toc.audio_tracks().len();
        self.tracks = (0..n).map(|_| TrackRow { on: true, ..Default::default() }).collect();
        self.artist.clear();
        self.album.clear();
        self.year.clear();
        self.genre.clear();
        self.various = false;
        self.release = 0;
        self.error = None;
        self.disc = Some(disc);
        self.apply_release(0);
    }

    /// A made-up disc for screenshots and checks.
    pub fn demo(&mut self) {
        let lens = [212u32, 245, 198, 274, 231, 189, 305, 226, 251, 199, 263];
        let mut lba = 0u32;
        let mut tracks = Vec::new();
        for (i, l) in lens.iter().enumerate() {
            tracks.push(cd::TocTrack { number: i as u8 + 1, lba, audio: true });
            lba += l * 75;
        }
        let names = [
            "Morgenlicht", "Neonregen", "Hafenwind", "Gelbe Linie", "Stromlinie", "Kaffee um Vier", "Sturmwarnung",
            "Blaue Stunde", "Fernlicht", "Nachtzug", "Heimweg",
        ];
        let release = CdRelease {
            title: "Blaue Stunde".into(),
            artist: "Die Leuchtfeuer".into(),
            year: Some(2019),
            genre: "Pop".into(),
            country: "DE".into(),
            tracks: names.iter().map(|n| online::CdTrackInfo { title: n.to_string(), artist: "Die Leuchtfeuer".into() }).collect(),
            source: online::SRC_MB,
        };
        let disc = CdDisc {
            drive: 'F',
            toc: cd::Toc { first: 1, last: lens.len() as u8, tracks, leadout: lba },
            releases: vec![release],
            lookup_error: None,
        };
        self.drives = vec!['F'];
        self.drive = Some('F');
        self.drives_checked = true;
        self.set_disc(disc);
    }
}

fn fmt_secs(s: u32) -> String {
    format!("{}:{:02}", s / 60, s % 60)
}

fn default_music_dir() -> String {
    std::env::var_os("USERPROFILE")
        .map(|h| PathBuf::from(h).join("Music").display().to_string())
        .unwrap_or_default()
}

impl App {
    pub(super) fn cd_view(&mut self, ui: &mut egui::Ui) {
        if !self.cd.drives_checked {
            self.cd.refresh_drives();
        }
        if self.settings.rip_dest.trim().is_empty() {
            self.settings.rip_dest = default_music_dir();
        }
        let busy = self.busy();
        let ctx = ui.ctx().clone();

        // ----- tool bar
        theme::toolbar(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                theme::icon(ui, Icon::Cd, MUTED);
                ui.label(RichText::new(t("Laufwerk:", "Drive:")).color(MUTED));
                if self.cd.drives.is_empty() {
                    ui.label(RichText::new(t("keins gefunden", "none found")).color(RED));
                } else {
                    let sel = self.cd.drive.map(|d| format!("{d}:")).unwrap_or_default();
                    egui::ComboBox::from_id_salt("cd_drive").width(70.0).selected_text(RichText::new(sel).monospace()).show_ui(ui, |ui| {
                        for d in self.cd.drives.clone() {
                            ui.selectable_value(&mut self.cd.drive, Some(d), format!("{d}:"));
                        }
                    });
                }
                if ui
                    .add(theme::icon_button(Icon::Refresh))
                    .on_hover_text(t("Laufwerke neu suchen (z. B. USB-Laufwerk angesteckt)", "Look for drives again (e.g. USB drive plugged in)"))
                    .clicked()
                {
                    self.cd.refresh_drives();
                }
                ui.separator();
                let can = !busy && self.cd.drive.is_some();
                if ui.add_enabled(can, theme::primary_button(t("CD einlesen", "Read CD")).icon(Icon::Cd)).clicked() {
                    if let Some(d) = self.cd.drive {
                        self.job = Some(jobs::read_cd(&ctx, d, self.settings.rip_online));
                    }
                }
                if ui.add_enabled(can, theme::secondary_button(t("Auswerfen", "Eject")).icon(Icon::Eject)).clicked() {
                    if let Some(d) = self.cd.drive {
                        if let Err(e) = cd::eject(d) {
                            self.log(Level::Warn, tf!("Auswerfen ging nicht: {}", "Eject failed: {}", e));
                        }
                    }
                }
                ui.checkbox(&mut self.settings.rip_online, t("Album-Infos aus dem Internet holen", "Get album info from the internet"))
                    .on_hover_text(t("Erkennt die CD über MusicBrainz (kostenlose Musik-Datenbank) und holt Interpret, Album, Jahr und Titel; das Genre kommt von Apple Music.", "Recognises the CD via MusicBrainz (free music database) and fetches artist, album, year and titles; the genre comes from Apple Music."));
            });
        });
        ui.add_space(theme::SP12);

        if let Some(e) = self.cd.error.clone() {
            theme::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    theme::icon(ui, Icon::Error, RED);
                    ui.label(RichText::new(e).color(RED));
                });
            });
            ui.add_space(theme::SP12);
        }

        if self.cd.drives.is_empty() {
            self.cd_hint(
                ui,
                t("Kein CD-/DVD-Laufwerk gefunden", "No CD/DVD drive found"),
                t(
                    "Schließe ein (USB-)Laufwerk an und klicke auf ↻. Danach CD einlegen und „CD einlesen“ drücken.",
                    "Connect a (USB) drive and click ↻. Then insert a CD and press “Read CD”.",
                ),
            );
            return;
        }
        if self.cd.disc.is_none() {
            self.cd_hint(
                ui,
                t("Audio-CD einlegen und „CD einlesen“ drücken", "Insert an audio CD and press “Read CD”"),
                t(
                    "Die Titel werden aufgelistet und – wenn gewünscht – im Internet erkannt. Dann wählst du Format und Zielordner und speicherst alles mit einem Klick.",
                    "The tracks are listed and – if you like – recognised online. Then pick format and folder and save everything with one click.",
                ),
            );
            return;
        }

        // ----- disc: info + tracks on the left, saving on the right
        // the whole area scrolls, so nothing is cut off in small windows
        let right_w = 300.0;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let avail = ui.available_size();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(egui::vec2((avail.x - right_w - theme::SP16 - theme::SP8).max(420.0), 0.0), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(theme::SP8, theme::SP8);
                    self.cd_album_card(ui, busy);
                    ui.add_space(theme::SP4);
                    self.cd_tracks(ui);
                });
                ui.add_space(theme::SP16);
                ui.allocate_ui_with_layout(egui::vec2(right_w, 0.0), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(theme::SP8, theme::SP8);
                    self.cd_save_card(ui, busy);
                });
            });
        });
    }

    fn cd_hint(&self, ui: &mut egui::Ui, title: &str, text: &str) {
        ui.add_space(theme::SP16 * 2.0);
        ui.vertical_centered(|ui| {
            ui.set_max_width(520.0);
            theme::card(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(theme::SP8);
                    if let Some(logo) = &self.logo {
                        ui.add(egui::Image::new(&logo.head).fit_to_exact_size(egui::vec2(110.0, 110.0)).corner_radius(8));
                        ui.add_space(theme::SP8);
                    }
                    ui.label(RichText::new(title).font(theme::bold_font(18.0)).color(TEXT));
                    ui.add_space(theme::SP4);
                    ui.label(RichText::new(text).color(MUTED));
                    ui.add_space(theme::SP8);
                    ui.label(RichText::new(t("Gespeichert wird als MP3, FLAC oder WAV – mit Tags.", "Saved as MP3, FLAC or WAV – with tags.")).color(FAINT).size(12.5));
                    ui.add_space(theme::SP4);
                });
            });
        });
    }

    fn cd_album_card(&mut self, ui: &mut egui::Ui, busy: bool) {
        let ctx = ui.ctx().clone();
        let disc = self.cd.disc.clone().expect("disc");
        let n = disc.toc.audio_tracks().len();
        let total: u32 = (0..disc.toc.tracks.len()).filter(|&i| disc.toc.tracks[i].audio).map(|i| disc.toc.track_sectors(i) / 75).sum();
        let title = tf!("Audio-CD in {}:", "Audio CD in {}:", disc.drive);
        theme::section_card(ui, &title, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tf!("{} Titel · {}", "{} tracks · {}", n, fmt_secs(total))).color(MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("Disc-ID {}", disc.toc.disc_id())).monospace().size(11.0).color(FAINT));
                });
            });
            // where the info came from
            ui.horizontal_wrapped(|ui| {
                if !disc.releases.is_empty() {
                    theme::icon(ui, Icon::Check, GREEN);
                    ui.label(RichText::new(tf!("Erkannt bei {}", "Recognised on {}", disc.releases[0].source)).color(GREEN));
                    if disc.releases.len() > 1 {
                        ui.label(RichText::new(t("· Ausgabe:", "· Edition:")).color(MUTED));
                        let cur = disc.releases.get(self.cd.release).map(|r| r.label()).unwrap_or_default();
                        let mut pick = None;
                        egui::ComboBox::from_id_salt("cd_release").width(320.0).selected_text(cur).show_ui(ui, |ui| {
                            for (i, r) in disc.releases.iter().enumerate() {
                                if ui.selectable_label(self.cd.release == i, r.label()).clicked() {
                                    pick = Some(i);
                                }
                            }
                        });
                        if let Some(i) = pick {
                            self.cd.apply_release(i);
                        }
                    }
                } else if let Some(e) = &disc.lookup_error {
                    theme::icon(ui, Icon::Warn, RED);
                    ui.label(RichText::new(tf!("Internet-Suche ging nicht: {}", "Online lookup failed: {}", e)).color(RED));
                } else if self.settings.rip_online {
                    theme::icon(ui, Icon::Info, BLUE_LIGHT);
                    ui.label(RichText::new(t("Diese CD kennt MusicBrainz noch nicht – bitte Infos selbst eintragen.", "MusicBrainz doesn't know this CD yet – please fill in the info yourself.")).color(TEXT));
                } else {
                    ui.label(RichText::new(t("Internet-Suche ist aus – Infos selbst eintragen.", "Online lookup is off – fill in the info yourself.")).color(MUTED));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(!busy, theme::secondary_button(t("Im Internet suchen", "Look up online")).icon(Icon::Globe)).clicked() {
                        self.settings.rip_online = true;
                        self.job = Some(jobs::read_cd(&ctx, disc.drive, true));
                    }
                });
            });
            let w = ((ui.available_width() - 2.0 * 80.0 - 3.0 * theme::SP12) / 2.0).clamp(150.0, 420.0);
            egui::Grid::new("cd_album").num_columns(4).spacing([theme::SP12, theme::SP8]).show(ui, |ui| {
                ui.label(RichText::new(t("Interpret", "Artist")).color(MUTED));
                ui.add_sized([w, theme::CONTROL_H], egui::TextEdit::singleline(&mut self.cd.artist).hint_text(t("z. B. Die Band", "e.g. The Band")));
                ui.label(RichText::new("Album").color(MUTED));
                ui.add_sized([w, theme::CONTROL_H], egui::TextEdit::singleline(&mut self.cd.album).hint_text(t("Albumname", "Album name")));
                ui.end_row();
                ui.label(RichText::new(t("Jahr", "Year")).color(MUTED));
                ui.add_sized([70.0, theme::CONTROL_H], egui::TextEdit::singleline(&mut self.cd.year).hint_text("2024"));
                ui.label(RichText::new("Genre").color(MUTED));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SP4;
                    ui.add_sized([w - theme::CONTROL_H - theme::SP4, theme::CONTROL_H], egui::TextEdit::singleline(&mut self.cd.genre).hint_text("Rock, Pop …"));
                    ui.menu_button("▾", |ui| {
                        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                            for g in model::common_genres() {
                                if ui.add(theme::menu_item(None, g)).clicked() {
                                    self.cd.genre = g.to_string();
                                    ui.close();
                                }
                            }
                        });
                    });
                });
                ui.end_row();
            });
            ui.checkbox(&mut self.cd.various, t("Verschiedene Interpreten (Sampler) – Interpret pro Titel", "Various artists (compilation) – artist per track"));
        });
    }

    fn cd_tracks(&mut self, ui: &mut egui::Ui) {
        let Some(disc) = self.cd.disc.clone() else { return };
        let audio: Vec<usize> = (0..disc.toc.tracks.len()).filter(|&i| disc.toc.tracks[i].audio).collect();
        theme::toolbar(ui, |ui| {
            ui.horizontal(|ui| {
                let bar = egui::Rect::from_min_size(ui.cursor().min + egui::vec2(0.0, 8.0), egui::vec2(3.0, 16.0));
                ui.painter().rect_filled(bar, 1.5, theme::BLUE);
                ui.add_space(3.0 + theme::SP4);
                ui.label(RichText::new(t("Titel", "Tracks")).font(theme::bold_font(15.0)).color(BLUE_LIGHT));
                let on = self.cd.tracks.iter().filter(|r| r.on).count();
                ui.label(RichText::new(tf!("{} von {} ausgewählt", "{} of {} selected", on, self.cd.tracks.len())).color(MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(theme::secondary_button(t("Keine", "None"))).clicked() {
                        self.cd.tracks.iter_mut().for_each(|r| r.on = false);
                    }
                    if ui.add(theme::secondary_button(t("Alle", "All")).icon(Icon::Check)).clicked() {
                        self.cd.tracks.iter_mut().for_each(|r| r.on = true);
                    }
                });
            });
        });
        let various = self.cd.various;
        // fields in the rows are a bit lower than elsewhere so the rows stay compact
        ui.spacing_mut().interact_size.y = 26.0;
        // at most 99 tracks: the table grows with them and the area around it scrolls
        let mut table = TableBuilder::new(ui)
            .vscroll(false)
            .striped(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(26.0))
            .column(Column::exact(34.0));
        table = if various { table.column(Column::remainder().at_least(160.0)).column(Column::initial(200.0).at_least(120.0)) } else { table.column(Column::remainder().at_least(200.0)) };
        let right = egui::Layout::right_to_left(egui::Align::Center);
        let head = |ui: &mut egui::Ui, s: &str| {
            ui.label(RichText::new(s).font(theme::bold_font(13.5)).color(TEXT));
        };
        table
            .column(Column::exact(60.0))
            .min_scrolled_height(0.0)
            .header(32.0, |mut h| {
                h.col(|_| {});
                h.col(|ui| head(ui, t("Nr.", "No.")));
                h.col(|ui| head(ui, t("Titel", "Title")));
                if various {
                    h.col(|ui| head(ui, t("Interpret", "Artist")));
                }
                h.col(|ui| {
                    ui.with_layout(right, |ui| head(ui, t("Länge", "Length")));
                });
            })
            .body(|body| {
                body.rows(32.0, self.cd.tracks.len(), |mut row| {
                    let k = row.index();
                    let ti = audio[k];
                    let number = disc.toc.tracks[ti].number;
                    let secs = disc.toc.track_sectors(ti) / 75;
                    let r = &mut self.cd.tracks[k];
                    row.col(|ui| {
                        ui.spacing_mut().interact_size.y = 18.0;
                        ui.add(egui::Checkbox::without_text(&mut r.on));
                    });
                    row.col(|ui| {
                        ui.label(RichText::new(format!("{number:02}")).monospace().color(if r.on { TEXT } else { FAINT }));
                    });
                    row.col(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut r.title)
                                .desired_width(ui.available_width())
                                .hint_text(tf!("Titel {:02}", "Track {:02}", number)),
                        );
                    });
                    if various {
                        row.col(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut r.artist).desired_width(ui.available_width()).hint_text(t("Interpret", "Artist")));
                        });
                    }
                    row.col(|ui| {
                        ui.with_layout(right, |ui| {
                            ui.label(RichText::new(fmt_secs(secs)).monospace().color(MUTED));
                        });
                    });
                });
            });
    }

    fn cd_save_card(&mut self, ui: &mut egui::Ui, busy: bool) {
        let ctx = ui.ctx().clone();
        theme::section_card(ui, t("Speichern", "Save"), |ui| {
            theme::field_label(ui, "Format");
            egui::ComboBox::from_id_salt("rip_format")
                .width(ui.available_width())
                .selected_text(self.settings.rip_format.label())
                .show_ui(ui, |ui| {
                    for f in Format::ALL {
                        ui.selectable_value(&mut self.settings.rip_format, f, f.label());
                    }
                });
            theme::field_label(ui, t("Zielordner", "Target folder"));
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(theme::secondary_button(t("Wählen …", "Choose …"))).clicked() {
                        if let Some(d) = rfd::FileDialog::new().set_title(t("Zielordner für die CD", "Target folder for the CD")).pick_folder() {
                            self.settings.rip_dest = d.display().to_string();
                        }
                    }
                    ui.add(egui::TextEdit::singleline(&mut self.settings.rip_dest).font(egui::TextStyle::Monospace).desired_width(ui.available_width()));
                });
            });
            // example of where the first file goes
            let tracks = self.rip_plan();
            if let Some(first) = tracks.first() {
                let shown = first.path.strip_prefix(self.settings.rip_dest.trim()).map(|p| p.display().to_string()).unwrap_or_else(|_| first.path.display().to_string());
                theme::field_label(ui, t("So heißen die Dateien:", "Files are named like:"));
                ui.add_space(-theme::SP4);
                ui.add(egui::Label::new(RichText::new(shown).monospace().size(11.5).color(TEXT)).wrap());
            }
            let secs: u64 = tracks.iter().map(|t| (t.sectors / 75) as u64).sum();
            ui.label(
                RichText::new(tf!(
                    "≈ {} für {} Titel",
                    "≈ {} for {} tracks",
                    fmt_size(self.settings.rip_format.bytes_per_minute() * secs / 60),
                    fmt_count(tracks.len())
                ))
                .color(MUTED)
                .size(12.5),
            );
            ui.checkbox(&mut self.settings.rip_eject, t("CD danach auswerfen", "Eject the CD afterwards"));
            let label = tf!("{} Titel rippen & speichern", "Rip & save {} tracks", tracks.len());
            let ok = !busy && !tracks.is_empty() && !self.settings.rip_dest.trim().is_empty();
            if ui.add_enabled(ok, theme::primary_button(&label).icon(Icon::Record).full()).clicked() {
                self.start_rip(&ctx);
            }
            if self.cd.artist.trim().is_empty() || self.cd.album.trim().is_empty() {
                ui.label(RichText::new(t("Tipp: Interpret und Album ausfüllen – daraus werden Ordner und Tags.", "Tip: fill in artist and album – they become folders and tags.")).color(MAGENTA).size(12.5));
            }
            theme::hint(
                ui,
                t(
                    "Die fertigen Dateien landen sofort in der Bibliothek und lassen sich im Player abspielen.",
                    "The finished files appear in the library right away and can be played in the player.",
                ),
            );
        });
    }

    /// The tracks to rip with their file names and tags.
    fn rip_plan(&self) -> Vec<RipTrack> {
        let Some(disc) = &self.cd.disc else { return Vec::new() };
        let audio: Vec<usize> = (0..disc.toc.tracks.len()).filter(|&i| disc.toc.tracks[i].audio).collect();
        let n = audio.len() as u32;
        let various = self.cd.various;
        let album_artist = if self.cd.artist.trim().is_empty() {
            if various { t("Verschiedene Interpreten", "Various Artists") } else { t("Unbekannter Interpret", "Unknown Artist") }.to_string()
        } else {
            self.cd.artist.trim().to_string()
        };
        let album = if self.cd.album.trim().is_empty() { t("Unbekanntes Album", "Unknown Album").to_string() } else { self.cd.album.trim().to_string() };
        let dir = PathBuf::from(self.settings.rip_dest.trim()).join(model::safe_name(&album_artist)).join(model::safe_name(&album));
        let ext = self.settings.rip_format.ext();
        let year = self.cd.year.trim().parse::<u32>().ok().filter(|y| (1900..=2100).contains(y));
        self.cd
            .tracks
            .iter()
            .zip(audio)
            .filter(|(r, _)| r.on)
            .map(|(r, ti)| {
                let tr = &disc.toc.tracks[ti];
                let title = if r.title.trim().is_empty() { tf!("Titel {:02}", "Track {:02}", tr.number) } else { r.title.trim().to_string() };
                let artist = if various && !r.artist.trim().is_empty() { r.artist.trim().to_string() } else { album_artist.clone() };
                let file = if various {
                    format!("{:02} - {} - {}.{ext}", tr.number, model::safe_name(&artist), model::safe_name(&title))
                } else {
                    format!("{:02} - {}.{ext}", tr.number, model::safe_name(&title))
                };
                RipTrack {
                    number: tr.number,
                    lba: tr.lba,
                    sectors: disc.toc.track_sectors(ti),
                    path: dir.join(file),
                    tags: TagEdit {
                        title: Some(title),
                        artist: Some(artist),
                        album: Some(album.clone()),
                        genre: Some(self.cd.genre.trim().to_string()).filter(|g| !g.is_empty()),
                        year,
                        track: Some(tr.number as u32),
                        track_total: Some(n),
                    },
                }
            })
            .collect()
    }

    fn start_rip(&mut self, ctx: &egui::Context) {
        let Some(disc) = &self.cd.disc else { return };
        let drive = disc.drive;
        let plan = self.rip_plan();
        if plan.is_empty() {
            return;
        }
        let format = self.settings.rip_format;
        self.log(
            Level::Info,
            tf!("Rippe {} Titel als {} nach {}", "Ripping {} tracks as {} to {}", plan.len(), format.ext().to_uppercase(), self.settings.rip_dest.trim()),
        );
        self.job = Some(jobs::rip(ctx, drive, plan, format));
    }
}
