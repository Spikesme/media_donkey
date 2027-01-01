//! The look of Media Donkey: dark, slightly blue surfaces in clear steps,
//! PowerShell blue for the header, and accent colours that each mean one
//! thing. All colours, spacings and the shared building blocks live here.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Response, Sense, Shadow, Stroke, TextStyle, Ui, Vec2, pos2, vec2,
};

// ------------------------------------------------------------ surfaces
// every level is visibly lighter than the one below it

/// Table and main area.
pub const BG: Color32 = Color32::from_rgb(0x08, 0x0B, 0x12);
/// Every second table row.
pub const STRIPE: Color32 = Color32::from_rgb(0x0D, 0x12, 0x1C);
/// Side bars, status bar, tool bars.
pub const PANEL: Color32 = Color32::from_rgb(0x13, 0x1B, 0x2A);
/// Cards in the side bars, dialogs, menus.
pub const CARD: Color32 = Color32::from_rgb(0x1E, 0x2A, 0x40);
/// Normal buttons and the table header.
pub const RAISED: Color32 = Color32::from_rgb(0x2C, 0x3C, 0x59);
/// Buttons under the mouse.
pub const HOVER: Color32 = Color32::from_rgb(0x37, 0x4A, 0x6C);
/// Normal buttons while pressed.
pub const PRESSED: Color32 = Color32::from_rgb(0x24, 0x32, 0x4B);
/// Input fields: darker than everything, so they look sunk in.
pub const INPUT: Color32 = Color32::from_rgb(0x0A, 0x0F, 0x19);
/// Outlines of cards and fields.
pub const LINE: Color32 = Color32::from_rgb(0x3B, 0x4D, 0x6E);
/// Outline of a button under the mouse.
pub const LINE_HOVER: Color32 = Color32::from_rgb(0x56, 0x6C, 0x94);
/// Header and tabs: PowerShell blue.
pub const HEADER: Color32 = Color32::from_rgb(0x0C, 0x1D, 0x3A);
/// The selected table row.
pub const SELECT: Color32 = Color32::from_rgb(0x1A, 0x4A, 0x86);
/// A table row under the mouse (just a hint).
pub const ROW_HOVER: Color32 = Color32::from_rgb(0x15, 0x20, 0x33);
/// Disabled buttons: flat, a little above the card.
pub const DISABLED: Color32 = Color32::from_rgb(0x1A, 0x25, 0x38);

// ------------------------------------------------------------ text

/// Main text and titles.
pub const TEXT: Color32 = Color32::from_rgb(0xE8, 0xED, 0xF5);
/// Side information, labels.
pub const MUTED: Color32 = Color32::from_rgb(0xA9, 0xB7, 0xCD);
/// Hints and unimportant details.
pub const FAINT: Color32 = Color32::from_rgb(0x82, 0x92, 0xAE);

// ------------------------------------------------------------ accents: one meaning each

/// Main action, active tab, progress (white text on it).
pub const BLUE: Color32 = Color32::from_rgb(0x24, 0x68, 0xCC);
pub const BLUE_HOVER: Color32 = Color32::from_rgb(0x30, 0x78, 0xDE);
pub const BLUE_PRESSED: Color32 = Color32::from_rgb(0x1C, 0x55, 0xA8);
/// Section titles, links, focus outline.
pub const BLUE_LIGHT: Color32 = Color32::from_rgb(0x78, 0xB8, 0xFF);
/// Only the active sort column and unsaved changes.
pub const YELLOW: Color32 = Color32::from_rgb(0xFF, 0xD8, 0x4D);
/// Only the playing track and success.
pub const GREEN: Color32 = Color32::from_rgb(0x4C, 0xCB, 0x6B);
/// Only video.
pub const CYAN: Color32 = Color32::from_rgb(0x5F, 0xD4, 0xD6);
/// Only incomplete tags.
pub const MAGENTA: Color32 = Color32::from_rgb(0xDE, 0x97, 0xE5);
/// Only errors and deleting.
pub const RED: Color32 = Color32::from_rgb(0xF5, 0x80, 0x8F);
/// Surface of delete buttons.
pub const DANGER: Color32 = Color32::from_rgb(0xA8, 0x2A, 0x3C);
pub const DANGER_HOVER: Color32 = Color32::from_rgb(0xBE, 0x35, 0x49);
pub const DANGER_PRESSED: Color32 = Color32::from_rgb(0x8C, 0x22, 0x32);

// ------------------------------------------------------------ player artwork

/// Gradient behind the cover picture.
pub const COVER_TOP: Color32 = Color32::from_rgb(0x1F, 0x4E, 0x9A);
pub const COVER_SIDE: Color32 = Color32::from_rgb(0x2C, 0x3F, 0x8A);
pub const COVER_BOTTOM: Color32 = Color32::from_rgb(0x0B, 0x16, 0x30);
/// Fine grid lines in the equalizer.
pub const EQ_GRID: Color32 = Color32::from_rgb(0x17, 0x22, 0x36);
/// Fader slots in the equalizer.
pub const EQ_SLOT: Color32 = Color32::from_rgb(0x22, 0x30, 0x48);

// ------------------------------------------------------------ spacing grid

pub const SP4: f32 = 4.0;
pub const SP8: f32 = 8.0;
pub const SP12: f32 = 12.0;
pub const SP16: f32 = 16.0;

/// Height of every button and input field.
pub const CONTROL_H: f32 = 32.0;
/// Height of a table row.
pub const ROW_H: f32 = 28.0;
pub const BUTTON_RADIUS: u8 = 6;
pub const CARD_RADIUS: u8 = 8;

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.override_text_color = Some(TEXT);
        v.weak_text_color = Some(FAINT);
        v.panel_fill = PANEL;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(CARD_RADIUS);
        v.menu_corner_radius = CornerRadius::same(BUTTON_RADIUS);
        // soft shadows only for windows, dialogs and menus
        v.window_shadow = Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(150) };
        v.popup_shadow = Shadow { offset: [0, 6], blur: 16, spread: 0, color: Color32::from_black_alpha(130) };
        v.extreme_bg_color = INPUT;
        v.text_edit_bg_color = Some(INPUT);
        v.faint_bg_color = STRIPE;
        v.hyperlink_color = BLUE_LIGHT;
        v.warn_fg_color = YELLOW;
        v.error_fg_color = RED;
        v.selection.bg_fill = SELECT;
        // also the outline of a focused input field
        v.selection.stroke = Stroke::new(1.0, BLUE_LIGHT);
        v.disabled_alpha = 0.6;

        v.table.striped = true;
        v.table.stripe_fill = Some(STRIPE);
        v.table.header_fill = RAISED;
        v.table.hovered_row_fill = Some(ROW_HOVER);
        v.table.selected_row_fill = Some(SELECT);
        v.table.corner_radius = CornerRadius::same(BUTTON_RADIUS);
        v.table.cell_margin = egui::Margin::symmetric(6, 0);
        // column dividers stay very quiet
        v.table.resize_stroke = Some(Stroke::new(1.0, ROW_HOVER));

        let r = CornerRadius::same(BUTTON_RADIUS);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = PANEL;
        w.noninteractive.weak_bg_fill = PANEL;
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = r;

        // bg_fill: check boxes and sliders (sunk in); weak_bg_fill: buttons and boxes
        w.inactive.bg_fill = INPUT;
        w.inactive.weak_bg_fill = RAISED;
        w.inactive.bg_stroke = Stroke::new(1.0, LINE);
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = r;
        w.inactive.expansion = 0.0;

        w.hovered.bg_fill = INPUT;
        w.hovered.weak_bg_fill = HOVER;
        w.hovered.bg_stroke = Stroke::new(1.0, LINE_HOVER);
        w.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        w.hovered.corner_radius = r;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = INPUT;
        w.active.weak_bg_fill = PRESSED;
        w.active.bg_stroke = Stroke::new(1.0, BLUE_LIGHT);
        w.active.fg_stroke = Stroke::new(2.0, Color32::WHITE);
        w.active.corner_radius = r;
        w.active.expansion = 0.0;

        w.open.bg_fill = INPUT;
        w.open.weak_bg_fill = HOVER;
        w.open.bg_stroke = Stroke::new(1.0, BLUE_LIGHT);
        w.open.fg_stroke = Stroke::new(1.0, TEXT);
        w.open.corner_radius = r;

        let s = &mut style.spacing;
        s.item_spacing = vec2(SP8, SP8);
        // 7 px above and below centres one line of text in the 32 px fields
        s.button_padding = vec2(SP12, 7.0);
        s.interact_size.y = CONTROL_H;
        s.icon_width = 16.0;
        s.icon_width_inner = 9.0;
        s.icon_spacing = SP8;
        s.menu_margin = egui::Margin::same(SP4 as i8);
        s.window_margin = egui::Margin::same(SP16 as i8);
        s.combo_height = 320.0;
        s.scroll.bar_width = 8.0;
        s.scroll.floating = true;

        style.text_styles.insert(TextStyle::Heading, FontId::new(19.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Button, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace));
    });
}

/// Find a font installed on this computer (system-wide or for this user).
fn read_font(file: &str) -> Option<Vec<u8>> {
    let mut dirs = vec![std::path::PathBuf::from("C:\\Windows\\Fonts")];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(std::path::PathBuf::from(local).join("Microsoft\\Windows\\Fonts"));
    }
    dirs.iter().find_map(|d| std::fs::read(d.join(file)).ok())
}

/// Family for bold Aptos text (falls back to the normal font).
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// Aptos for all normal text, the console font for the monospace text.
/// The built-in fonts stay behind them for symbols Aptos doesn't have.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let proportional = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut bold_list = proportional.clone();
    if let Some(bytes) = read_font("Aptos.ttf") {
        fonts.font_data.insert("aptos".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            list.insert(0, "aptos".into());
        }
        bold_list.insert(0, "aptos".into());
    }
    if let Some(bytes) = read_font("Aptos-Bold.ttf") {
        fonts.font_data.insert("aptos_bold".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        bold_list.insert(0, "aptos_bold".into());
    }
    fonts.families.insert(bold(), bold_list);
    let candidates = [
        "C:\\Windows\\Fonts\\CascadiaMono.ttf",
        "C:\\Windows\\Fonts\\consola.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "console".into(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
                list.insert(0, "console".into());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
}

/// Bold text in the given size.
pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, bold())
}

// ------------------------------------------------------------ cards and titles

fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(egui::Margin::same(SP12 as i8))
}

/// Section title: bold blue text with a short blue bar on the left.
pub fn section_title(ui: &mut Ui, text: &str) {
    let galley = ui.painter().layout_no_wrap(text.to_string(), bold_font(15.0), BLUE_LIGHT);
    let h = galley.size().y.max(18.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let bar = Rect::from_min_size(pos2(rect.left(), rect.center().y - 8.0), vec2(3.0, 16.0));
    ui.painter().rect_filled(bar, 1.5, BLUE);
    ui.painter().galley(pos2(rect.left() + 3.0 + SP8, rect.center().y - galley.size().y / 2.0), galley, BLUE_LIGHT);
}

/// One section of a side bar: a card with a title, followed by the gap to the next card.
pub fn section_card<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = card_frame()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(SP8, SP8);
            section_title(ui, title);
            add(ui)
        })
        .inner;
    ui.add_space(SP12);
    r
}

/// A card without a title.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_frame()
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// The tool bar above a list: a flat PANEL strip.
pub fn toolbar<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(egui::Margin::symmetric(SP12 as i8, SP8 as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Small label above an input field.
pub fn field_label(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).color(MUTED).size(12.5));
}

/// Plain hint text.
pub fn hint(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(FAINT).size(12.5)).wrap());
}

// ------------------------------------------------------------ badges and progress

/// A small tag with a RAISED surface, e.g. the file type in the list.
pub fn badge(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::monospace(11.0), color);
    let size = vec2(galley.size().x + 2.0 * 6.0, 18.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, 4.0, RAISED);
        p.galley(pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0), galley, color);
    }
    resp
}

/// A progress bar: dark track, blue fill. The text goes next to it.
/// `frac` = None shows a running stripe for "how much is not known yet".
pub fn progress_bar(ui: &mut Ui, width: f32, frac: Option<f32>) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 8.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 4.0, INPUT);
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, LINE), egui::StrokeKind::Outside);
    match frac {
        Some(f) => {
            let mut fill = rect;
            fill.set_right(rect.left() + rect.width() * f.clamp(0.0, 1.0));
            if fill.width() > 0.5 {
                p.rect_filled(fill, 4.0, BLUE);
            }
        }
        None => {
            let t = ui.input(|i| i.time) as f32;
            let seg = rect.width() * 0.3;
            let x = rect.left() - seg + (t * 0.6).fract() * (rect.width() + seg);
            let r = Rect::from_min_max(pos2(x.max(rect.left()), rect.top()), pos2((x + seg).min(rect.right()), rect.bottom()));
            if r.width() > 0.5 {
                p.rect_filled(r, 4.0, BLUE);
            }
            ui.ctx().request_repaint();
        }
    }
    resp
}

// ------------------------------------------------------------ icons

/// Single-colour symbols, drawn with lines so they all have the same size and weight.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Music,
    Video,
    Cd,
    Dups,
    Gear,
    Close,
    Refresh,
    Reset,
    Drive,
    Folder,
    Plus,
    Search,
    Play,
    Pause,
    Open,
    Copy,
    Globe,
    Trash,
    Save,
    Sparkle,
    Arrow,
    Eject,
    Record,
    Check,
    Warn,
    Info,
    Error,
    Log,
    Radio,
    Star,
    StarFull,
}

/// Draw an icon into `rect` (designed for 16×16, scales with the rect).
pub fn paint_icon(p: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height()) / 16.0;
    let c = rect.center();
    let at = |x: f32, y: f32| pos2(c.x + x * s, c.y + y * s);
    let st = Stroke::new(1.5 * s.max(0.75), color);
    let line = |pts: Vec<Pos2>| {
        p.add(egui::Shape::line(pts, st));
    };
    let closed = |pts: Vec<Pos2>| {
        p.add(egui::Shape::closed_line(pts, st));
    };
    let fill = |pts: Vec<Pos2>| {
        p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
    };
    let arc = |cx: f32, cy: f32, r: f32, a0: f32, a1: f32| -> Vec<Pos2> {
        let n = 20;
        (0..=n)
            .map(|i| {
                let a = a0 + (a1 - a0) * i as f32 / n as f32;
                at(cx + r * a.cos(), cy + r * a.sin())
            })
            .collect()
    };
    use std::f32::consts::PI;
    match icon {
        Icon::Music => {
            p.circle_filled(at(-2.5, 4.0), 2.8 * s, color);
            line(vec![at(0.0, 4.0), at(0.0, -6.5)]);
            line(vec![at(0.0, -6.5), at(4.5, -3.5)]);
        }
        Icon::Video => {
            p.rect_stroke(Rect::from_min_max(at(-7.0, -4.5), at(2.5, 4.5)), 1.5 * s, st, egui::StrokeKind::Middle);
            fill(vec![at(3.5, 0.0), at(7.5, -4.0), at(7.5, 4.0)]);
        }
        Icon::Cd => {
            p.circle_stroke(c, 7.0 * s, st);
            p.circle_stroke(c, 2.2 * s, st);
        }
        Icon::Dups => {
            p.rect_stroke(Rect::from_min_max(at(-6.5, -6.5), at(2.0, 2.0)), 1.5 * s, st, egui::StrokeKind::Middle);
            p.rect_stroke(Rect::from_min_max(at(-2.0, -2.0), at(6.5, 6.5)), 1.5 * s, st, egui::StrokeKind::Middle);
        }
        Icon::Gear => {
            p.circle_stroke(c, 3.6 * s, st);
            for k in 0..8 {
                let a = k as f32 * PI / 4.0;
                line(vec![at(5.2 * a.cos(), 5.2 * a.sin()), at(7.4 * a.cos(), 7.4 * a.sin())]);
            }
            p.circle_stroke(c, 5.4 * s, Stroke::new(1.2 * s.max(0.75), color));
        }
        Icon::Close => {
            line(vec![at(-4.5, -4.5), at(4.5, 4.5)]);
            line(vec![at(-4.5, 4.5), at(4.5, -4.5)]);
        }
        Icon::Refresh | Icon::Reset => {
            let (a0, a1) = (-PI * 0.35, PI * 1.45);
            let pts = arc(0.0, 0.5, 5.5, a0, a1);
            line(pts);
            // arrow head at the start of the arc
            let tip = at(5.5 * a0.cos(), 0.5 + 5.5 * a0.sin());
            let head = if icon == Icon::Refresh {
                vec![tip, pos2(tip.x - 4.5 * s, tip.y - 1.0 * s), pos2(tip.x - 0.5 * s, tip.y + 4.0 * s)]
            } else {
                vec![tip, pos2(tip.x + 0.5 * s, tip.y - 4.5 * s), pos2(tip.x - 4.0 * s, tip.y - 0.5 * s)]
            };
            fill(head);
        }
        Icon::Drive => {
            p.rect_stroke(Rect::from_min_max(at(-7.0, -3.5), at(7.0, 4.5)), 2.0 * s, st, egui::StrokeKind::Middle);
            p.circle_filled(at(4.2, 0.5), 1.2 * s, color);
            line(vec![at(-4.5, 0.5), at(0.5, 0.5)]);
        }
        Icon::Folder => {
            closed(vec![at(-7.0, -5.0), at(-2.5, -5.0), at(-1.0, -3.0), at(7.0, -3.0), at(7.0, 5.5), at(-7.0, 5.5)]);
        }
        Icon::Plus => {
            line(vec![at(0.0, -5.5), at(0.0, 5.5)]);
            line(vec![at(-5.5, 0.0), at(5.5, 0.0)]);
        }
        Icon::Search => {
            p.circle_stroke(at(-1.5, -1.5), 4.6 * s, st);
            p.line_segment([at(2.0, 2.0), at(6.5, 6.5)], Stroke::new(2.0 * s.max(0.75), color));
        }
        Icon::Play => fill(vec![at(-4.5, -6.5), at(6.5, 0.0), at(-4.5, 6.5)]),
        Icon::Pause => {
            p.rect_filled(Rect::from_center_size(at(-3.0, 0.0), vec2(3.0 * s, 12.0 * s)), 0.5, color);
            p.rect_filled(Rect::from_center_size(at(3.0, 0.0), vec2(3.0 * s, 12.0 * s)), 0.5, color);
        }
        Icon::Open => {
            line(vec![at(-1.0, -6.0), at(-6.0, -6.0), at(-6.0, 6.0), at(6.0, 6.0), at(6.0, 1.0)]);
            line(vec![at(-1.0, 1.0), at(6.5, -6.5)]);
            line(vec![at(1.5, -6.5), at(6.5, -6.5), at(6.5, -1.5)]);
        }
        Icon::Copy => {
            p.rect_stroke(Rect::from_min_max(at(-5.5, -5.0), at(5.5, 7.0)), 1.5 * s, st, egui::StrokeKind::Middle);
            p.rect_filled(Rect::from_min_max(at(-2.5, -7.0), at(2.5, -3.5)), 1.0, color);
            line(vec![at(-2.5, 0.0), at(2.5, 0.0)]);
            line(vec![at(-2.5, 3.0), at(2.5, 3.0)]);
        }
        Icon::Globe => {
            p.circle_stroke(c, 7.0 * s, st);
            line(vec![at(-7.0, 0.0), at(7.0, 0.0)]);
            let n = 20;
            let ell: Vec<Pos2> = (0..=n).map(|i| {
                let a = i as f32 / n as f32 * 2.0 * PI;
                at(3.0 * a.cos(), 7.0 * a.sin())
            }).collect();
            line(ell);
        }
        Icon::Trash => {
            line(vec![at(-6.5, -4.5), at(6.5, -4.5)]);
            line(vec![at(-2.0, -4.5), at(-2.0, -6.5), at(2.0, -6.5), at(2.0, -4.5)]);
            closed(vec![at(-5.0, -4.5), at(-4.0, 7.0), at(4.0, 7.0), at(5.0, -4.5)]);
            line(vec![at(-1.5, -1.5), at(-1.5, 4.5)]);
            line(vec![at(1.5, -1.5), at(1.5, 4.5)]);
        }
        Icon::Save => {
            closed(vec![at(-6.5, -6.5), at(4.0, -6.5), at(6.5, -4.0), at(6.5, 6.5), at(-6.5, 6.5)]);
            p.rect_filled(Rect::from_min_max(at(-3.5, -6.5), at(2.5, -2.5)), 0.5, color);
            p.rect_stroke(Rect::from_min_max(at(-4.0, 1.0), at(4.0, 6.5)), 0.5, st, egui::StrokeKind::Middle);
        }
        Icon::Sparkle => {
            fill(vec![at(0.0, -7.5), at(2.0, 0.0), at(0.0, 7.5), at(-2.0, 0.0)]);
            fill(vec![at(-7.5, 0.0), at(0.0, -2.0), at(7.5, 0.0), at(0.0, 2.0)]);
            fill(vec![at(5.0, -7.0), at(5.8, -5.8), at(5.0, -4.6), at(4.2, -5.8)]);
        }
        Icon::Arrow => {
            line(vec![at(-6.5, 0.0), at(6.0, 0.0)]);
            line(vec![at(1.5, -4.5), at(6.0, 0.0), at(1.5, 4.5)]);
        }
        Icon::Eject => {
            fill(vec![at(-6.5, 1.5), at(0.0, -6.0), at(6.5, 1.5)]);
            p.rect_filled(Rect::from_min_max(at(-6.5, 4.0), at(6.5, 6.5)), 0.5, color);
        }
        Icon::Record => {
            p.circle_filled(c, 5.5 * s, color);
        }
        Icon::Check => line(vec![at(-6.0, 0.5), at(-2.0, 4.5), at(6.0, -5.0)]),
        Icon::Warn => {
            closed(vec![at(0.0, -7.0), at(7.5, 6.5), at(-7.5, 6.5)]);
            line(vec![at(0.0, -2.0), at(0.0, 2.0)]);
            p.circle_filled(at(0.0, 4.3), 1.0 * s, color);
        }
        Icon::Info => {
            p.circle_stroke(c, 7.0 * s, st);
            p.circle_filled(at(0.0, -3.5), 1.1 * s, color);
            line(vec![at(0.0, -0.5), at(0.0, 4.5)]);
        }
        Icon::Error => {
            p.circle_stroke(c, 7.0 * s, st);
            line(vec![at(-3.0, -3.0), at(3.0, 3.0)]);
            line(vec![at(-3.0, 3.0), at(3.0, -3.0)]);
        }
        Icon::Log => {
            for y in [-5.0, -1.5, 2.0, 5.5] {
                line(vec![at(-6.5, y), at(-5.0, y)]);
                line(vec![at(-2.5, y), at(6.5, y)]);
            }
        }
        Icon::Radio => {
            // a mast sending waves to both sides
            p.circle_filled(at(0.0, -1.0), 1.8 * s, color);
            line(vec![at(0.0, 1.0), at(0.0, 7.0)]);
            line(arc(0.0, -1.0, 4.2, -PI * 0.25, PI * 0.25));
            line(arc(0.0, -1.0, 4.2, PI * 0.75, PI * 1.25));
            line(arc(0.0, -1.0, 7.2, -PI * 0.22, PI * 0.22));
            line(arc(0.0, -1.0, 7.2, PI * 0.78, PI * 1.22));
        }
        Icon::Star | Icon::StarFull => {
            let pts: Vec<Pos2> = (0..10)
                .map(|k| {
                    let a = -PI / 2.0 + k as f32 * PI / 5.0;
                    let r = if k % 2 == 0 { 7.2 } else { 3.0 };
                    at(r * a.cos(), 0.6 + r * a.sin())
                })
                .collect();
            if icon == Icon::StarFull {
                // a star is not convex: fill the middle, then the five points
                p.add(egui::Shape::convex_polygon(pts.iter().skip(1).step_by(2).copied().collect(), color, Stroke::NONE));
                for k in 0..5 {
                    let tip = pts[2 * k];
                    let l = pts[(2 * k + 9) % 10];
                    let r = pts[2 * k + 1];
                    p.add(egui::Shape::convex_polygon(vec![l, tip, r], color, Stroke::NONE));
                }
            } else {
                closed(pts);
            }
        }
    }
}

/// An icon as a widget of its own (16×16).
pub fn icon(ui: &mut Ui, icon: Icon, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_icon(ui.painter(), rect, icon, color);
    }
    resp
}

// ------------------------------------------------------------ buttons

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtnKind {
    /// Blue: the main action (at most one per card).
    Primary,
    /// RAISED with an outline: everything else.
    Secondary,
    /// Dark red: deleting only.
    Danger,
    /// No surface until the mouse is on it: small tool buttons.
    Ghost,
    /// The area tabs in the header.
    Tab,
    /// An entry in a menu.
    Menu,
}

/// A button in one of the three styles, with an optional drawn icon.
/// Hover, pressed, focus and disabled each look different; disabled text stays readable.
#[must_use = "add it with ui.add(…)"]
pub struct Btn {
    text: String,
    icon: Option<Icon>,
    kind: BtnKind,
    min_w: f32,
    full: bool,
    h: f32,
    selected: bool,
    color: Option<Color32>,
    icon_color: Option<Color32>,
}

impl Btn {
    pub fn new(kind: BtnKind, text: impl Into<String>) -> Self {
        Self { text: text.into(), icon: None, kind, min_w: 0.0, full: false, h: CONTROL_H, selected: false, color: None, icon_color: None }
    }
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    /// As wide as the space available.
    pub fn full(mut self) -> Self {
        self.full = true;
        self
    }
    pub fn min_width(mut self, w: f32) -> Self {
        self.min_w = w;
        self
    }
    pub fn height(mut self, h: f32) -> Self {
        self.h = h;
        self
    }
    /// A smaller tool button for dense rows.
    pub fn small(mut self) -> Self {
        self.h = 24.0;
        self
    }
    pub fn selected(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }
    /// Text colour (e.g. red for a delete entry in a menu).
    pub fn color(mut self, c: Color32) -> Self {
        self.color = Some(c);
        self
    }
    pub fn icon_color(mut self, c: Color32) -> Self {
        self.icon_color = Some(c);
        self
    }
}

pub fn primary_button(text: &str) -> Btn {
    Btn::new(BtnKind::Primary, text)
}
pub fn secondary_button(text: &str) -> Btn {
    Btn::new(BtnKind::Secondary, text)
}
pub fn danger_button(text: &str) -> Btn {
    Btn::new(BtnKind::Danger, text)
}
/// A square tool button with only an icon.
pub fn icon_button(icon: Icon) -> Btn {
    Btn::new(BtnKind::Ghost, "").icon(icon)
}
pub fn menu_item(icon: Option<Icon>, text: &str) -> Btn {
    let b = Btn::new(BtnKind::Menu, text).full().height(28.0);
    match icon {
        Some(i) => b.icon(i),
        None => b,
    }
}

impl egui::Widget for Btn {
    fn ui(self, ui: &mut Ui) -> Response {
        let enabled = ui.is_enabled();
        let strong = matches!(self.kind, BtnKind::Primary | BtnKind::Danger) || (self.kind == BtnKind::Tab && self.selected);
        let font = if strong { bold_font(14.0) } else { FontId::proportional(if self.kind == BtnKind::Tab { 15.0 } else { 14.0 }) };
        let pad = if self.text.is_empty() { 0.0 } else if self.kind == BtnKind::Menu { SP8 } else { SP12 };
        let icon_w = if self.icon.is_some() { 16.0 } else { 0.0 };
        let gap = if self.icon.is_some() && !self.text.is_empty() { SP8 } else { 0.0 };

        // lay out the text, shortened with … when there is not enough room
        let avail = ui.available_width();
        let max_text = if self.full { (avail - 2.0 * pad - icon_w - gap).max(10.0) } else { f32::INFINITY };
        let mut job = egui::text::LayoutJob::simple_singleline(self.text.clone(), font, Color32::PLACEHOLDER);
        job.wrap = egui::text::TextWrapping { max_width: max_text, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        let galley = ui.painter().layout_job(job);

        let content_w = icon_w + gap + galley.size().x;
        let mut w = if self.text.is_empty() { self.h } else { content_w + 2.0 * pad };
        w = w.max(self.min_w);
        if self.full {
            w = w.max(avail);
        }
        let (rect, resp) = ui.allocate_exact_size(vec2(w, self.h), Sense::click());
        if !ui.is_rect_visible(rect) {
            return resp;
        }

        // disabled buttons get their own colours instead of the general fading
        let mut p = ui.painter().clone();
        if !enabled {
            let alpha = ui.visuals().disabled_alpha().max(0.01);
            p.set_opacity((p.opacity() / alpha).min(1.0));
        }
        let hovered = enabled && resp.hovered();
        let pressed = enabled && resp.is_pointer_button_down_on();

        let white = Color32::WHITE;
        let (fill, stroke, text_c) = match self.kind {
            BtnKind::Primary => {
                if !enabled {
                    (DISABLED, Stroke::new(1.0, LINE), FAINT)
                } else {
                    (if pressed { BLUE_PRESSED } else if hovered { BLUE_HOVER } else { BLUE }, Stroke::NONE, white)
                }
            }
            BtnKind::Danger => {
                if !enabled {
                    (DISABLED, Stroke::new(1.0, LINE), FAINT)
                } else {
                    (if pressed { DANGER_PRESSED } else if hovered { DANGER_HOVER } else { DANGER }, Stroke::NONE, white)
                }
            }
            BtnKind::Secondary => {
                if !enabled {
                    (DISABLED, Stroke::new(1.0, LINE.gamma_multiply(0.7)), FAINT)
                } else if self.selected {
                    (SELECT, Stroke::new(1.0, BLUE_LIGHT), white)
                } else {
                    let f = if pressed { PRESSED } else if hovered { HOVER } else { RAISED };
                    (f, Stroke::new(1.0, if hovered { LINE_HOVER } else { LINE }), TEXT)
                }
            }
            BtnKind::Ghost | BtnKind::Menu => {
                let f = if !enabled {
                    Color32::TRANSPARENT
                } else if pressed {
                    PRESSED
                } else if hovered {
                    HOVER
                } else if self.selected {
                    SELECT
                } else {
                    Color32::TRANSPARENT
                };
                let c = if !enabled { FAINT } else if hovered || self.selected { white } else { TEXT };
                (f, Stroke::NONE, c)
            }
            BtnKind::Tab => {
                if self.selected {
                    (if hovered { BLUE_HOVER } else { BLUE }, Stroke::NONE, white)
                } else {
                    let f = if pressed { PRESSED } else if hovered { RAISED } else { Color32::TRANSPARENT };
                    (f, Stroke::NONE, if hovered { TEXT } else { MUTED })
                }
            }
        };
        let text_c = if enabled { self.color.unwrap_or(text_c) } else { text_c };
        let radius = CornerRadius::same(BUTTON_RADIUS);
        p.rect_filled(rect, radius, fill);
        if stroke.width > 0.0 {
            p.rect_stroke(rect, radius, stroke, egui::StrokeKind::Inside);
        }
        if resp.has_focus() {
            p.rect_stroke(rect.expand(2.0), CornerRadius::same(BUTTON_RADIUS + 2), Stroke::new(1.5, BLUE_LIGHT), egui::StrokeKind::Outside);
        }

        // content: centred, or left-aligned in menus
        let left = if self.kind == BtnKind::Menu || (self.full && self.kind == BtnKind::Ghost) {
            rect.left() + pad
        } else {
            rect.center().x - content_w / 2.0
        };
        let mut x = left;
        if let Some(i) = self.icon {
            let r = Rect::from_center_size(pos2(x + 8.0, rect.center().y), Vec2::splat(16.0));
            let ic = if enabled { self.icon_color.unwrap_or(text_c) } else { text_c };
            paint_icon(&p, r, i, ic);
            x += icon_w + gap;
        }
        if !self.text.is_empty() {
            p.galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, text_c);
        }
        if pressed || hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        resp
    }
}

// ------------------------------------------------------------ logo

const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

/// The donkey's head with ears and headphones, as a square cut from the logo.
fn head_crop(img: &image::DynamicImage) -> image::DynamicImage {
    let (w, h) = (img.width(), img.height());
    // the logo is 1536×1024; the head sits a bit left of the middle at the top
    let side = (h as f32 * 0.56) as u32;
    let x = ((w as f32 * 0.5) as u32).saturating_sub(side / 2 + w / 40);
    img.crop_imm(x, (h as f32 * 0.015) as u32, side.min(w - x), side.min(h))
}

fn to_color_image(img: &image::DynamicImage) -> egui::ColorImage {
    let rgba = img.to_rgba8();
    egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw())
}

/// The logo pictures, ready for drawing.
pub struct Logo {
    pub full: egui::TextureHandle,
    pub head: egui::TextureHandle,
}

impl Logo {
    pub fn load(ctx: &egui::Context) -> Option<Logo> {
        let img = image::load_from_memory(LOGO_PNG).ok()?;
        let full = img.resize(720, 480, image::imageops::FilterType::Triangle);
        let head = head_crop(&img).resize(256, 256, image::imageops::FilterType::Triangle);
        let opts = egui::TextureOptions::LINEAR;
        Some(Logo {
            full: ctx.load_texture("logo_full", to_color_image(&full), opts),
            head: ctx.load_texture("logo_head", to_color_image(&head), opts),
        })
    }
}

/// Window icon: the donkey's head from the logo.
pub fn icon_data() -> egui::IconData {
    if let Ok(img) = image::load_from_memory(LOGO_PNG) {
        let head = head_crop(&img).resize_exact(64, 64, image::imageops::FilterType::Triangle).to_rgba8();
        return egui::IconData { rgba: head.into_raw(), width: 64, height: 64 };
    }
    old_icon()
}

/// Fallback icon: a light blue prompt arrow on the panel colour.
fn old_icon() -> egui::IconData {
    let n = 64usize;
    let mut rgba = vec![0u8; n * n * 4];
    let bg = PANEL.to_array();
    let fg = BLUE_LIGHT.to_array();
    for y in 0..n {
        for x in 0..n {
            let i = (y * n + x) * 4;
            let (fx, fy) = (x as f32, y as f32);
            let mut c = bg;
            // rounded square
            let d = |a: f32| (a - 31.5).abs();
            if d(fx) > 28.0 && d(fy) > 28.0 && ((d(fx) - 28.0).powi(2) + (d(fy) - 28.0).powi(2)) > 16.0 {
                c[3] = 0;
            }
            // ">" chevron
            let on_chev = fx >= 14.0 && fx <= 34.0 && (fy - 32.0).abs() <= (34.0 - fx) * 0.9 + 0.0
                && (fy - 32.0).abs() >= (34.0 - fx) * 0.9 - 7.0;
            // underscore
            let on_bar = fx >= 34.0 && fx <= 52.0 && fy >= 43.0 && fy <= 48.0;
            if on_chev || on_bar {
                c = fg;
            }
            rgba[i..i + 4].copy_from_slice(&c);
        }
    }
    egui::IconData { rgba, width: n as u32, height: n as u32 }
}
