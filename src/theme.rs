//! Dark look: near-black greys, blue for headings and main buttons,
//! PowerShell yellow kept for small highlights.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};

pub const HEADER: Color32 = Color32::from_rgb(0x17, 0x19, 0x1D);
pub const BG: Color32 = Color32::from_rgb(0x11, 0x12, 0x15);
/// The player strip: a dark, slightly blue tone.
pub const PLAYER_BG: Color32 = Color32::from_rgb(0x12, 0x18, 0x26);
pub const PANEL: Color32 = Color32::from_rgb(0x19, 0x1B, 0x1F);
pub const CARD: Color32 = Color32::from_rgb(0x21, 0x24, 0x29);
pub const INPUT: Color32 = Color32::from_rgb(0x0C, 0x0D, 0x10);
pub const LINE: Color32 = Color32::from_rgb(0x33, 0x37, 0x3E);
pub const SELECT: Color32 = Color32::from_rgb(0x1F, 0x45, 0x78);
/// Pleasant blue for the main buttons.
pub const BLUE: Color32 = Color32::from_rgb(0x2F, 0x7B, 0xE0);
/// Lighter blue for headings and outlines.
pub const BLUE_LIGHT: Color32 = Color32::from_rgb(0x5C, 0xA8, 0xFF);
pub const YELLOW: Color32 = Color32::from_rgb(0xFF, 0xE6, 0x00);
pub const YELLOW_SOFT: Color32 = Color32::from_rgb(0xF9, 0xF1, 0xA5);
pub const CYAN: Color32 = Color32::from_rgb(0x61, 0xD6, 0xD6);
pub const GREEN: Color32 = Color32::from_rgb(0x16, 0xC6, 0x0C);
pub const RED: Color32 = Color32::from_rgb(0xE7, 0x48, 0x56);
pub const MAGENTA: Color32 = Color32::from_rgb(0xD6, 0x70, 0xD6);
pub const TEXT: Color32 = Color32::from_rgb(0xEE, 0xED, 0xF0);
pub const DIM: Color32 = Color32::from_rgb(0x8F, 0xA3, 0xC0);

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.override_text_color = Some(TEXT);
        v.panel_fill = PANEL;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.extreme_bg_color = INPUT;
        v.faint_bg_color = Color32::from_rgb(0x1A, 0x1C, 0x21);
        v.hyperlink_color = CYAN;
        v.warn_fg_color = YELLOW;
        v.error_fg_color = RED;
        v.selection.bg_fill = SELECT;
        v.selection.stroke = Stroke::new(1.0, BLUE_LIGHT);
        v.window_corner_radius = CornerRadius::same(6);
        v.menu_corner_radius = CornerRadius::same(4);

        let r = CornerRadius::same(4);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = PANEL;
        w.noninteractive.weak_bg_fill = PANEL;
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = r;

        w.inactive.bg_fill = Color32::from_rgb(0x2A, 0x2D, 0x33);
        w.inactive.weak_bg_fill = Color32::from_rgb(0x2A, 0x2D, 0x33);
        w.inactive.bg_stroke = Stroke::new(1.0, LINE);
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = r;

        w.hovered.bg_fill = Color32::from_rgb(0x34, 0x38, 0x40);
        w.hovered.weak_bg_fill = Color32::from_rgb(0x34, 0x38, 0x40);
        w.hovered.bg_stroke = Stroke::new(1.0, BLUE_LIGHT);
        w.hovered.fg_stroke = Stroke::new(1.5, TEXT);
        w.hovered.corner_radius = r;

        w.active.bg_fill = Color32::from_rgb(0x3C, 0x41, 0x4A);
        w.active.weak_bg_fill = Color32::from_rgb(0x3C, 0x41, 0x4A);
        w.active.bg_stroke = Stroke::new(1.5, BLUE_LIGHT);
        w.active.fg_stroke = Stroke::new(2.0, BLUE_LIGHT);
        w.active.corner_radius = r;

        w.open.bg_fill = Color32::from_rgb(0x34, 0x38, 0x40);
        w.open.weak_bg_fill = Color32::from_rgb(0x34, 0x38, 0x40);
        w.open.bg_stroke = Stroke::new(1.0, BLUE_LIGHT);
        w.open.fg_stroke = Stroke::new(1.0, TEXT);
        w.open.corner_radius = r;

        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 4.0);
        style.spacing.interact_size.y = 24.0;
        style.text_styles.insert(TextStyle::Heading, FontId::new(19.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Button, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Small, FontId::new(11.5, FontFamily::Proportional));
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

/// Small section heading: blue text with a thin rule.
pub fn section(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new(text).color(BLUE_LIGHT).strong().size(14.5));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, LINE);
    ui.add_space(2.0);
}

/// A blue button for the main action.
pub fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text.to_string()).color(Color32::WHITE).strong())
        .fill(BLUE)
        .corner_radius(CornerRadius::same(4))
}

pub fn danger_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text.to_string()).color(TEXT).strong())
        .fill(Color32::from_rgb(0x7A, 0x1E, 0x2A))
        .stroke(Stroke::new(1.0, RED))
}

pub fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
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
pub fn icon() -> egui::IconData {
    if let Ok(img) = image::load_from_memory(LOGO_PNG) {
        let head = head_crop(&img).resize_exact(64, 64, image::imageops::FilterType::Triangle).to_rgba8();
        return egui::IconData { rgba: head.into_raw(), width: 64, height: 64 };
    }
    old_icon()
}

/// Fallback icon: a blue prompt arrow on dark grey.
fn old_icon() -> egui::IconData {
    let n = 64usize;
    let mut rgba = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let i = (y * n + x) * 4;
            let (fx, fy) = (x as f32, y as f32);
            let mut c = [0x19, 0x1B, 0x1F, 255];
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
                c = [0x5C, 0xA8, 0xFF, 255];
            }
            rgba[i..i + 4].copy_from_slice(&c);
        }
    }
    egui::IconData { rgba, width: n as u32, height: n as u32 }
}
