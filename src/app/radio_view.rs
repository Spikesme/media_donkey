//! The "Web radio" area: find stations in the radio-browser.info directory,
//! filter them by genre, country and format, keep favourites and play them
//! in the built-in player.

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, RichText, Sense};
use egui_extras::{Column, TableBuilder};

use super::{App, Level, Tab};
use crate::i18n::t;
use crate::model::fmt_count;
use crate::player;
use crate::radio::{self, Connected, Country, Genre, Order, Station};
use crate::theme::{self, Icon, BLUE_LIGHT, FAINT, GREEN, MUTED, RED, TEXT, YELLOW};
use crate::tf;

type Lists = (Result<Vec<Genre>, String>, Result<Vec<Country>, String>);

#[derive(Default)]
pub struct RadioState {
    /// Used by the background threads to wake the window.
    ctx: egui::Context,
    query: String,
    results: Vec<Station>,
    show_favs: bool,
    genres: Vec<Genre>,
    countries: Vec<Country>,
    /// The tab was opened and the first lists are loading or loaded.
    started: bool,
    /// Filters changed while the favourites were shown: search again on return.
    stale: bool,
    searched: bool,
    searching: Option<Receiver<Result<Vec<Station>, String>>>,
    lists: Option<Receiver<Lists>>,
    connecting: Option<(Station, Receiver<Result<Connected, String>>)>,
    error: Option<String>,
    /// Key of the selected row.
    selected: Option<String>,
    scroll_to: Option<usize>,
    genre_find: String,
    country_find: String,
}

impl RadioState {
    pub fn new(ctx: &egui::Context) -> Self {
        Self { ctx: ctx.clone(), ..Default::default() }
    }
}

/// Favourites are matched by the directory's id, or by address for old entries.
fn key(s: &Station) -> &str {
    if s.id.is_empty() { &s.url } else { &s.id }
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Start a new row of the tool bar when the next group needs more room than is left.
fn wrap(ui: &mut egui::Ui, need: f32) {
    if ui.available_size_before_wrap().x < need {
        ui.end_row();
    }
}

enum RadioAction {
    Select(String),
    Play(Station),
    Fav(Station),
    Homepage(String),
}

const CODECS: [&str; 5] = ["", "MP3", "AAC", "AAC+", "OGG"];

impl App {
    // ------------------------------------------------------------ background work

    fn radio_query(&self) -> radio::Query {
        let s = &self.settings.radio;
        radio::Query { name: self.radio.query.clone(), genre: s.genre.clone(), country: s.country.clone(), codec: s.codec.clone(), order: s.order }
    }

    pub(super) fn radio_search(&mut self) {
        if self.radio.show_favs {
            // favourites are filtered here; the directory is asked when the list is shown again
            self.radio.stale = true;
            return;
        }
        let q = self.radio_query();
        let (tx, rx) = mpsc::channel();
        let ctx = self.radio.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(radio::search(&q));
            ctx.request_repaint();
        });
        // an older search still running is simply forgotten
        self.radio.searching = Some(rx);
        self.radio.stale = false;
        self.radio.error = None;
    }

    fn radio_start(&mut self) {
        self.radio.started = true;
        let (tx, rx) = mpsc::channel();
        let ctx = self.radio.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send((radio::genres(), radio::countries()));
            ctx.request_repaint();
        });
        self.radio.lists = Some(rx);
        self.radio_search();
    }

    pub(super) fn radio_play(&mut self, station: Station) {
        if self.radio.connecting.as_ref().is_some_and(|(s, _)| key(s) == key(&station)) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = self.radio.ctx.clone();
        let st = station.clone();
        std::thread::spawn(move || {
            let r = radio::connect(&st.url, &st.codec);
            let _ = tx.send(r);
            ctx.request_repaint();
            // the directory counts plays for its popularity list
            radio::count_click(&st.id);
        });
        // stop what plays now, so the new station is heard right away
        self.player.stop();
        self.player.error = None;
        self.player.connecting = Some(station.name.clone());
        self.radio.selected = Some(key(&station).to_string());
        self.radio.connecting = Some((station, rx));
    }

    /// Something is still loading or connecting (the picture mode waits for it).
    pub(super) fn radio_busy(&self) -> bool {
        self.radio.searching.is_some() || self.radio.lists.is_some() || self.radio.connecting.is_some()
    }

    /// A library track starts: a station still connecting must not take over.
    pub(super) fn radio_cancel(&mut self) {
        self.radio.connecting = None;
        self.player.connecting = None;
    }

    /// Check on searches and connections. Runs every frame, on every tab.
    pub(super) fn radio_poll(&mut self) {
        if let Some(rx) = &self.radio.searching {
            if let Ok(r) = rx.try_recv() {
                self.radio.searching = None;
                self.radio.searched = true;
                match r {
                    Ok(list) => {
                        self.radio.results = list;
                        self.radio.scroll_to = Some(0);
                    }
                    Err(e) => {
                        self.log(Level::Error, tf!("Webradio: {}", "Web radio: {}", e));
                        self.radio.error = Some(e);
                    }
                }
            }
        }
        if let Some(rx) = &self.radio.lists {
            if let Ok((g, c)) = rx.try_recv() {
                self.radio.lists = None;
                if let Ok(g) = g {
                    self.radio.genres = g;
                }
                if let Ok(c) = c {
                    self.radio.countries = c;
                }
            }
        }
        if self.player.connecting.is_none() {
            // stop was pressed while connecting: forget it; the stream closes when it arrives
            self.radio.connecting = None;
        }
        let done = self.radio.connecting.as_ref().and_then(|(_, rx)| rx.try_recv().ok());
        if let Some(r) = done {
            let (mut station, _) = self.radio.connecting.take().expect("checked above");
            self.player.connecting = None;
            if let Ok(conn) = &r {
                if station.name == station.url && !conn.server_name.is_empty() {
                    // started from an address: use the name the station sends
                    station.name = conn.server_name.clone();
                }
            }
            match r.and_then(|conn| self.player.load_live(conn, station.clone())) {
                Ok(()) => self.log(Level::Info, tf!("Webradio: {}", "Web radio: {}", station.name)),
                Err(e) => {
                    self.log(Level::Error, tf!("Webradio – {}: {}", "Web radio – {}: {}", station.name, e));
                    self.player.error = Some(e);
                }
            }
        }
    }

    /// The stations the list shows now: positions in the favourites or in the results.
    fn radio_rows(&self) -> Vec<usize> {
        if !self.radio.show_favs {
            return (0..self.radio.results.len()).collect();
        }
        let s = &self.settings.radio;
        let q = self.radio.query.trim().to_lowercase();
        s.favs
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                (q.is_empty() || f.name.to_lowercase().contains(&q) || f.tags.to_lowercase().contains(&q))
                    && (s.genre.is_empty() || f.tags.to_lowercase().split(',').any(|g| g.trim() == s.genre))
                    && (s.country.is_empty() || f.countrycode == s.country)
                    && (s.codec.is_empty() || f.codec == s.codec)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn radio_list(&self) -> &Vec<Station> {
        if self.radio.show_favs { &self.settings.radio.favs } else { &self.radio.results }
    }

    /// Next / previous station in the list that is shown.
    pub(super) fn radio_step(&mut self, delta: i32) {
        let rows = self.radio_rows();
        if rows.is_empty() {
            return;
        }
        let list = self.radio_list();
        let current = self.radio.connecting.as_ref().map(|(s, _)| s).or(self.player.live.as_ref().map(|l| &l.station)).map(|s| key(s).to_string());
        let pos = current.and_then(|k| rows.iter().position(|&i| key(&list[i]) == k));
        let n = rows.len() as i32;
        let next = match pos {
            Some(p) => (p as i32 + delta).rem_euclid(n) as usize,
            None => 0,
        };
        let station = list[rows[next]].clone();
        self.radio.scroll_to = Some(next);
        self.radio_play(station);
    }

    /// The player's station name was clicked: show it in the list.
    pub(super) fn radio_show_current(&mut self) {
        let Some(k) = self.player.live.as_ref().map(|l| key(&l.station).to_string()) else { return };
        self.tab = Tab::Radio;
        let find = |app: &App| {
            let list = app.radio_list();
            app.radio_rows().iter().position(|&i| key(&list[i]) == k)
        };
        let mut row = find(self);
        if row.is_none() && self.settings.radio.favs.iter().any(|f| key(f) == k) {
            self.radio.show_favs = true;
            self.radio.query.clear();
            row = find(self);
        }
        self.radio.selected = Some(k);
        self.radio.scroll_to = row;
    }

    fn radio_toggle_fav(&mut self, station: Station) {
        let favs = &mut self.settings.radio.favs;
        if let Some(i) = favs.iter().position(|f| key(f) == key(&station)) {
            favs.remove(i);
            self.log(Level::Info, tf!("„{}“ aus den Favoriten entfernt", "Removed “{}” from favourites", station.name));
        } else {
            let msg = tf!("„{}“ zu den Favoriten hinzugefügt", "Added “{}” to favourites", station.name);
            favs.push(station);
            favs.sort_by_key(|f| f.name.to_lowercase());
            self.log(Level::Ok, msg);
        }
    }

    // ------------------------------------------------------------ window part

    pub(super) fn radio_view(&mut self, ui: &mut egui::Ui) {
        if !self.radio.started {
            self.radio_start();
        }
        self.radio_toolbar(ui);
        ui.add_space(theme::SP8);

        if let Some(e) = self.radio.error.clone() {
            theme::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    theme::icon(ui, Icon::Error, RED);
                    ui.label(RichText::new(e).color(RED));
                    if ui.add(theme::secondary_button(t("Nochmal versuchen", "Try again")).icon(Icon::Refresh)).clicked() {
                        if self.radio.genres.is_empty() {
                            self.radio_start();
                        } else {
                            self.radio_search();
                        }
                    }
                });
            });
            ui.add_space(theme::SP8);
        }

        let rows = self.radio_rows();
        if rows.is_empty() {
            let (title, text) = if self.radio.show_favs && self.settings.radio.favs.is_empty() {
                (
                    t("Noch keine Favoriten", "No favourites yet"),
                    t("Klicke in der Senderliste auf den Stern ☆, um einen Sender hier zu sammeln.", "Click the star ☆ in the station list to collect a station here."),
                )
            } else if self.radio.show_favs {
                (t("Kein Favorit passt zum Filter", "No favourite matches the filter"), t("Ändere die Suche oder setze die Filter zurück.", "Change the search or reset the filters."))
            } else if self.radio.searching.is_some() || !self.radio.searched {
                (t("Sender werden geladen …", "Loading stations …"), t("Das Verzeichnis von radio-browser.info wird abgefragt.", "Asking the radio-browser.info directory."))
            } else if self.radio.error.is_some() {
                return;
            } else {
                (t("Keine Sender gefunden", "No stations found"), t("Probiere einen anderen Namen oder weniger Filter.", "Try another name or fewer filters."))
            };
            ui.add_space(theme::SP16 * 2.0);
            ui.vertical_centered(|ui| {
                ui.set_max_width(520.0);
                theme::card(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(theme::SP8);
                        if self.radio.searching.is_some() && !self.radio.show_favs {
                            ui.add(egui::Spinner::new().size(28.0).color(BLUE_LIGHT));
                        } else {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), Sense::hover());
                            theme::paint_icon(ui.painter(), r, if self.radio.show_favs { Icon::Star } else { Icon::Radio }, FAINT);
                        }
                        ui.add_space(theme::SP8);
                        ui.label(RichText::new(title).font(theme::bold_font(18.0)).color(TEXT));
                        ui.add_space(theme::SP4);
                        ui.label(RichText::new(text).color(MUTED));
                        ui.add_space(theme::SP8);
                    });
                });
            });
            return;
        }
        self.radio_table(ui, &rows);
    }

    fn radio_toolbar(&mut self, ui: &mut egui::Ui) {
        let narrow = ui.available_width() < 900.0;
        let mut search = false;
        theme::toolbar(ui, |ui| {
            // first row: search, and all stations / favourites
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme::SP8;
                theme::icon(ui, Icon::Search, MUTED);
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.radio.query)
                        .hint_text(t("Sender suchen: Name …", "Find stations: name …"))
                        .desired_width(if narrow { 170.0 } else { 240.0 }),
                );
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    search = true;
                }
                if !self.radio.query.is_empty() && ui.add(theme::icon_button(Icon::Close)).on_hover_text(t("Suche leeren", "Clear search")).clicked() {
                    self.radio.query.clear();
                    search = true;
                }
                if !self.radio.show_favs && ui.add(theme::primary_button(t("Suchen", "Search")).icon(Icon::Search)).clicked() {
                    search = true;
                }
                ui.separator();
                ui.spacing_mut().item_spacing.x = theme::SP4;
                let all = if self.radio.searched { tf!("Alle Sender  ({})", "All stations  ({})", fmt_count(self.radio.results.len())) } else { t("Alle Sender", "All stations").to_string() };
                let favs = tf!("Favoriten  ({})", "Favourites  ({})", fmt_count(self.settings.radio.favs.len()));
                if ui.add(theme::secondary_button(&all).icon(Icon::Radio).selected(!self.radio.show_favs)).clicked() && self.radio.show_favs {
                    self.radio.show_favs = false;
                    if self.radio.stale {
                        search = true;
                    }
                }
                if ui.add(theme::secondary_button(&favs).icon(Icon::StarFull).icon_color(YELLOW).selected(self.radio.show_favs)).clicked() {
                    self.radio.show_favs = true;
                }
                if self.radio.searching.is_some() {
                    ui.add_space(theme::SP8);
                    ui.add(egui::Spinner::new().size(14.0).color(BLUE_LIGHT));
                    ui.label(RichText::new(t("Suche läuft …", "Searching …")).color(MUTED));
                }
            });
            ui.add_space(theme::SP8);
            // second row: the filters; wraps in narrow windows
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(theme::SP8, theme::SP8);
                search |= self.radio_filters(ui);
                let note = t("Verzeichnis: radio-browser.info", "Directory: radio-browser.info");
                if ui.available_size_before_wrap().x > 220.0 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(note).color(FAINT).size(12.0));
                    });
                }
            });
        });
        if search {
            self.radio_search();
        }
    }

    /// Genre, country, format and order. Returns true when one changed.
    fn radio_filters(&mut self, ui: &mut egui::Ui) -> bool {
        let before = (self.settings.radio.genre.clone(), self.settings.radio.country.clone(), self.settings.radio.codec.clone(), self.settings.radio.order);
        let popup = egui::PopupCloseBehavior::CloseOnClickOutside;

        // genre, with a find box because the list is long
        wrap(ui, 230.0);
        ui.horizontal(|ui| {
            let s = &mut self.settings.radio;
            let active = !s.genre.is_empty();
            ui.label(RichText::new("Genre:").color(if active { BLUE_LIGHT } else { MUTED }).strong());
            let shown = if active { cap(&s.genre) } else { t("Alle", "All").to_string() };
            egui::ComboBox::from_id_salt("radio_genre").width(150.0).height(420.0).close_behavior(popup).selected_text(shown).show_ui(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.radio.genre_find).hint_text(t("Genre finden …", "Find genre …")).desired_width(170.0));
                if ui.selectable_label(s.genre.is_empty(), t("Alle Genres", "All genres")).clicked() {
                    s.genre.clear();
                    ui.close();
                }
                let find = self.radio.genre_find.trim().to_lowercase();
                for g in self.radio.genres.iter().filter(|g| find.is_empty() || g.name.contains(&find)) {
                    if ui.selectable_label(s.genre == g.name, format!("{}  ({})", cap(&g.name), fmt_count(g.count as usize))).clicked() {
                        s.genre = g.name.clone();
                        ui.close();
                    }
                }
                if self.radio.genres.is_empty() {
                    ui.label(RichText::new(t("Liste wird geladen …", "Loading list …")).color(FAINT));
                }
            });
        });

        wrap(ui, 240.0);
        ui.horizontal(|ui| {
            let s = &mut self.settings.radio;
            let active = !s.country.is_empty();
            ui.label(RichText::new(t("Land:", "Country:")).color(if active { BLUE_LIGHT } else { MUTED }).strong());
            let shown = if active {
                let long = self.radio.countries.iter().find(|c| c.code == s.country).map(|c| c.name.as_str()).unwrap_or("");
                radio::country_name(&s.country, long)
            } else {
                t("Alle", "All").to_string()
            };
            egui::ComboBox::from_id_salt("radio_country").width(150.0).height(420.0).close_behavior(popup).selected_text(shown).show_ui(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.radio.country_find).hint_text(t("Land finden …", "Find country …")).desired_width(170.0));
                if ui.selectable_label(s.country.is_empty(), t("Alle Länder", "All countries")).clicked() {
                    s.country.clear();
                    ui.close();
                }
                let find = self.radio.country_find.trim().to_lowercase();
                for c in &self.radio.countries {
                    let name = radio::country_name(&c.code, &c.name);
                    if !(find.is_empty() || name.to_lowercase().contains(&find) || c.name.to_lowercase().contains(&find) || c.code.to_lowercase() == find) {
                        continue;
                    }
                    if ui.selectable_label(s.country == c.code, format!("{name} ({})  · {}", c.code, fmt_count(c.count as usize))).clicked() {
                        s.country = c.code.clone();
                        ui.close();
                    }
                }
                if self.radio.countries.is_empty() {
                    ui.label(RichText::new(t("Liste wird geladen …", "Loading list …")).color(FAINT));
                }
            });
        });

        wrap(ui, 150.0);
        ui.horizontal(|ui| {
            let s = &mut self.settings.radio;
            let active = !s.codec.is_empty();
            ui.label(RichText::new("Format:").color(if active { BLUE_LIGHT } else { MUTED }).strong());
            let shown = if active { s.codec.clone() } else { t("Alle", "All").to_string() };
            egui::ComboBox::from_id_salt("radio_codec").width(70.0).selected_text(shown).show_ui(ui, |ui| {
                for c in CODECS {
                    let label = if c.is_empty() { t("Alle", "All") } else { c };
                    ui.selectable_value(&mut s.codec, c.to_string(), label);
                }
            });
        });

        wrap(ui, 240.0);
        ui.horizontal(|ui| {
            let s = &mut self.settings.radio;
            ui.label(RichText::new(t("Sortierung:", "Sort by:")).color(MUTED).strong());
            egui::ComboBox::from_id_salt("radio_order").width(120.0).selected_text(s.order.label()).show_ui(ui, |ui| {
                for o in Order::ALL {
                    ui.selectable_value(&mut s.order, o, o.label());
                }
            });
        });

        let s = &mut self.settings.radio;
        if (!s.genre.is_empty() || !s.country.is_empty() || !s.codec.is_empty())
            && ui.add(theme::icon_button(Icon::Reset)).on_hover_text(t("Filter zurücksetzen", "Reset filters")).clicked()
        {
            s.genre.clear();
            s.country.clear();
            s.codec.clear();
        }
        let s = &self.settings.radio;
        (s.genre.clone(), s.country.clone(), s.codec.clone(), s.order) != before
    }

    fn radio_table(&mut self, ui: &mut egui::Ui, rows: &[usize]) {
        let list = if self.radio.show_favs { &self.settings.radio.favs } else { &self.radio.results };
        let favs: HashSet<&str> = self.settings.radio.favs.iter().map(key).collect();
        let live = self.player.live.as_ref().map(|l| key(&l.station).to_string());
        let connecting = self.radio.connecting.as_ref().map(|(s, _)| key(s).to_string());
        let playing = self.player.is_playing();
        let selected = self.radio.selected.clone();
        let scroll_to = self.radio.scroll_to.take();
        let mut actions: Vec<RadioAction> = Vec::new();

        let flex = (ui.available_width() - 26.0 - 24.0 - 150.0 - 64.0 - 64.0 - 76.0 - 12.0 * 8.0).max(260.0);
        let right = egui::Layout::right_to_left(egui::Align::Center);
        let mut table = TableBuilder::new(ui);
        if let Some(row) = scroll_to {
            table = table.scroll_to_row(row, Some(egui::Align::Center));
        }
        table
            .striped(true)
            .resizable(true)
            .sense(Sense::click())
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(26.0))
            .column(Column::exact(24.0))
            .column(Column::initial(flex * 0.45).at_least(120.0).clip(true))
            .column(Column::initial(flex * 0.55).at_least(100.0).clip(true))
            .column(Column::initial(150.0).at_least(70.0).clip(true))
            .column(Column::initial(64.0).at_least(56.0))
            .column(Column::initial(64.0).at_least(52.0))
            .column(Column::remainder().at_least(64.0))
            .min_scrolled_height(0.0)
            .header(32.0, |mut header| {
                header.col(|_| {});
                header.col(|_| {});
                for (k, name) in [(0, "Name"), (1, "Genre"), (2, t("Land", "Country")), (3, "Format"), (4, "kbit/s"), (5, t("Stimmen", "Votes"))] {
                    header.col(|ui| {
                        let rt = RichText::new(name).font(theme::bold_font(13.5)).color(TEXT);
                        if k >= 4 {
                            ui.with_layout(right, |ui| ui.label(rt));
                        } else {
                            ui.label(rt);
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(theme::ROW_H, rows.len(), |mut row| {
                    let s = &list[rows[row.index()]];
                    let k = key(s);
                    let sel = selected.as_deref() == Some(k);
                    row.set_selected(sel);
                    let is_fav = favs.contains(k);
                    row.col(|ui| {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::click());
                        let c = if is_fav { YELLOW } else if resp.hovered() { TEXT } else { FAINT };
                        theme::paint_icon(ui.painter(), r, if is_fav { Icon::StarFull } else { Icon::Star }, c);
                        let tip = if is_fav { t("Aus den Favoriten entfernen", "Remove from favourites") } else { t("Zu den Favoriten", "Add to favourites") };
                        if resp.on_hover_text(tip).clicked() {
                            actions.push(RadioAction::Fav(s.clone()));
                        }
                    });
                    let current = live.as_deref() == Some(k);
                    row.col(|ui| {
                        if connecting.as_deref() == Some(k) {
                            ui.add(egui::Spinner::new().size(14.0).color(YELLOW));
                        } else if current {
                            player::state_icon(ui, playing).on_hover_text(if playing { t("Läuft gerade", "Playing now") } else { t("Gestoppt", "Stopped") });
                        } else {
                            theme::icon(ui, Icon::Radio, if sel { TEXT } else { FAINT });
                        }
                    });
                    row.col(|ui| {
                        let rt = RichText::new(&s.name);
                        let rt = if current && !sel { rt.color(GREEN).strong() } else { rt.color(TEXT) };
                        ui.add(egui::Label::new(rt).truncate().selectable(false));
                    });
                    let side = if sel { TEXT } else { MUTED };
                    row.col(|ui| {
                        ui.add(egui::Label::new(RichText::new(s.genres()).color(side)).truncate().selectable(false));
                    });
                    row.col(|ui| {
                        ui.add(egui::Label::new(RichText::new(radio::country_name(&s.countrycode, &s.country)).color(side)).truncate().selectable(false));
                    });
                    row.col(|ui| {
                        if !s.codec.is_empty() {
                            theme::badge(ui, &s.codec, if sel { TEXT } else { MUTED });
                        }
                    });
                    row.col(|ui| {
                        ui.with_layout(right, |ui| {
                            let b = if s.bitrate > 0 { s.bitrate.to_string() } else { "–".into() };
                            ui.add(egui::Label::new(RichText::new(b).monospace().color(side)).selectable(false));
                        });
                    });
                    row.col(|ui| {
                        ui.with_layout(right, |ui| {
                            ui.add(egui::Label::new(RichText::new(fmt_count(s.votes as usize)).monospace().color(side)).selectable(false));
                        });
                    });
                    let resp = row.response();
                    if resp.double_clicked() {
                        actions.push(RadioAction::Play(s.clone()));
                    } else if resp.clicked() || resp.secondary_clicked() {
                        actions.push(RadioAction::Select(k.to_string()));
                    }
                    resp.context_menu(|ui| {
                        ui.set_min_width(250.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        if ui.add(theme::menu_item(Some(Icon::Play), t("Abspielen", "Play"))).clicked() {
                            actions.push(RadioAction::Play(s.clone()));
                            ui.close();
                        }
                        let (label, icon) = if is_fav {
                            (t("Aus den Favoriten entfernen", "Remove from favourites"), Icon::Star)
                        } else {
                            (t("Zu den Favoriten", "Add to favourites"), Icon::StarFull)
                        };
                        if ui.add(theme::menu_item(Some(icon), label)).clicked() {
                            actions.push(RadioAction::Fav(s.clone()));
                            ui.close();
                        }
                        super::menu_separator(ui);
                        let web = s.homepage.starts_with("https://") || s.homepage.starts_with("http://");
                        if web && ui.add(theme::menu_item(Some(Icon::Globe), t("Webseite des Senders öffnen", "Open the station's website"))).clicked() {
                            actions.push(RadioAction::Homepage(s.homepage.clone()));
                            ui.close();
                        }
                        if ui.add(theme::menu_item(Some(Icon::Copy), t("Stream-Adresse kopieren", "Copy stream address"))).clicked() {
                            ui.ctx().copy_text(s.url.clone());
                            ui.close();
                        }
                    });
                });
            });

        for a in actions {
            match a {
                RadioAction::Select(k) => self.radio.selected = Some(k),
                RadioAction::Play(s) => self.radio_play(s),
                RadioAction::Fav(s) => self.radio_toggle_fav(s),
                RadioAction::Homepage(url) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
            }
        }
    }
}
