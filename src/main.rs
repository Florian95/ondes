//! Ondes: a Sonos remote for the desktop, drawn with egui and fastframe.

mod actions;
mod ambience;
mod app;
mod catalog;
mod demo;
mod desktop;
mod engine;
mod explore;
mod history;
mod i18n;
mod icons;
mod journal;
mod launcher;
mod library;
mod logos;
mod mini;
mod panel;
mod quality;
mod scenes;
mod services;
mod settings;
mod smapi;
mod sonos;
mod stats;
mod volume_bubble;
#[cfg(target_os = "macos")]
mod volume_keys;
mod widgets;

use std::path::PathBuf;

/// What the command line asks for. Besides normal use, it can take a
/// picture of the window and quit, for reviewing the design.
#[derive(Clone, Debug, Default)]
pub struct Args {
    /// Save a PNG of the window here once the rooms are loaded, then quit.
    pub screenshot: Option<PathBuf>,
    /// Open on this room's group.
    pub room: Option<String>,
    /// Open on this tab of the side panel (0, 1 or 2).
    pub tab: Option<usize>,
    /// Force an appearance instead of following the system.
    pub dark: Option<bool>,
    pub size: Option<[f32; 2]>,
    /// Open on this view: "explorer", "historique", "services" or "lecture".
    pub view: Option<String>,
    /// Look this up in the services on opening.
    pub search: Option<String>,
    /// Open on a service's folder: "service|kind|id|title|subtitle|art".
    pub open: Option<String>,
    /// Open the mini player (and capture it rather than the window).
    pub mini: bool,
    /// Open the launcher.
    pub launcher: bool,
    /// Open the history's stats over this many days.
    pub stats: Option<u32>,
    /// Seconds to wait after the rooms are in before the capture.
    pub wait: Option<u64>,
    /// A made-up house instead of the speakers (`demo.rs`).
    pub demo: bool,
    /// Turn the cover tint on for this run, whatever the settings say.
    pub tint: bool,
    /// Force a language instead of the settings' or the Mac's.
    pub lang: Option<i18n::Lang>,
}

impl Args {
    fn parse() -> Self {
        let mut args = Self::default();
        let mut words = std::env::args().skip(1);
        while let Some(word) = words.next() {
            match word.as_str() {
                "--screenshot" => args.screenshot = words.next().map(PathBuf::from),
                "--room" => args.room = words.next(),
                "--tab" => args.tab = words.next().and_then(|t| t.parse().ok()),
                "--dark" => args.dark = Some(true),
                "--light" => args.dark = Some(false),
                "--view" => args.view = words.next(),
                "--search" => args.search = words.next(),
                "--ouvrir" => args.open = words.next(),
                "--mini" => args.mini = true,
                "--launcher" => args.launcher = true,
                "--stats" => args.stats = words.next().and_then(|d| d.parse().ok()),
                "--wait" => args.wait = words.next().and_then(|w| w.parse().ok()),
                "--demo" => args.demo = true,
                "--tint" => args.tint = true,
                "--lang" => {
                    args.lang = match words.next().as_deref() {
                        Some("fr") => Some(i18n::Lang::Fr),
                        Some("en") => Some(i18n::Lang::En),
                        _ => None,
                    };
                }
                "--size" => {
                    args.size = words.next().and_then(|s| {
                        let (w, h) = s.split_once('x')?;
                        Some([w.parse().ok()?, h.parse().ok()?])
                    });
                }
                other => log::warn!("argument inconnu : {other}"),
            }
        }
        args
    }
}

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args = Args::parse();
    if args.demo {
        // SAFETY: no other thread runs yet.
        unsafe { demo::sandbox_home() };
    }
    let (size, min) = if args.mini && args.screenshot.is_some() {
        (mini::SIZE, mini::SIZE)
    } else {
        (args.size.unwrap_or([1180.0, 760.0]), [940.0, 600.0])
    };
    let viewport = egui::ViewportBuilder::default()
        .with_title("Ondes")
        .with_inner_size(size)
        .with_min_inner_size(min)
        // The GL config is chosen here, for every window: the mini
        // player's needs a clear background for its round corners.
        .with_transparent(true)
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false)
        // No icon of eframe's own: the Dock keeps the bundle's, Ondes.icns.
        .with_icon(std::sync::Arc::new(egui::IconData::default()));
    let options = eframe::NativeOptions {
        viewport,
        persist_window: args.screenshot.is_none(),
        ..Default::default()
    };
    eframe::run_native(
        "Ondes",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, args)))),
    )
}
