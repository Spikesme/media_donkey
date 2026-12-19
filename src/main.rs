#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod i18n;
mod jobs;
mod model;
mod player;
mod theme;

use eframe::egui;

pub const APP_ID: &str = "Medien-Manager";

fn main() -> eframe::Result<()> {
    let mut screenshot: Option<std::path::PathBuf> = None;
    let mut scan: Option<std::path::PathBuf> = None;
    let mut lang: Option<i18n::LangChoice> = None;
    let mut start = app::StartPlayer::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--help" || a == "-h" {
            println!(
                "Media Donkey {}\n\
                 Find, tag, play and tidy up music and video files.\n\n\
                 Usage: media-donkey [options]\n\n\
                 Options:\n  \
                 --scan <folder>    start with a search of this folder\n  \
                 --play <file>      start playing this music file\n  \
                 --lang <de|en>     force the language\n  \
                 -h, --help         show this help\n  \
                 -V, --version      show the version",
                env!("CARGO_PKG_VERSION")
            );
            return Ok(());
        } else if a == "--version" || a == "-V" {
            println!("media-donkey {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        } else if a == "--screenshot" {
            screenshot = args.next().map(std::path::PathBuf::from);
        } else if let Some(p) = a.strip_prefix("--screenshot=") {
            screenshot = Some(p.into());
        } else if a == "--lang" {
            // force a language for this run: de or en
            match args.next().as_deref() {
                Some("de") => lang = Some(i18n::LangChoice::German),
                Some("en") => lang = Some(i18n::LangChoice::English),
                _ => {}
            }
        } else if a == "--play" {
            // start playing this music file (silent in picture runs)
            start.play = args.next().map(std::path::PathBuf::from);
        } else if a == "--eq-preset" {
            start.eq_preset = args.next().and_then(|v| v.parse().ok());
        } else if a == "--scan" {
            // start right away with a search of this folder
            scan = args.next().map(std::path::PathBuf::from);
        }
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Media Donkey")
        .with_app_id(APP_ID)
        .with_inner_size([1360.0, 900.0])
        .with_min_inner_size([1000.0, 680.0])
        .with_icon(theme::icon());
    if screenshot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }

    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport,
        persist_window: screenshot.is_none(),
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    if screenshot.is_some() {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }

    eframe::run_native(
        APP_ID,
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, screenshot, scan, lang, start)))),
    )
}
