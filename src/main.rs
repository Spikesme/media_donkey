#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod cd;
mod encode;
mod i18n;
mod jobs;
mod model;
mod online;
mod player;
mod radio;
mod theme;

use eframe::egui;

pub const APP_ID: &str = "Medien-Manager";

fn main() -> eframe::Result<()> {
    let mut screenshot: Option<std::path::PathBuf> = None;
    let mut scan: Option<std::path::PathBuf> = None;
    let mut lang: Option<i18n::LangChoice> = None;
    let mut start = app::StartPlayer::default();
    let mut size = [1360.0f32, 900.0];
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--help" || a == "-h" {
            println!(
                "Media Donkey {}\n\
                 Find, tag, play and tidy up music and video files.\n\n\
                 Usage: media-donkey [options]\n\n\
                 Options:\n  \
                 --scan <folder>    start with a search of this folder\n  \
                 --play <file|url>  start playing this music file or radio stream\n  \
                 --lang <de|en>     force the language\n  \
                 --tab <radio|dups|cd>  open the web radio, duplicates or audio CD area\n  \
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
        } else if a == "--tab" {
            // open "radio", "dups" or "cd" at the start
            start.tab = args.next();
        } else if a == "--demo" {
            // sample CD and tag suggestions, for checking the look
            start.demo = true;
        } else if a == "--scan" {
            // start right away with a search of this folder
            scan = args.next().map(std::path::PathBuf::from);
        } else if a == "--size" {
            // window size for checks, e.g. 1280x720
            if let Some((w, h)) = args.next().as_deref().and_then(|v| v.split_once('x')) {
                if let (Ok(w), Ok(h)) = (w.trim().parse::<f32>(), h.trim().parse::<f32>()) {
                    size = [w, h];
                    start.size = Some(size);
                }
            }
        } else if a == "--select" {
            // select the first rows of the list (for checks)
            start.select = args.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        } else if a == "--settings" {
            start.settings = true;
        } else if a == "--busy" {
            // show a running sample task (for checks)
            start.busy = true;
        }
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Media Donkey")
        .with_app_id(APP_ID)
        .with_inner_size(size)
        .with_min_inner_size([1000.0, 680.0])
        .with_icon(theme::icon_data());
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
