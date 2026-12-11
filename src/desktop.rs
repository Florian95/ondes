//! The Mac around the window: the keyboard's media keys and the Now
//! Playing panel drive the group on screen, and a menu-bar item controls
//! it without the window.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use fastframe_now_playing as media;
use fastframe_tray::{Config, Event, MenuItem, Tray};

use crate::engine::{Command, Group, Playback};
use crate::i18n::{Lang, l, lang};

pub enum Action {
    Send(Box<Command>),
    /// Every playing group paused at once.
    PauseAll,
    ShowWindow,
    ToggleMini,
    Quit,
}

pub struct Desktop {
    controls: media::NowPlaying,
    tray: Option<Tray>,
    attached: bool,
    status: String,
    playing: Option<bool>,
    /// The cover the menu-bar item shows, by its address: none shows the
    /// level meter.
    shown_cover: Option<String>,
    /// The language the menu is worded in; it is worded again when it
    /// changes.
    menu_lang: Lang,
}

fn searching() -> &'static str {
    l("Recherche des enceintes…", "Looking for speakers…")
}

fn play_label() -> &'static str {
    play_label_for(false)
}

fn play_label_for(playing: bool) -> &'static str {
    match playing {
        true => "Pause",
        false => l("Lecture", "Play"),
    }
}

/// The menu's items that never change with what plays, by id.
fn fixed_labels() -> [(&'static str, &'static str); 7] {
    [
        ("next", l("Titre suivant", "Next track")),
        ("louder", l("Monter le volume", "Volume up")),
        ("quieter", l("Baisser le volume", "Volume down")),
        ("pause-all", l("Tout mettre en pause", "Pause all")),
        ("mini", l("Mini-lecteur", "Mini player")),
        ("show", l("Afficher Ondes", "Show Ondes")),
        ("quit", l("Quitter Ondes", "Quit Ondes")),
    ]
}

/// The cover file the menu-bar item draws: its icon is a plain function,
/// so the file waits here.
static COVER: Mutex<Option<PathBuf>> = Mutex::new(None);

impl Desktop {
    /// Starts both on the main thread, as macOS wants. Linux gets the
    /// media keys through MPRIS, and no tray item.
    pub fn start(ctx: &egui::Context) -> Self {
        let wake = ctx.clone();
        let controls = media::NowPlaying::start(media::App::new("ondes", "Ondes"), move || {
            wake.request_repaint();
        });
        let wake = ctx.clone();
        let tray = cfg!(target_os = "macos")
            .then(|| {
                Tray::spawn(
                    Config {
                        id: "ondes",
                        title: "Ondes".into(),
                        icon: tray_icon,
                        template_icon: Some(tray_icon),
                        themed_icon: false,
                        menu: vec![
                            MenuItem::action("status", searching()).enabled(false),
                            MenuItem::Separator,
                            MenuItem::action("play-pause", play_label()),
                            MenuItem::action("next", fixed_labels()[0].1),
                            MenuItem::action("louder", fixed_labels()[1].1),
                            MenuItem::action("quieter", fixed_labels()[2].1),
                            MenuItem::Separator,
                            MenuItem::action("pause-all", fixed_labels()[3].1),
                            MenuItem::Separator,
                            MenuItem::action("mini", fixed_labels()[4].1),
                            MenuItem::action("show", fixed_labels()[5].1),
                            MenuItem::action("quit", fixed_labels()[6].1),
                        ],
                    },
                    move || wake.request_repaint(),
                )
            })
            .flatten();
        Self {
            controls,
            tray,
            attached: false,
            status: String::new(),
            playing: None,
            shown_cover: None,
            menu_lang: lang(),
        }
    }

    /// Reads what the keys and the menu asked for since the last frame,
    /// and tells the desktop what the group on screen plays.
    pub fn frame(&mut self, group: Option<&Group>, cover: Option<&std::path::Path>) -> Vec<Action> {
        if !self.attached
            && let Some(tray) = &mut self.tray
        {
            tray.attach();
            self.attached = true;
        }
        self.reword_menu();
        // Drain both queues every frame, with or without a group, so the
        // menu still shows and quits the app while speakers are searched.
        let commands = self.controls.commands();
        let events: Vec<Event> = self.tray.as_ref().map(Tray::events).unwrap_or_default();
        let mut actions = Vec::new();
        for event in &events {
            match event {
                Event::Menu("pause-all") => actions.push(Action::PauseAll),
                Event::Menu("show") | Event::Show | Event::Toggle => {
                    actions.push(Action::ShowWindow);
                }
                Event::Menu("mini") => actions.push(Action::ToggleMini),
                Event::Menu("quit") => actions.push(Action::Quit),
                _ => {}
            }
        }
        for command in &commands {
            match command {
                media::Command::Raise => actions.push(Action::ShowWindow),
                media::Command::Quit => actions.push(Action::Quit),
                _ => {}
            }
        }
        let Some(group) = group else {
            return actions;
        };
        let id = group.id.clone();
        let toggle = group.toggle_command();
        let send = |command: Command| Action::Send(Box::new(command));
        for command in commands {
            let action = match command {
                media::Command::PlayPause => send(toggle.clone()),
                media::Command::Play => send(Command::Play(id.clone())),
                media::Command::Pause | media::Command::Stop => send(Command::Pause(id.clone())),
                media::Command::Next => send(Command::Next(id.clone())),
                media::Command::Previous => send(Command::Previous(id.clone())),
                media::Command::SetPosition { position, .. } => {
                    send(Command::Seek(id.clone(), position.as_secs() as u32))
                }
                media::Command::SeekBy(ms) => match group.live_elapsed() {
                    Some(elapsed) => {
                        let target = (elapsed as i64 + ms / 1000).max(0) as u32;
                        send(Command::Seek(id.clone(), target))
                    }
                    None => continue,
                },
                _ => continue,
            };
            actions.push(action);
        }
        for event in events {
            let action = match event {
                Event::Menu("play-pause") => send(toggle.clone()),
                Event::Menu("next") => send(Command::Next(id.clone())),
                Event::Menu(step @ ("louder" | "quieter")) => {
                    let step: i32 = if step == "louder" { 3 } else { -3 };
                    let volume = (group.volume as i32 + step).clamp(0, 100) as u8;
                    send(Command::GroupVolume(id.clone(), volume))
                }
                _ => continue,
            };
            actions.push(action);
        }

        self.publish(group, cover);
        actions
    }

    /// Words the menu again when the language has changed since it was
    /// built.
    fn reword_menu(&mut self) {
        if self.menu_lang == lang() {
            return;
        }
        self.menu_lang = lang();
        let Some(tray) = &mut self.tray else {
            return;
        };
        for (id, label) in fixed_labels() {
            tray.set_label(id, label);
        }
        // The group's status and the play button are worded again at the
        // next frame that has a group; until then the status is the search.
        self.playing = None;
        self.status.clear();
        tray.set_label("status", searching());
        tray.set_label("play-pause", play_label());
        tray.set_tooltip("Ondes");
    }

    fn publish(&mut self, group: &Group, cover: Option<&std::path::Path>) {
        let now = &group.now;
        let playing = group.playback.sounds();
        let steps = now.source.steps();
        let elapsed = group.live_elapsed().unwrap_or(0);
        let track = (!now.title.is_empty()).then(|| media::Track {
            id: format!("{}-{}-{}", group.id, now.track, now.title),
            title: now.title.clone(),
            artists: if now.subtitle.is_empty() {
                vec![group.name()]
            } else {
                vec![now.subtitle.clone()]
            },
            album: now.album.clone(),
            duration: now.duration.map(|d| Duration::from_secs(d.into())),
            art_file: cover.map(std::path::Path::to_path_buf),
            ..media::Track::default()
        });
        self.controls.update(media::State {
            playback: match group.playback {
                Playback::Playing | Playback::Loading => media::Playback::Playing,
                Playback::Paused => media::Playback::Paused,
                Playback::Stopped => media::Playback::Stopped,
            },
            track,
            position: Duration::from_secs(elapsed.into()),
            volume: Some(f64::from(group.volume) / 100.0),
            controls: media::Controls {
                play: !playing,
                pause: playing,
                next: steps,
                previous: steps,
                ..media::Controls::default()
            },
            ..media::State::default()
        });

        let Some(tray) = &mut self.tray else {
            return;
        };
        let status = if now.title.is_empty() {
            match lang() {
                Lang::Fr => format!("{} : rien en lecture", group.name()),
                Lang::En => format!("{}: nothing playing", group.name()),
            }
        } else {
            // French sets a space before the colon, English none.
            let colon = l(" :", ":");
            if now.subtitle.is_empty() {
                format!("{}{colon} {}", group.name(), now.title)
            } else {
                format!("{}{colon} {} · {}", group.name(), now.subtitle, now.title)
            }
        };
        let status: String = status.chars().take(60).collect();
        if status != self.status {
            tray.set_label("status", status.clone());
            tray.set_tooltip(format!("Ondes\n{status}"));
            self.status = status;
        }
        if self.playing != Some(playing) {
            tray.set_label("play-pause", play_label_for(playing));
            self.playing = Some(playing);
        }
        tray.set_enabled("next", steps);

        // While a group plays, its cover in the menu bar; the meter else.
        let wanted = cover
            .filter(|_| playing)
            .zip(now.art.clone())
            .map(|(file, art)| (file.to_path_buf(), art));
        if wanted.as_ref().map(|(_, art)| art) != self.shown_cover.as_ref() {
            self.shown_cover = wanted.as_ref().map(|(_, art)| art.clone());
            match wanted {
                Some((file, _)) => {
                    if let Ok(mut slot) = COVER.lock() {
                        *slot = Some(file);
                    }
                    tray.set_icon(cover_icon, None);
                }
                None => tray.set_icon(tray_icon, Some(tray_icon)),
            }
        }
    }
}

/// The cover in [`COVER`] at `size`, its corners rounded; the meter when
/// it cannot be read.
/// The small windows (the mini player, the volume bubble) have no
/// title bar: they draw their own buttons. If macOS ever gives one of
/// them the window buttons anyway, they go, and the log says when.
#[cfg(target_os = "macos")]
pub fn keep_buttonless() {
    use objc2_app_kit::{NSApplication, NSWindowButton};
    use std::sync::atomic::{AtomicBool, Ordering};
    static NOTED: AtomicBool = AtomicBool::new(false);
    let Some(main) = objc2::MainThreadMarker::new() else {
        return;
    };
    for window in NSApplication::sharedApplication(main).windows().iter() {
        if !window.title().to_string().starts_with("Ondes · ") {
            continue;
        }
        let buttons = [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ];
        for kind in buttons {
            if let Some(button) = window.standardWindowButton(kind)
                && !button.isHidden()
            {
                if !NOTED.swap(true, Ordering::Relaxed) {
                    log::warn!(
                        "fenêtre {} : boutons de fenêtre masqués (style {:?})",
                        window.title(),
                        window.styleMask()
                    );
                }
                button.setHidden(true);
            }
        }
    }
}

fn cover_icon(size: usize) -> Vec<u8> {
    let file = COVER.lock().ok().and_then(|slot| slot.clone());
    file.and_then(|file| rounded_cover(&file, size))
        .unwrap_or_else(|| tray_icon(size))
}

fn rounded_cover(file: &Path, size: usize) -> Option<Vec<u8>> {
    let side = u32::try_from(size).ok()?;
    // Read by its content: covers are all saved as `.jpg`, and radio
    // logos are often PNG.
    let image = image::ImageReader::open(file)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let mut pixels = image
        .resize_to_fill(side, side, image::imageops::FilterType::Triangle)
        .to_rgba8()
        .into_raw();
    let radius = size as f32 * 0.2;
    for y in 0..size {
        for x in 0..size {
            // Distance into the nearest corner's circle, for soft edges.
            let dx = (radius - x as f32 - 0.5).max(x as f32 + 0.5 - (size as f32 - radius));
            let dy = (radius - y as f32 - 0.5).max(y as f32 + 0.5 - (size as f32 - radius));
            if dx > 0.0 && dy > 0.0 {
                let outside = (dx.hypot(dy) - radius + 0.5).clamp(0.0, 1.0);
                let alpha = &mut pixels[(y * size + x) * 4 + 3];
                *alpha = (f32::from(*alpha) * (1.0 - outside)) as u8;
            }
        }
    }
    Some(pixels)
}

/// The menu-bar glyph: four bars of a level meter, black on transparent
/// so macOS draws it to match the bar.
fn tray_icon(size: usize) -> Vec<u8> {
    let mut pixels = vec![0u8; size * size * 4];
    let s = size as f32;
    let bar = s * 0.13;
    let gap = s * 0.09;
    let heights = [0.38, 0.78, 0.56, 0.3];
    let total = 4.0 * bar + 3.0 * gap;
    let left = (s - total) / 2.0;
    for (index, height) in heights.iter().enumerate() {
        let x0 = left + index as f32 * (bar + gap);
        let h = s * height;
        let y0 = (s - h) / 2.0;
        for y in 0..size {
            for x in 0..size {
                // Coverage of the pixel by the bar, for soft edges.
                let cover_x = ((x as f32 + 1.0).min(x0 + bar) - (x as f32).max(x0)).clamp(0.0, 1.0);
                let cover_y = ((y as f32 + 1.0).min(y0 + h) - (y as f32).max(y0)).clamp(0.0, 1.0);
                let alpha = (cover_x * cover_y * 255.0) as u8;
                let offset = (y * size + x) * 4 + 3;
                pixels[offset] = pixels[offset].max(alpha);
            }
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::rounded_cover;

    #[test]
    fn a_cover_in_the_menu_bar_has_round_corners() {
        let file = std::env::temp_dir().join("ondes-test-cover.png");
        image::RgbaImage::from_pixel(100, 100, image::Rgba([200, 30, 30, 255]))
            .save(&file)
            .unwrap();
        let pixels = rounded_cover(&file, 36).unwrap();
        let alpha = |x: usize, y: usize| pixels[(y * 36 + x) * 4 + 3];
        assert_eq!(pixels.len(), 36 * 36 * 4);
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(35, 35), 0);
        assert_eq!(alpha(18, 18), 255);
        assert_eq!(alpha(18, 0), 255);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_png_logo_saved_as_jpg_still_shows() {
        let file = std::env::temp_dir().join("ondes-test-logo.jpg");
        image::RgbaImage::from_pixel(145, 145, image::Rgba([10, 120, 200, 255]))
            .save_with_format(&file, image::ImageFormat::Png)
            .unwrap();
        assert!(rounded_cover(&file, 36).is_some());
        let _ = std::fs::remove_file(file);
    }
}
