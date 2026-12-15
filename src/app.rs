//! The window: the house on the left, the selected group in the middle,
//! its queue, favourites and settings on the right.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align, Color32, Layout, RichText, Sense, Stroke, Ui, Vec2, pos2, vec2};
use fastframe_fonts::Weight;
use fastframe_ui::{Button, ButtonRole, Label, Rounded, Slider, TextRole, TypeStyle, tokens};

use crate::Args;
use crate::actions::Playable;
use crate::catalog;
use crate::desktop::{Action, Desktop};
use crate::engine::{Command, Engine, Group, Model, Playback, Repeat, Room, Source, Status};
use crate::explore::Explore;
use crate::i18n::{Lang, l, lang};
use crate::icons::Icon;
use crate::journal::Journal;
use crate::library::{Ask, Library, Shelf};
use crate::smapi::{Entry, Kind};
use crate::sonos::Item;
use crate::widgets::{Act, Levels, art, clock, icon_button, keys, mode_button, spinner};
use crate::{explore, journal, launcher, mini, panel, services};

/// Where the panel's state is kept between launches.
const PANEL_OPEN: &str = "ondes-panneau-ouvert";
/// Where the chosen appearance is kept between launches.
const APPEARANCE: &str = "ondes-apparence";
/// The interface's language: the Mac's, French or English (`i18n::Choice`).
const LANGUAGE: &str = "ondes-langue";
/// How many days the history keeps, 0 for all of it.
const KEEP_HISTORY: &str = "ondes-historique-jours";
/// Whether the mini player was open, kept between launches.
const MINI: &str = "ondes-mini-lecteur";
/// Whether the menu-bar item shows the cover of what plays.
const MENU_COVER: &str = "ondes-pochette-barre";
/// Whether the playing view takes its colours from the cover.
const COVER_TINT: &str = "ondes-teinte-pochette";
/// Whether Ondes reads streams' first bytes to tell their quality.
const READ_QUALITY: &str = "ondes-analyse-qualite";
/// Whether the volume goes down over a sleep timer's last minutes.
const FADE_ON_SLEEP: &str = "ondes-fondu-veille";
/// Whether the keyboard's volume keys go to the group on screen.
#[cfg(target_os = "macos")]
const VOLUME_KEYS: &str = "ondes-touches-volume";
const SHARE_HISTORY: &str = "ondes-historique-icloud";
/// A room's row in the list, and the space above a group's first one.
const GROUP_ROW: f32 = 30.0;
const GROUP_TOP: f32 = 4.0;

/// The favourites, the playlists and the history, as last read.
type ReadFrom = (
    Arc<Vec<Item>>,
    Arc<Vec<Item>>,
    Arc<Vec<crate::history::Entry>>,
);

/// A track's entry asked of its service.
pub enum Lookup {
    Found(Box<(u32, Entry)>),
    /// Asked, not answered yet.
    Waiting,
    /// The service cannot say: not signed in, or no such address.
    Never,
}

impl Lookup {
    pub fn found(self) -> Option<(u32, Entry)> {
        match self {
            Self::Found(track) => Some(*track),
            _ => None,
        }
    }
}

/// What the middle of the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Playing,
    Explore,
    History,
    Services,
    Settings,
}

pub struct App {
    pub engine: Engine,
    pub model: Model,
    /// The music services' side, and what it showed on this frame.
    pub library: Library,
    pub shelf: Shelf,
    pub logos: crate::logos::Logos,
    /// The services last named to the library.
    named_services: Option<Vec<u32>>,
    /// The household's account on each service, read again only when the
    /// favourites or the playlists change.
    pub accounts: Arc<HashMap<u32, catalog::Account>>,
    /// The favourites, playlists and history the two above were read from.
    read_from: Option<ReadFrom>,
    /// The playing track last asked of its service, for its artist and
    /// album.
    asked_track: Option<crate::library::Place>,
    /// Tracks and streams whose make was asked for, and when.
    asked_quality: HashMap<String, Instant>,
    /// An artist or an album asked for, waiting for its service.
    pub opening: Option<crate::actions::Opening>,
    /// A short word on what a click did ("Lien copié"), and since when.
    pub notice: Option<(String, Instant)>,
    pub view: View,
    /// The view drawn last frame, to notice when Explore is arrived at.
    drawn_view: Option<View>,
    pub explore: Explore,
    pub journal: Journal,
    pub launcher_open: bool,
    pub launcher_query: String,
    pub mini_open: bool,
    /// The main window was closed: the app goes on in the menu bar, the
    /// Dock and the mini player.
    window_hidden: bool,
    /// Quitting was asked for: closing the window ends the app.
    quitting: bool,
    /// The group shown, by its coordinator's UUID.
    pub selected: Option<String>,
    pub tab: usize,
    /// Whether the queue, favourites and settings panel shows; kept
    /// between launches.
    panel_open: bool,
    /// The room whose sound settings are open.
    pub sound_room: Option<String>,
    /// Which kind of the room's sound settings is unfolded.
    pub sound_fold: Option<crate::panel::Fold>,
    pub levels: Levels,
    /// When each room's sound settings were last asked for.
    pub audio_asked: HashMap<String, Instant>,
    seek: Option<f32>,
    /// The centre's slider grid, measured each frame.
    grid: Grid,
    /// The transport row's width on the last frame, to centre it.
    transport_width: f32,
    /// The playing view's cover tint, for the last cover it was read from.
    tint: Option<CoverTint>,
    /// The queue row last scrolled to: (group, track).
    pub queue_scrolled: Option<(String, String)>,
    /// The name being typed to save the queue as a playlist, while asked.
    pub queue_name: Option<String>,
    /// The room being renamed and the name typed, while asked.
    pub room_name: Option<(String, String)>,
    /// Whether that name is typed in the list's right-click menu.
    pub rename_in_menu: bool,
    /// The rooms the list's right-click menu offers to rename.
    menu_rooms: Vec<String>,
    /// The frame a rename menu was last drawn on.
    menu_frame: u64,
    /// The saved scenes, and the name being typed for a new one.
    pub scenes: Vec<crate::scenes::Scene>,
    pub scene_name: Option<String>,
    desktop: Option<Desktop>,
    /// The volume keys, taken while switched on.
    #[cfg(target_os = "macos")]
    volume_keys: Option<crate::volume_keys::VolumeKeys>,
    /// What the last volume key set, for the bubble.
    pub volume_shown: Option<crate::volume_bubble::Shown>,
    args: Args,
    ready_at: Option<Instant>,
    shot_requested: bool,
}

fn service_setup(model: &Model) -> Option<(&str, Vec<u32>)> {
    let room = model.rooms().find(|r| !r.ip.is_empty())?;
    let mut services: Vec<u32> = model
        .favorites
        .iter()
        .chain(model.playlists.iter())
        .map(|item| item.uri.as_str())
        .chain(model.history.iter().map(|e| e.uri.as_str()))
        .filter_map(catalog::service_id)
        .collect();
    if services.is_empty() && !model.library_read {
        return None;
    }
    services.sort_unstable();
    services.dedup();
    Some((&room.ip, services))
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, args: Args) -> Self {
        let ctx = &cc.egui_ctx;
        let mut fonts = fastframe_fonts::FontSetup::default()
            .monospace(fastframe_fonts::Monospace::System)
            .definitions();
        let rendering = fastframe_text::detect();
        rendering.apply_to(&mut fonts);
        ctx.set_fonts(fonts);
        egui_extras::install_image_loaders(ctx);
        fastframe_icons::install::<Icon>(ctx);
        fastframe_emoji::EmojiSetup::default().install();
        ctx.add_plugin(fastframe_emoji::EmojiPlugin::default());
        std::thread::spawn(fastframe_emoji::warm_up);

        let theme = fastframe_ui::Theme::from_json(include_str!("../assets/ondes-theme.json"))
            .expect("the bundled theme parses");
        fastframe_ui::set_look(
            ctx,
            fastframe_ui::Look::fastframe()
                .with_theme(theme)
                .egui_visuals(true),
        );
        ctx.all_styles_mut(|style| rendering.apply_to_visuals(&mut style.visuals));
        // `--dark` and `--light` win over the choice made in the settings.
        let appearance = match args.dark {
            Some(true) => Some(egui::ThemePreference::Dark),
            Some(false) => Some(egui::ThemePreference::Light),
            None => ctx.data_mut(|d| d.get_persisted(egui::Id::unique(APPEARANCE))),
        };
        if let Some(appearance) = appearance {
            ctx.set_theme(appearance);
        }
        // `--lang` wins over the settings too.
        crate::i18n::set(args.lang.unwrap_or_else(|| Self::language(ctx).resolve()));

        let view = match args.view.as_deref() {
            Some("explorer") => View::Explore,
            Some("historique") => View::History,
            Some("services") => View::Services,
            Some("reglages") => View::Settings,
            _ => View::Playing,
        };
        let mut explore = Explore::default();
        if let Some(term) = &args.search {
            explore.look_up(term);
        }
        if let Some(folder) = &args.open {
            explore.open_from(folder);
        }
        let mini_open = args.mini
            || args.screenshot.is_none()
                && ctx
                    .data_mut(|d| d.get_persisted(egui::Id::unique(MINI)))
                    .unwrap_or(false);
        Self {
            engine: {
                let engine = if args.demo {
                    Engine::demo(ctx.clone(), crate::demo::model())
                } else {
                    Engine::start(ctx.clone())
                };
                engine.send(Command::KeepHistory(Self::history_days(ctx)));
                engine.send(Command::FadeOnSleep(Self::fade_on_sleep(ctx)));
                engine.send(Command::ShareHistory(Self::share_history(ctx)));
                engine
            },
            model: Model::default(),
            library: if args.demo {
                Library::idle()
            } else {
                Library::start(ctx.clone())
            },
            shelf: Shelf::default(),
            logos: crate::logos::Logos::new(ctx.clone()),
            named_services: None,
            accounts: Arc::default(),
            read_from: None,
            asked_track: None,
            asked_quality: HashMap::new(),
            opening: None,
            notice: None,
            view,
            drawn_view: None,
            explore,
            journal: Journal {
                stats: args.stats,
                ..Journal::default()
            },
            launcher_open: args.launcher,
            launcher_query: String::new(),
            mini_open,
            window_hidden: false,
            quitting: false,
            selected: None,
            tab: args.tab.unwrap_or(0),
            // Asking for a tab of the panel opens it.
            panel_open: args.tab.is_some()
                || ctx
                    .data_mut(|d| d.get_persisted(egui::Id::unique(PANEL_OPEN)))
                    .unwrap_or(true),
            sound_room: None,
            sound_fold: Some(crate::panel::Fold::Eq),
            levels: Levels::default(),
            audio_asked: HashMap::new(),
            seek: None,
            grid: Grid::default(),
            transport_width: 0.0,
            tint: None,
            queue_scrolled: None,
            queue_name: None,
            room_name: None,
            rename_in_menu: false,
            menu_rooms: Vec::new(),
            menu_frame: 0,
            scenes: crate::scenes::load(),
            scene_name: None,
            // Screenshots and the demo leave the menu bar and the media
            // keys to the running app.
            desktop: (args.screenshot.is_none() && !args.demo).then(|| Desktop::start(ctx)),
            #[cfg(target_os = "macos")]
            volume_keys: (args.screenshot.is_none() && Self::volume_keys_on(ctx))
                .then(|| crate::volume_keys::VolumeKeys::start(ctx.clone())),
            volume_shown: None,
            args,
            ready_at: None,
            shot_requested: false,
        }
    }

    pub fn group(&self) -> Option<&Group> {
        self.selected.as_deref().and_then(|id| self.model.group(id))
    }

    pub fn select(&mut self, id: String) {
        if self.selected.as_deref() != Some(id.as_str()) {
            self.focus(id);
        }
    }

    fn focus(&mut self, id: String) {
        self.engine.send(Command::Focus(id.clone()));
        self.sound_room = None;
        self.seek = None;
        self.selected = Some(id);
    }

    /// Keeps a valid selection: the room asked for on the command line,
    /// else what was shown before (the group may have a new coordinator),
    /// else the first group playing, else the first group.
    fn keep_selection(&mut self) {
        if self.model.groups.is_empty() {
            return;
        }
        if let Some(id) = &self.selected {
            if self.model.group(id).is_some() {
                return;
            }
            let moved = self
                .model
                .groups
                .iter()
                .find(|g| g.rooms.iter().any(|r| &r.uuid == id))
                .map(|g| g.id.clone());
            if let Some(moved) = moved {
                self.focus(moved);
                return;
            }
        }
        let wanted = self.args.room.as_deref().and_then(|name| {
            self.model
                .groups
                .iter()
                .find(|g| g.rooms.iter().any(|r| r.name == name))
        });
        let id = wanted
            .or_else(|| {
                self.model
                    .groups
                    .iter()
                    .find(|g| g.playback == Playback::Playing)
            })
            .unwrap_or(&self.model.groups[0])
            .id
            .clone();
        self.focus(id);
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        // These work while typing too.
        let pressed = |modifiers, key| {
            ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(modifiers, key)))
        };
        let views = [
            (Key::Num1, View::Playing),
            (Key::Num2, View::Explore),
            (Key::Num3, View::History),
            (Key::Num4, View::Services),
            (Key::Num5, View::Settings),
        ];
        for (key, view) in views {
            if pressed(Modifiers::COMMAND, key) {
                self.view = view;
            }
        }
        if pressed(Modifiers::COMMAND, Key::F) {
            self.view = View::Explore;
            self.explore.focus = true;
        }
        if pressed(Modifiers::COMMAND | Modifiers::ALT, Key::M) {
            self.toggle_mini(ctx);
        }
        if pressed(Modifiers::COMMAND, Key::W) {
            self.hide_window(ctx);
        }
        if ctx.egui_wants_keyboard_input() || self.launcher_open {
            return;
        }
        let panel =
            ctx.input(|i| i.modifiers.command && i.modifiers.alt && i.key_pressed(egui::Key::S));
        if panel {
            self.toggle_panel(ctx);
        }
        let Some(group) = self.group().cloned() else {
            return;
        };
        let (space, left, right, up, down) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Space),
                i.modifiers.command && i.key_pressed(egui::Key::ArrowLeft),
                i.modifiers.command && i.key_pressed(egui::Key::ArrowRight),
                i.modifiers.command && i.key_pressed(egui::Key::ArrowUp),
                i.modifiers.command && i.key_pressed(egui::Key::ArrowDown),
            )
        });
        if space {
            self.toggle(&group);
        }
        if left {
            self.engine.send(Command::Previous(group.id.clone()));
        }
        if right {
            self.engine.send(Command::Next(group.id.clone()));
        }
        if up || down {
            // From the level last set, so quick presses add up before the
            // player reports back.
            let step = if up { 2.0 } else { -2.0 };
            let volume = (self.group_level(&group).trunc() + step).clamp(0.0, 100.0);
            self.set_group_level(&group.id, volume);
        }
    }

    /// How long the history keeps what played, as last chosen.
    pub fn history_days(ctx: &egui::Context) -> Option<u32> {
        ctx.data_mut(|d| d.get_persisted::<u32>(egui::Id::unique(KEEP_HISTORY)))
            .filter(|days| *days > 0)
    }

    pub fn set_history_days(&mut self, ctx: &egui::Context, days: Option<u32>) {
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique(KEEP_HISTORY), days.unwrap_or(0)));
        self.engine.send(Command::KeepHistory(days));
    }

    /// Follows the system, or stays light or dark, from now and on the
    /// next launches.
    pub fn set_appearance(&mut self, ctx: &egui::Context, appearance: egui::ThemePreference) {
        ctx.set_theme(appearance);
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique(APPEARANCE), appearance));
    }

    pub fn language(ctx: &egui::Context) -> crate::i18n::Choice {
        let code = ctx.data_mut(|d| d.get_persisted::<u8>(egui::Id::unique(LANGUAGE)));
        crate::i18n::Choice::from_code(code.unwrap_or(0))
    }

    pub fn set_language(ctx: &egui::Context, choice: crate::i18n::Choice) {
        crate::i18n::set(choice.resolve());
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique(LANGUAGE), choice.code()));
    }

    /// A switch of the app's settings, on unless turned off.
    pub fn setting(ctx: &egui::Context, key: &str) -> bool {
        ctx.data_mut(|d| d.get_persisted::<bool>(egui::Id::unique(key)))
            .unwrap_or(true)
    }

    pub fn set_setting(ctx: &egui::Context, key: &str, on: bool) {
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique(key), on));
    }

    pub fn menu_cover(ctx: &egui::Context) -> bool {
        Self::setting(ctx, MENU_COVER)
    }

    pub fn set_menu_cover(ctx: &egui::Context, on: bool) {
        Self::set_setting(ctx, MENU_COVER, on);
    }

    /// Off until asked.
    pub fn cover_tint(ctx: &egui::Context) -> bool {
        ctx.data_mut(|d| d.get_persisted::<bool>(egui::Id::unique(COVER_TINT)))
            .unwrap_or(false)
    }

    pub fn set_cover_tint(ctx: &egui::Context, on: bool) {
        Self::set_setting(ctx, COVER_TINT, on);
    }

    /// Off until asked: it needs a permission macOS asks for.
    #[cfg(target_os = "macos")]
    pub fn volume_keys_on(ctx: &egui::Context) -> bool {
        ctx.data_mut(|d| d.get_persisted::<bool>(egui::Id::unique(VOLUME_KEYS)))
            .unwrap_or(false)
    }

    #[cfg(target_os = "macos")]
    pub fn set_volume_keys(&mut self, ctx: &egui::Context, on: bool) {
        Self::set_setting(ctx, VOLUME_KEYS, on);
        self.volume_keys = on.then(|| crate::volume_keys::VolumeKeys::start(ctx.clone()));
    }

    /// Whether macOS lets Ondes take the volume keys, while switched on.
    #[cfg(target_os = "macos")]
    pub fn volume_keys_status(&self) -> Option<crate::volume_keys::Status> {
        self.volume_keys.as_ref().map(|keys| keys.status())
    }

    pub fn fade_on_sleep(ctx: &egui::Context) -> bool {
        Self::setting(ctx, FADE_ON_SLEEP)
    }

    pub fn set_fade_on_sleep(&mut self, ctx: &egui::Context, on: bool) {
        Self::set_setting(ctx, FADE_ON_SLEEP, on);
        self.engine.send(Command::FadeOnSleep(on));
    }

    /// Off until asked: it writes to iCloud Drive.
    pub fn share_history(ctx: &egui::Context) -> bool {
        ctx.data_mut(|d| d.get_persisted::<bool>(egui::Id::unique(SHARE_HISTORY)))
            .unwrap_or(false)
    }

    #[cfg(target_os = "macos")]
    pub fn set_share_history(&mut self, ctx: &egui::Context, on: bool) {
        Self::set_setting(ctx, SHARE_HISTORY, on);
        self.engine.send(Command::ShareHistory(on));
    }

    pub fn read_quality(ctx: &egui::Context) -> bool {
        Self::setting(ctx, READ_QUALITY)
    }

    pub fn set_read_quality(ctx: &egui::Context, on: bool) {
        Self::set_setting(ctx, READ_QUALITY, on);
    }

    pub fn toggle_mini(&mut self, ctx: &egui::Context) {
        self.set_mini(ctx, !self.mini_open);
    }

    pub fn set_mini(&mut self, ctx: &egui::Context, open: bool) {
        self.mini_open = open;
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique(MINI), open));
        // With the main window hidden, a pass is what draws it.
        ctx.request_repaint();
    }

    /// Hides the main window; ⌘Q or the menu bar's "Quitter" ends the app.
    /// Linux has no menu-bar item to bring it back: the app ends there.
    pub fn hide_window(&mut self, ctx: &egui::Context) {
        if !cfg!(target_os = "macos") {
            self.quit(ctx);
            return;
        }
        self.window_hidden = true;
        ctx.send_viewport_cmd_to(
            egui::ViewportId::ROOT,
            egui::ViewportCommand::Visible(false),
        );
    }

    /// Ends the app, whatever its windows show.
    fn quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
    }

    /// Brings the main window back, from the mini player or the menu bar.
    pub fn show_window(&mut self, ctx: &egui::Context) {
        self.window_hidden = false;
        for command in [
            egui::ViewportCommand::Visible(true),
            egui::ViewportCommand::Minimized(false),
            egui::ViewportCommand::Focus,
        ] {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, command);
        }
    }

    /// Shows the queue in the side panel, after something went into it.
    pub fn show_queue(&mut self) {
        if self.panel_open {
            self.tab = 0;
        }
    }

    /// Sets the house to a scene and shows its group.
    pub fn apply_scene(&mut self, index: usize) {
        let Some(scene) = self.scenes.get(index) else {
            return;
        };
        if !self.model.live() {
            self.notice = Some((
                l("Enceintes injoignables", "Speakers unreachable").into(),
                Instant::now(),
            ));
            return;
        }
        let Some((lead, commands)) = scene.commands(&self.model.groups) else {
            return;
        };
        for command in commands {
            self.engine.send(command);
        }
        self.select(lead);
        self.view = View::Playing;
    }

    /// Keeps the group on screen as a scene under `name`, in place of a
    /// scene of that name.
    pub fn save_scene(&mut self, name: &str) {
        let Some(group) = self.group() else {
            return;
        };
        let scene = crate::scenes::Scene::of(name, group);
        self.scenes.retain(|s| s.name != scene.name);
        self.scenes.push(scene);
        crate::scenes::save(&self.scenes);
    }

    pub fn remove_scene(&mut self, index: usize) {
        if index < self.scenes.len() {
            self.scenes.remove(index);
            crate::scenes::save(&self.scenes);
        }
    }

    /// Plays or queues an item in the group on screen.
    pub fn act(&mut self, item: Item, act: Act) {
        let Some(group) = self.selected.clone() else {
            return;
        };
        if !self.model.live() {
            self.notice = Some((
                l("Enceintes injoignables", "Speakers unreachable").into(),
                Instant::now(),
            ));
            return;
        }
        let command = match act {
            Act::Play => Command::PlayItem(group, item),
            Act::PlayNext => Command::Enqueue(group, item, true),
            Act::AddToQueue => Command::Enqueue(group, item, false),
            Act::LookUp | Act::Remove => return,
        };
        if act != Act::Play {
            self.show_queue();
        }
        self.engine.send(command);
    }

    /// The word on what a click did, for two seconds at the bottom of
    /// the window.
    fn show_notice(&mut self, ctx: &egui::Context) {
        let Some((text, at)) = &self.notice else {
            return;
        };
        if at.elapsed() > Duration::from_secs(2) {
            self.notice = None;
            return;
        }
        let theme = tokens(ctx);
        let text = text.clone();
        egui::Area::new(egui::Id::unique("avis"))
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -28.0))
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme.foreground)
                    .corner_radius(8.0)
                    .inner_margin(egui::Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.add(
                            Label::new(text)
                                .font(TextRole::Subheadline)
                                .color(theme.background),
                        );
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    /// Says the players are out of reach, and what still works.
    fn offline_banner(&mut self, ui: &mut Ui) {
        let Some(since) = self.model.offline else {
            return;
        };
        // Before the house was ever seen, the sidebar says so instead.
        if self.model.groups.is_empty() {
            return;
        }
        let theme = tokens(ui.ctx());
        let minutes = since.elapsed().as_secs() / 60;
        let title = match minutes {
            0 => l("Enceintes injoignables", "Speakers unreachable").to_string(),
            n => match lang() {
                Lang::Fr => format!("Enceintes injoignables depuis {n} min"),
                Lang::En => format!("Speakers unreachable for {n} min"),
            },
        };
        let hint = match self.view {
            View::Explore | View::History => l(
                "Wi-Fi coupé ou autre réseau ? La lecture attend les enceintes ; la recherche et l'historique restent ouverts.",
                "Wi-Fi off or another network? Playback waits for the speakers. Search and history stay open.",
            ),
            _ => l(
                "Wi-Fi coupé ou autre réseau ? Ce qui s'affiche date d'avant la coupure ; tout revient dès qu'elles répondent.",
                "Wi-Fi off or another network? What shows dates from before the drop. It comes back as soon as the speakers respond.",
            ),
        };
        egui::Frame::new()
            .fill(theme.muted)
            .corner_radius(10.0)
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.add(Icon::Offline.image(theme.danger.background, 16.0));
                    // The text wraps short of the button.
                    let text = (ui.available_width() - 120.0).max(120.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(text);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(
                            Label::new(title)
                                .font(TextRole::Body)
                                .color(theme.foreground),
                        );
                        ui.add(
                            Label::new(hint)
                                .font(TextRole::Subheadline)
                                .color(theme.muted_foreground),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(Button::new(l("Réessayer", "Try again")).small())
                            .clicked()
                        {
                            self.engine.send(Command::Refresh);
                        }
                    });
                });
            });
        ui.add_space(20.0);
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }

    /// Tries the services again after they could not be read.
    pub fn retry_services(&mut self) {
        self.named_services = None;
    }

    /// Reads the accounts and the services again when the favourites,
    /// the playlists or the history changed.
    fn read_model(&mut self) {
        let now = (
            Arc::clone(&self.model.favorites),
            Arc::clone(&self.model.playlists),
            Arc::clone(&self.model.history),
        );
        let same = self.read_from.as_ref().is_some_and(|(f, p, h)| {
            Arc::ptr_eq(f, &now.0) && Arc::ptr_eq(p, &now.1) && Arc::ptr_eq(h, &now.2)
        });
        if !same || self.named_services.is_none() {
            self.accounts = Arc::new(catalog::accounts(now.0.iter().chain(now.1.iter())));
            self.read_from = Some(now);
            if let Some((ip, services)) = service_setup(&self.model)
                && self.named_services.as_ref() != Some(&services)
            {
                self.named_services = Some(services.clone());
                self.library.ask(Ask::Setup {
                    ip: ip.to_owned(),
                    services,
                });
            }
        }
    }

    fn toggle_panel(&mut self, ctx: &egui::Context) {
        self.panel_open = !self.panel_open;
        let open = self.panel_open;
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique(PANEL_OPEN), open));
    }

    /// The group's volume as last set here, else as the player reports it.
    pub fn group_level(&self, group: &Group) -> f32 {
        self.levels
            .get(&format!("g:{}", group.id), group.volume as f32)
    }

    pub fn set_group_level(&mut self, id: &str, value: f32) {
        self.levels.set(&format!("g:{id}"), value);
        self.engine
            .send(Command::GroupVolume(id.to_string(), value.round() as u8));
    }

    fn room_level(&self, room: &Room) -> f32 {
        self.levels
            .get(&format!("r:{}", room.uuid), room.volume as f32)
    }

    fn set_room_level(&mut self, id: &str, value: f32) {
        self.levels.set(&format!("r:{id}"), value);
        self.engine
            .send(Command::Volume(id.to_string(), value.round() as u8));
    }

    /// The round play/pause button, which toggles the group. `tips` are
    /// the tooltips while it sounds and while it does not.
    pub fn play_button(
        &self,
        ui: &mut Ui,
        group: &Group,
        size: f32,
        icon_size: f32,
        tips: Option<(&str, &str)>,
        fill: Color32,
    ) {
        let playing = group.playback.sounds();
        let icon = if playing { Icon::Pause } else { Icon::Play };
        let theme = tokens(ui.ctx());
        let color = theme.primary.foreground;
        let mut play = Button::icon_only(icon.image(color, icon_size))
            .role(ButtonRole::Primary)
            .rounded(Rounded::Full)
            .height(size)
            .icon_size(icon_size)
            .disabled(group.now.source == Source::Nothing && !playing);
        // A colour from the cover replaces the app's own.
        if fill != theme.primary.background {
            play = play.colors(fastframe_ui::ButtonColors {
                background: fill,
                foreground: color,
                hover_background: fill.lerp_to_gamma(Color32::BLACK, 0.12),
                hover_foreground: color,
            });
        }
        if let Some((pause, resume)) = tips {
            play = play.tooltip(if playing { pause } else { resume });
        }
        if ui.add(play).clicked() {
            self.toggle(group);
        }
    }

    pub fn toggle(&self, group: &Group) {
        self.engine.send(group.toggle_command());
    }

    fn desktop(&mut self, ctx: &egui::Context) {
        let group = self.group().cloned();
        let cover = self
            .model
            .cover
            .as_ref()
            .filter(|(url, _)| {
                group
                    .as_ref()
                    .is_some_and(|g| g.now.art.as_ref() == Some(url))
            })
            .filter(|_| Self::menu_cover(ctx))
            .map(|(_, file)| file.clone());
        let Some(desktop) = &mut self.desktop else {
            return;
        };
        for action in desktop.frame(group.as_ref(), cover.as_deref()) {
            match action {
                Action::Send(command) => self.engine.send(*command),
                Action::PauseAll => self.pause_all(),
                Action::ShowWindow => self.show_window(ctx),
                Action::ToggleMini => self.toggle_mini(ctx),
                Action::Quit => self.quit(ctx),
            }
        }
        #[cfg(target_os = "macos")]
        self.volume_keys();
    }

    /// The volume keys on the group on screen while it plays; the Mac's
    /// own volume else.
    #[cfg(target_os = "macos")]
    fn volume_keys(&mut self) {
        use crate::volume_keys::{Key, next_volume};
        let Some(keys) = &self.volume_keys else {
            return;
        };
        let group = self.group().filter(|g| g.playback.sounds()).cloned();
        keys.take(group.is_some());
        let presses = keys.presses();
        let Some(group) = group.filter(|_| !presses.is_empty()) else {
            return;
        };
        let (mut volume, mut muted) = (group.volume, group.muted());
        for press in presses {
            if press.key == Key::Mute || (muted && press.key == Key::Up) {
                // Louder brings the sound back, as on the Mac.
                muted = !muted;
                self.engine
                    .send(Command::GroupMute(group.id.clone(), muted));
                if press.key == Key::Mute {
                    continue;
                }
            }
            let next = next_volume(volume, press);
            if next != volume {
                volume = next;
                self.engine
                    .send(Command::GroupVolume(group.id.clone(), volume));
            }
        }
        self.volume_shown = Some(crate::volume_bubble::Shown {
            at: Instant::now(),
            group: group.name(),
            volume,
            muted,
        });
    }

    /// What the group's stream is made of: what its player says, else
    /// what its first bytes said.
    pub fn quality(&self, group: &Group) -> Option<crate::quality::Quality> {
        let now = &group.now;
        if now.source == Source::Tv {
            return group.tv_format.clone();
        }
        now.quality
            .clone()
            .or_else(|| self.shelf.qualities.get(&now.uri).cloned().flatten())
    }

    /// Asks once what the group's stream is made of, when its player
    /// does not say: a radio's own stream, or a service's file. Again
    /// after a while when no answer came (services not read yet).
    fn ask_quality(&mut self, ctx: &egui::Context) {
        if !Self::read_quality(ctx) {
            return;
        }
        let Some(group) = self.group() else {
            return;
        };
        let now = &group.now;
        let key = now.uri.clone();
        // Only while it plays: a stopped radio may hold an advert's file.
        if !group.playback.sounds()
            || now.quality.is_some()
            || key.is_empty()
            || self.shelf.qualities.contains_key(&key)
            || self
                .asked_quality
                .get(&key)
                .is_some_and(|at| at.elapsed() < Duration::from_secs(20))
        {
            return;
        }
        let probe = match now.source {
            Source::Radio => crate::quality::stream_url(&key).map(crate::library::Probe::Stream),
            // Files a service hands out (Qobuz…), not Spotify's sessions.
            Source::Queue if key.starts_with("x-sonos-http:") => catalog::track_id(&key)
                .map(|(service, id)| crate::library::Probe::Track(service, id)),
            _ => None,
        };
        if let Some(probe) = probe {
            self.asked_quality.insert(key.clone(), Instant::now());
            self.library.ask(Ask::Quality { key, probe });
        }
    }

    pub fn pause_all(&self) {
        for group in &self.model.groups {
            if group.playback.sounds() {
                self.engine.send(Command::Pause(group.id.clone()));
            }
        }
    }

    /// For design reviews: a picture of the window, a few seconds after
    /// the rooms are in, then quit.
    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.args.screenshot.clone() else {
            return;
        };
        if self.model.status != Status::Ready {
            ctx.request_repaint_after(Duration::from_millis(200));
            return;
        }
        let ready = *self.ready_at.get_or_insert_with(Instant::now);
        if ready.elapsed() < Duration::from_secs(self.args.wait.unwrap_or(5)) {
            ctx.request_repaint_after(Duration::from_millis(200));
            return;
        }
        if self.shot_requested {
            return;
        }
        self.shot_requested = true;
        let close = ctx.clone();
        // The mini player's picture is its card, at the window's top left.
        let crop = self
            .args
            .mini
            .then(|| mini::SIZE.map(|side| (side * ctx.pixels_per_point()).round() as usize));
        ctx.request_screenshot(move |image| {
            let image = match crop {
                Some([width, height]) => {
                    std::sync::Arc::new(image.region_by_pixels([0, 0], [width, height]))
                }
                None => image,
            };
            let [width, height] = image.resolution();
            let mut bytes = Vec::with_capacity(width * height * 4);
            for pixel in image.pixels() {
                bytes.extend_from_slice(&pixel.to_srgba_unmultiplied());
            }
            if let Some(buffer) = image::RgbaImage::from_raw(width as u32, height as u32, bytes)
                && let Err(error) = buffer.save(&path)
            {
                log::error!("capture : {error}");
            }
            close.send_viewport_cmd(egui::ViewportCommand::Close);
        });
    }
}

impl eframe::App for App {
    /// A screenshot shows the window as it rests: the pointer, wherever it
    /// sits on the screen, hovers nothing.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if self.args.screenshot.is_some() {
            raw_input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::PointerMoved(_)
                        | egui::Event::PointerButton { .. }
                        | egui::Event::MouseWheel { .. }
                )
            });
        }
    }

    /// What goes on with the main window hidden too: the menu bar, the
    /// Dock, the media keys, the mini player, closing the window.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.model = self.engine.snapshot();
        self.model.preview();
        self.keep_selection();
        // Closing the window hides it; the app ends with ⌘Q or "Quitter".
        if ctx.input(|i| i.viewport().close_requested())
            && cfg!(target_os = "macos")
            && !self.quitting
            && self.args.screenshot.is_none()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_window(ctx);
        }
        self.desktop(ctx);
        // The mini player and the volume bubble are drawn from the main
        // window's pass, which a hidden window does not run unless asked.
        if self.mini_open || self.volume_shown.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        crate::volume_bubble::show(self, &ctx);
        if self.mini_open || self.volume_shown.is_some() {
            #[cfg(target_os = "macos")]
            crate::desktop::keep_buttonless();
        }
        if self.window_hidden {
            mini::show(self, &ctx);
            return;
        }
        let shelf = self.library.snapshot();
        for service in &self.shelf.services {
            let id = service.id;
            if self.shelf.session(id) != shelf.session(id) {
                self.explore.forget_service(id);
                if self.asked_track.as_ref().is_some_and(|p| p.0 == id) {
                    self.asked_track = None;
                }
                if self
                    .opening
                    .as_ref()
                    .and_then(|o| catalog::service_id(&o.uri))
                    == Some(id)
                {
                    self.opening = None;
                }
            }
        }
        self.shelf = shelf;
        crate::actions::follow(self);
        // A rename menu closed with a name half typed: forget it.
        if self.rename_in_menu && self.menu_frame + 1 < ctx.cumulative_frame_nr() {
            self.rename_in_menu = false;
            self.room_name = None;
        }
        if self.opening.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.show_notice(&ctx);
        self.ask_quality(&ctx);
        self.read_model();
        self.shortcuts(&ctx);
        self.screenshot(&ctx);
        if self
            .group()
            .is_some_and(|g| g.playback == Playback::Playing)
        {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        // Glow cannot capture a second window: the mini player's picture
        // is drawn in the main one, at its size.
        if self.args.screenshot.is_some() && self.args.mini {
            let card = egui::Rect::from_min_size(ui.max_rect().min, mini::SIZE.into());
            let mut card = ui.new_child(egui::UiBuilder::new().max_rect(card));
            mini::content(self, &mut card);
            return;
        }
        let theme = tokens(&ctx);
        egui::Panel::left("maison")
            .exact_size(268.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(theme.sidebar.background)
                    .stroke(Stroke::NONE),
            )
            .show(ui, |ui| self.house(ui));
        if self.panel_open {
            egui::Panel::right("panneau")
                .exact_size(348.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(theme.background))
                .show(ui, |ui| {
                    if !self.model.live() {
                        ui.disable();
                    }
                    panel::show(self, ui);
                });
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let rect = ui.max_rect();
            ui.painter().rect_filled(rect, 0.0, theme.background);
            // Hairlines where the panels meet, quieter than a border.
            for x in [rect.left(), rect.right()] {
                ui.painter()
                    .vline(x, rect.y_range(), Stroke::new(1.0, theme.border));
            }
            // A margin at the bottom keeps the scroll bars off the window's
            // rounded corner.
            let mut content = rect.shrink2(vec2(36.0, 0.0));
            content.max.y -= 16.0;
            let mut ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(content)
                    .layout(Layout::top_down(Align::Min)),
            );
            ui.add_space(44.0);
            self.offline_banner(&mut ui);
            // Arriving at Explore, by any way, gives the search the keyboard.
            if self.view == View::Explore && self.drawn_view != Some(View::Explore) {
                self.explore.focus = true;
            }
            self.drawn_view = Some(self.view);
            match self.view {
                View::Playing => self.center(&mut ui),
                View::Explore => explore::show(self, &mut ui),
                View::History => journal::show(self, &mut ui),
                View::Services => services::show(self, &mut ui),
                View::Settings => crate::settings::show(self, &mut ui),
            }
        });
        launcher::show(self, &ctx);
        mini::show(self, &ctx);
    }

    /// Transparent where nothing is drawn, so the mini player's corners are
    /// round; the main window's panels cover all of it.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}

/// The top of each view: its title, a word on what it shows, and the
/// side panel's button at the right.
pub fn header(app: &mut App, ui: &mut Ui, title: &str, subtitle: &str) {
    let theme = tokens(ui.ctx());
    // The buttons first, from the right: the title and where the sound
    // comes from take what is left, cut short in a narrow window.
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (icon, tip) = if app.panel_open {
                (Icon::PanelClose, l("Masquer le panneau", "Hide panel"))
            } else {
                (Icon::PanelOpen, l("Afficher le panneau", "Show panel"))
            };
            let tip = format!("{tip} ({})", keys("⌥⌘S"));
            if icon_button(ui, icon, &tip, false).clicked() {
                app.toggle_panel(ui.ctx());
            }
            if app.view == View::Playing {
                now_buttons(app, ui);
                transfer_button(app, ui);
            }
            ui.add_space(12.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                // In the playing view, where the sound comes from is a
                // quiet label with its source's icon.
                let source = (app.view == View::Playing)
                    .then(|| app.group().map(|g| source_icon(&g.now.source)))
                    .flatten();
                let ink = theme.foreground.lerp_to_gamma(theme.muted, 0.3);
                let ctx = ui.ctx().clone();
                let width = |text: &str, style: TypeStyle| style.layout(&ctx, text, ink).size().x;
                let title_width = width(title, TypeStyle::new(20.0, Weight::SemiBold));
                let subtitle_width = width(subtitle, TextRole::Subheadline.style(&ctx));
                let icon_width = if source.is_some() { 30.0 } else { 0.0 };
                // Too narrow for both: the title is cut short and the
                // source keeps only its icon.
                let full = title_width + 10.0 + icon_width + 6.0 + subtitle_width;
                let spelled = subtitle.is_empty() || full <= ui.available_width();
                let room = if spelled {
                    full - title_width
                } else {
                    10.0 + icon_width
                };
                ui.scope(|ui| {
                    ui.set_max_width((ui.available_width() - room).max(0.0));
                    ui.add(
                        egui::Label::new(
                            RichText::new(title)
                                .font(Weight::SemiBold.font_id(20.0))
                                .color(theme.foreground),
                        )
                        .truncate(),
                    );
                });
                ui.add_space(10.0);
                match source {
                    Some(icon) if !subtitle.is_empty() => {
                        egui::Frame::new()
                            .fill(theme.muted)
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.add(icon.image(ink, 14.0));
                                if spelled {
                                    ui.add(
                                        Label::new(subtitle).font(TextRole::Subheadline).color(ink),
                                    );
                                }
                            })
                            .response
                            .on_hover_text(subtitle);
                    }
                    _ if spelled && !subtitle.is_empty() => {
                        ui.add(
                            Label::new(subtitle)
                                .font(TextRole::Subheadline)
                                .color(theme.muted_foreground),
                        );
                    }
                    _ => {}
                }
            });
        });
    });
}

/// Moves what plays to another room, which goes on alone, queue and place
/// included. For a queue or a radio: the TV and the inputs stay where
/// they are plugged.
fn transfer_button(app: &mut App, ui: &mut Ui) {
    let Some(group) = app.group().cloned() else {
        return;
    };
    if !matches!(group.now.source, Source::Queue | Source::Radio) {
        return;
    }
    let rooms: Vec<(String, String)> = app
        .model
        .rooms()
        .filter(|r| r.uuid != group.id)
        .map(|r| (r.uuid.clone(), r.name.clone()))
        .collect();
    if rooms.is_empty() {
        return;
    }
    let button = icon_button(
        ui,
        Icon::Speaker,
        l("Continuer dans une autre pièce", "Move to another room"),
        false,
    );
    egui::Popup::menu(&button).show(|ui| {
        ui.set_min_width(200.0);
        ui.add(
            Label::new(l("Continuer dans", "Move to"))
                .font(TextRole::Caption)
                .color(tokens(ui.ctx()).muted_foreground),
        );
        ui.add_space(4.0);
        for (uuid, name) in rooms {
            if ui.button(&name).clicked() {
                let others = group
                    .rooms
                    .iter()
                    .filter(|r| r.uuid != group.id)
                    .map(|r| r.uuid.clone())
                    .collect();
                app.engine
                    .send(Command::Transfer(group.id.clone(), uuid.clone(), others));
                // The screen follows the music.
                app.select(uuid);
                ui.close();
            }
        }
    });
}

/// The heart: keeps what plays among the Sonos favourites, or lets it go.
/// Hidden for the TV and the inputs, which no favourite can hold.
/// The heart and the menu of what plays.
fn now_buttons(app: &mut App, ui: &mut Ui) {
    let Some(group) = app.group().cloned() else {
        return;
    };
    let Some(playable) = app.now_playable(&group) else {
        return;
    };
    // On a radio, the song it airs can be looked for in the services.
    let aired = (group.now.source == Source::Radio && !group.now.subtitle.is_empty())
        .then(|| group.now.subtitle.clone());
    let more = icon_button(ui, Icon::More, l("Plus d'actions", "More actions"), false);
    egui::Popup::menu(&more).show(|ui| {
        if let Some(aired) = &aired {
            ui.set_min_width(220.0);
            let label = l(
                "Chercher ce titre dans les services",
                "Look up this track in services",
            );
            if ui.button(label).clicked() {
                app.look_up_aired(aired);
            }
            ui.separator();
        }
        crate::actions::menu(app, ui, &playable);
    });
    let (icon, tip) = match crate::actions::kept(app, &playable.item) {
        Some(_) => (
            Icon::Favorited,
            l("Retirer des favoris Sonos", "Remove from Sonos favorites"),
        ),
        None => (
            Icon::Favorite,
            l("Ajouter aux favoris Sonos", "Add to Sonos favorites"),
        ),
    };
    // Until the players list the change, the heart turns and takes no
    // click: a second one would undo a change not yet made.
    let heart = Button::icon_only(icon.image(tokens(ui.ctx()).foreground, 16.0))
        .small()
        .style(&fastframe_ui::button_styles::Ghost)
        .rounded(Rounded::Full)
        .tooltip(tip)
        .loading(app.model.busy("fav"));
    if ui.add(heart).clicked() {
        crate::actions::toggle_favorite(app, playable.item);
    }
}

// The house: every room, tied by a wire to the rooms it plays with.

impl App {
    fn house(&mut self, ui: &mut Ui) {
        let theme = tokens(ui.ctx());
        let margin = 16.0;
        ui.add_space(46.0);
        self.navigation(ui, margin);
        ui.add_space(24.0);
        ui.horizontal(|ui| {
            ui.add_space(margin + 6.0);
            ui.add(Label::new(l("Pièces", "Rooms")).font(TextRole::Headline));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(margin);
                let rooms = self.model.rooms().count();
                if !self.model.live() && rooms > 0 {
                    ui.add(
                        Label::new(l("hors ligne", "offline"))
                            .font(TextRole::Caption)
                            .color(theme.danger.background),
                    );
                } else if rooms > 0 {
                    ui.add(
                        Label::new(rooms.to_string())
                            .font(TextRole::Caption)
                            .color(theme.muted_foreground),
                    );
                }
            });
        });
        ui.add_space(10.0);

        match &self.model.status {
            Status::Searching => {
                ui.horizontal(|ui| {
                    ui.add_space(margin + 6.0);
                    spinner(ui);
                    ui.add(
                        Label::new(l("Recherche des enceintes…", "Looking for speakers…"))
                            .font(TextRole::Subheadline)
                            .color(theme.muted_foreground),
                    );
                });
                return;
            }
            Status::Failed(error) if self.model.groups.is_empty() => {
                let error = error.clone();
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(margin + 6.0);
                    ui.add(
                        Label::new(error)
                            .font(TextRole::Subheadline)
                            .color(theme.muted_foreground),
                    );
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(margin + 6.0);
                    if ui
                        .add(Button::new(l("Réessayer", "Try again")).small())
                        .clicked()
                    {
                        self.engine.send(Command::Refresh);
                    }
                });
                return;
            }
            _ => {}
        }

        let list_height = (ui.available_height() - 12.0).max(0.0);
        egui::ScrollArea::vertical()
            .max_height(list_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                if !self.model.live() {
                    ui.disable();
                }
                let groups = self.model.groups.clone();
                for group in &groups {
                    ui.horizontal(|ui| {
                        ui.add_space(margin - 6.0);
                        let width = ui.available_width() - (margin - 6.0);
                        let block = self.group_block(ui, group, width);
                        if block.clicked() {
                            self.select(group.id.clone());
                            self.view = View::Playing;
                        }
                        // The room under the pointer, or all of them on
                        // what the group plays.
                        self.room_menu(&block, &group.rooms, |y| {
                            Some(((y - block.rect.top() - GROUP_TOP) / GROUP_ROW) as usize)
                        });
                    });
                }
            });
    }

    /// The right-click menu that renames a room: the one of `rooms` that
    /// `under` finds at the pointer's height, or any of them when it finds
    /// none.
    pub fn room_menu(
        &mut self,
        block: &egui::Response,
        rooms: &[Room],
        under: impl FnOnce(f32) -> Option<usize>,
    ) {
        if block.secondary_clicked() {
            self.room_name = None;
            self.rename_in_menu = false;
            let row = block.interact_pointer_pos().and_then(|pos| under(pos.y));
            self.menu_rooms = match row.and_then(|row| rooms.get(row)) {
                Some(room) => vec![room.uuid.clone()],
                None => rooms.iter().map(|r| r.uuid.clone()).collect(),
            };
        }
        egui::Popup::context_menu(block)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                self.menu_frame = ui.ctx().cumulative_frame_nr();
                let typed = self
                    .room_name
                    .as_ref()
                    .filter(|_| self.rename_in_menu)
                    .and_then(|(uuid, _)| rooms.iter().find(|r| &r.uuid == uuid))
                    .cloned();
                if let Some(room) = typed {
                    ui.set_width(380.0);
                    panel::rename_field(self, ui, &room);
                    if self.room_name.is_none() {
                        self.rename_in_menu = false;
                        ui.close();
                    }
                    return;
                }
                let offered = rooms.iter().filter(|r| self.menu_rooms.contains(&r.uuid));
                for room in offered {
                    if ui
                        .button(match lang() {
                            Lang::Fr => format!("Renommer « {} »…", room.name),
                            Lang::En => format!("Rename “{}”…", room.name),
                        })
                        .clicked()
                    {
                        self.room_name = Some((room.uuid.clone(), room.name.clone()));
                        self.rename_in_menu = true;
                    }
                }
            });
    }

    /// The views, with their shortcut at the right.
    fn navigation(&mut self, ui: &mut Ui, margin: f32) {
        let theme = tokens(ui.ctx());
        let lines = [
            (
                View::Playing,
                Icon::Speaker,
                l("En cours", "Now Playing"),
                "⌘1",
            ),
            (View::Explore, Icon::Search, l("Explorer", "Explore"), "⌘2"),
            (
                View::History,
                Icon::History,
                l("Historique", "History"),
                "⌘3",
            ),
            (View::Services, Icon::Services, "Services", "⌘4"),
            (
                View::Settings,
                Icon::Settings,
                l("Réglages", "Settings"),
                "⌘5",
            ),
        ];
        for (view, icon, label, shortcut) in lines {
            let width = ui.available_width() - 2.0 * (margin - 6.0);
            let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
            let rect = rect.translate(vec2(margin - 6.0, 0.0));
            let painter = ui.painter();
            let current = self.view == view;
            if current {
                painter.rect_filled(rect, 8.0, theme.sidebar.accent);
            } else if response.hovered() {
                painter.rect_filled(rect, 8.0, theme.sidebar.accent.gamma_multiply(0.55));
            }
            let color = if current {
                theme.foreground
            } else {
                theme.muted_foreground
            };
            let left = rect.left() + 12.0;
            let image = icon.image(color, 16.0);
            image.paint_at(
                ui,
                egui::Rect::from_center_size(pos2(left + 8.0, rect.center().y), Vec2::splat(16.0)),
            );
            painter.text(
                pos2(left + 26.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                Weight::Medium.font_id(13.0),
                if current {
                    theme.foreground
                } else {
                    theme.sidebar.foreground
                },
            );
            painter.text(
                pos2(rect.right() - 12.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                keys(shortcut),
                crate::widgets::mono(11.0),
                theme.muted_foreground,
            );
            if response.clicked() {
                self.view = view;
            }
            ui.add_space(2.0);
        }
    }

    /// One group: its rooms one per row, the wire along their left, and
    /// what it plays under them.
    fn group_block(&self, ui: &mut Ui, group: &Group, width: f32) -> egui::Response {
        let theme = tokens(ui.ctx());
        let row = GROUP_ROW;
        // What plays: its sleeve, its title over its artist.
        const SLEEVE: f32 = 32.0;
        let caption = SLEEVE + 10.0;
        let has_caption = !group.now.title.is_empty();
        let height = group.rooms.len() as f32 * row + if has_caption { caption } else { 0.0 } + 8.0;
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let painter = ui.painter();
        let selected = self.selected.as_deref() == Some(group.id.as_str());
        let playing = group.playback == Playback::Playing;
        if selected {
            painter.rect_filled(rect, 8.0, theme.sidebar.accent);
        } else if response.hovered() {
            painter.rect_filled(rect, 8.0, theme.sidebar.accent.gamma_multiply(0.55));
        }

        let amber = theme.primary.background;
        let wire_x = rect.left() + 16.0;
        let text_x = rect.left() + 30.0;
        let top = rect.top() + GROUP_TOP;
        let centers: Vec<f32> = (0..group.rooms.len())
            .map(|i| top + row * i as f32 + row / 2.0)
            .collect();
        let (wire, node_fill) = if playing {
            (amber.gamma_multiply(0.7), amber)
        } else {
            (theme.border, theme.sidebar.background)
        };
        if centers.len() > 1 {
            painter.line_segment(
                [
                    pos2(wire_x, centers[0]),
                    pos2(wire_x, *centers.last().unwrap_or(&centers[0])),
                ],
                Stroke::new(1.5, wire),
            );
        }
        let ring = if playing {
            amber
        } else {
            theme.muted_foreground.gamma_multiply(0.6)
        };
        for (room, y) in group.rooms.iter().zip(&centers) {
            let center = pos2(wire_x, *y);
            painter.circle(center, 3.5, node_fill, Stroke::new(1.2, ring));

            let strong = selected || playing;
            let name_color = if strong {
                theme.foreground
            } else {
                theme.foreground.gamma_multiply(0.82)
            };
            let font = if selected {
                Weight::SemiBold.font_id(13.5)
            } else {
                Weight::Regular.font_id(13.5)
            };
            let volume_width = 28.0;
            let battery_room = if room.battery.is_some() {
                crate::widgets::BATTERY_WIDTH + 8.0
            } else {
                0.0
            };
            let name_width = rect.right() - 12.0 - volume_width - battery_room - text_x;
            let galley = painter.layout(room.name.clone(), font, name_color, name_width);
            painter.galley(
                pos2(text_x, *y - galley.size().y / 2.0 - 2.0),
                galley,
                name_color,
            );

            // The room's level: a hairline as long as its volume.
            let track_left = text_x;
            let track_right = rect.right() - 12.0;
            let level_y = *y + 9.0;
            let fraction = if room.mute {
                0.0
            } else {
                room.volume as f32 / 100.0
            };
            painter.hline(
                track_left..=track_right,
                level_y,
                Stroke::new(1.0, theme.border.gamma_multiply(0.8)),
            );
            if fraction > 0.0 {
                let color = if playing {
                    amber.gamma_multiply(0.8)
                } else {
                    theme.muted_foreground.gamma_multiply(0.7)
                };
                painter.hline(
                    track_left..=(track_left + (track_right - track_left) * fraction),
                    level_y,
                    Stroke::new(1.5, color),
                );
            }
            let number = if room.mute {
                l("muet", "muted").to_string()
            } else {
                room.volume.to_string()
            };
            let number = painter.text(
                pos2(track_right, *y - 2.0),
                egui::Align2::RIGHT_CENTER,
                number,
                Weight::Regular.font_id(11.0),
                theme.muted_foreground,
            );
            if let Some(battery) = room.battery {
                let left = number.left() - 8.0 - crate::widgets::BATTERY_WIDTH;
                crate::widgets::battery(painter, pos2(left, *y - 2.0), battery);
            }
        }
        if has_caption {
            let sleeve_top = top + row * group.rooms.len() as f32 + 4.0;
            let sleeve = egui::Rect::from_min_size(pos2(text_x, sleeve_top), Vec2::splat(SLEEVE));
            let mut sleeve_ui = ui.new_child(egui::UiBuilder::new().max_rect(sleeve));
            art(
                &mut sleeve_ui,
                group.now.art.as_deref(),
                &group.now.source,
                SLEEVE,
                5,
            );
            if self.model.waiting(group) {
                crate::widgets::waiting_over(ui, sleeve, 5);
            }
            let (title_color, artist_color) = if playing {
                (
                    theme.foreground.gamma_multiply(0.85),
                    theme.foreground.gamma_multiply(0.6),
                )
            } else {
                (theme.muted_foreground, theme.muted_foreground)
            };
            let left = text_x + SLEEVE + 10.0;
            let width = rect.right() - 12.0 - left;
            let y = sleeve.center().y;
            let title = crate::widgets::one_line(
                ui,
                &group.now.title,
                Weight::Medium.font_id(12.0),
                title_color,
                width,
            );
            let lines = !group.now.subtitle.is_empty();
            let title_y = if lines {
                y - title.size().y
            } else {
                y - title.size().y / 2.0
            };
            ui.painter().galley(pos2(left, title_y), title, title_color);
            if lines {
                let artist = crate::widgets::one_line(
                    ui,
                    &group.now.subtitle,
                    Weight::Regular.font_id(11.5),
                    artist_color,
                    width,
                );
                ui.painter()
                    .galley(pos2(left, y + 1.0), artist, artist_color);
            }
        }
        response.on_hover_cursor(egui::CursorIcon::Default)
    }
}

// The middle: what the selected group plays, its transport and volumes.

impl App {
    fn center(&mut self, ui: &mut Ui) {
        let theme = tokens(ui.ctx());
        let Some(group) = self.group().cloned() else {
            ui.centered_and_justified(|ui| {
                ui.add(
                    Label::new(match self.model.status {
                        Status::Searching => l(
                            "Recherche des enceintes sur le réseau…",
                            "Looking for speakers on the network…",
                        ),
                        _ => l("Aucune pièce trouvée.", "No rooms found."),
                    })
                    .font(TextRole::Body)
                    .color(theme.muted_foreground),
                );
            });
            return;
        };
        let width = ui.available_width();
        // Too narrow for the song beside the cover, it goes under it.
        let stacked = width < 480.0;
        let side = if stacked {
            width.min(260.0)
        } else {
            (width * 0.42).clamp(200.0, 300.0)
        }
        .round();
        // Painted first, under everything: the header, the cover and the
        // controls, then a fade.
        let accent = self.tint(ui, &group, side + 160.0);
        header(self, ui, &group.name(), &source_label(&group));
        // Out of reach, what plays is as it was last read: shown, greyed,
        // and nothing to press.
        if !self.model.live() {
            ui.disable();
        }
        ui.add_space(28.0);
        let bottom = ui.max_rect();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if stacked {
                    self.cover(ui, &group, side);
                    ui.add_space(24.0);
                    self.details(ui, &group, 0.0, accent);
                } else {
                    ui.horizontal_top(|ui| {
                        self.cover(ui, &group, side);
                        ui.add_space(32.0);
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), side),
                            Layout::top_down(Align::Min),
                            |ui| self.details(ui, &group, side, accent),
                        );
                    });
                }
                ui.add_space(36.0);
                self.up_next(ui, &group);
            });

        if let Some((error, at)) = &self.model.error
            && at.elapsed() < Duration::from_secs(6)
        {
            let error = error.clone();
            let mut ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(bottom)
                    .layout(Layout::bottom_up(Align::Min)),
            );
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                ui.add(Icon::Alert.image(theme.danger.background, 14.0));
                ui.add(
                    Label::new(error)
                        .font(TextRole::Subheadline)
                        .color(theme.danger.background),
                );
            });
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
    }

    fn cover(&self, ui: &mut Ui, group: &Group, side: f32) {
        let cover = art(ui, group.now.art.as_deref(), &group.now.source, side, 12);
        if self.model.waiting(group) {
            crate::widgets::waiting_over(ui, cover.rect, 12);
        }
    }

    /// The song, the progress bar, the transport and the group's volume,
    /// the controls brought down to `height`: the cover's, beside it.
    fn details(&mut self, ui: &mut Ui, group: &Group, height: f32, accent: Color32) {
        let theme = tokens(ui.ctx());
        let now = &group.now;
        let top = ui.cursor().top();
        // The grid starts where the title does; the rooms' rows below
        // follow it too.
        let left = ui.cursor().left();
        self.grid = Grid::new(left, left + ui.available_width().min(520.0));
        if now.source == Source::Nothing || now.title.is_empty() {
            let (title, hint) = match now.source {
                Source::Connect(app) => (
                    app.to_string(),
                    l(
                        "La lecture se pilote depuis cette app. Un favori lancé ici reprend la main.",
                        "That app controls playback. A favorite started here takes over.",
                    ),
                ),
                _ => (
                    l("Rien en lecture", "Nothing playing").to_string(),
                    l(
                        "Choisissez un favori dans le panneau de droite.",
                        "Pick a favorite in the panel on the right.",
                    ),
                ),
            };
            ui.add_space(8.0);
            ui.add(egui::Label::new(
                RichText::new(title)
                    .font(Weight::SemiBold.font_id(26.0))
                    .color(theme.foreground),
            ));
            ui.add_space(6.0);
            ui.add(
                Label::new(hint)
                    .font(TextRole::Body)
                    .color(theme.muted_foreground),
            );
        } else {
            ui.add_space(4.0);
            // A long title steps down a size rather than running over
            // three or four lines.
            let size = if now.title.chars().count() > 32 {
                22.0
            } else {
                28.0
            };
            ui.add(
                egui::Label::new(
                    RichText::new(&now.title)
                        .font(Weight::SemiBold.font_id(size))
                        .color(theme.foreground),
                )
                .wrap(),
            );
            // A track's artist and album open their pages; what a radio
            // airs is looked for in the services.
            let playable = (now.source != Source::Radio)
                .then(|| self.now_playable(group))
                .flatten();
            if !now.subtitle.is_empty() {
                ui.add_space(4.0);
                let text = RichText::new(&now.subtitle)
                    .font(Weight::Regular.font_id(17.0))
                    .color(theme.foreground.gamma_multiply(0.78));
                match &playable {
                    Some(playable) => {
                        if link(ui, text, l("Voir l'artiste", "Go to artist")).clicked() {
                            crate::actions::open_artist(self, playable);
                        }
                    }
                    None if now.source == Source::Radio => {
                        let tip = l(
                            "Chercher ce titre dans les services",
                            "Look up this track in services",
                        );
                        if link(ui, text, tip).clicked() {
                            self.look_up_aired(&now.subtitle);
                        }
                    }
                    None => {
                        ui.add(egui::Label::new(text).wrap());
                    }
                }
            }
            // The disc marks the album, which often bears the artist's
            // name.
            if !now.album.is_empty() {
                ui.add_space(4.0);
                let text = RichText::new(&now.album)
                    .font(Weight::Regular.font_id(15.0))
                    .color(theme.muted_foreground);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add(Icon::Disc.image(theme.muted_foreground, 14.0));
                    match &playable {
                        Some(playable) => {
                            if link(ui, text, l("Voir l'album", "Go to album")).clicked() {
                                crate::actions::open_album(self, playable);
                            }
                        }
                        None => {
                            ui.add(egui::Label::new(text).wrap());
                        }
                    }
                });
            }
        }

        // The controls sit on the cover's lower edge, whatever the title's
        // length. The stream's quality has its line above them, kept even
        // while it is unknown, so nothing moves when it shows.
        const QUALITY_LINE: f32 = 20.0;
        let controls = 128.0 + QUALITY_LINE + 10.0;
        let used = ui.cursor().top() - top;
        ui.add_space((height - controls - used).max(8.0));
        let (line, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), QUALITY_LINE), Sense::hover());
        if let Some(quality) = self.quality(group) {
            let mut line_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(line)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            crate::widgets::quality(&mut line_ui, &quality, false, accent);
        }
        ui.add_space(10.0);
        self.progress(ui, group, accent);
        ui.add_space(14.0);
        self.transport(ui, group, accent);
        ui.add_space(18.0);
        self.group_volume(ui, group, accent);
        self.room_volumes(ui, group, accent);
    }

    /// Lays a blurred copy of the cover behind the top of the playing
    /// view, `height` tall, fading into the window, and returns the
    /// colour the controls take: one of the cover's, or the app's own
    /// when the tint is off or the cover has no colour.
    fn tint(&mut self, ui: &Ui, group: &Group, height: f32) -> Color32 {
        let theme = tokens(ui.ctx());
        let own = theme.primary.background;
        if !(self.args.tint || Self::cover_tint(ui.ctx())) {
            return own;
        }
        let Some(art) = group.now.art.clone() else {
            return own;
        };
        if self.tint.as_ref().map(|t| &t.art) != Some(&art) {
            // The bytes the cover is drawn from, once they are in.
            let Ok(egui::load::BytesPoll::Ready { bytes, .. }) = ui.ctx().try_load_bytes(&art)
            else {
                return own;
            };
            let ambience = crate::ambience::read(&bytes);
            let backdrop = ambience.as_ref().map(|a| {
                ui.ctx().load_texture(
                    "ondes-teinte",
                    a.backdrop.clone(),
                    egui::TextureOptions::LINEAR,
                )
            });
            let hue = ambience.and_then(|a| a.hue);
            self.tint = Some(CoverTint { art, backdrop, hue });
        }
        let Some(tint) = &self.tint else {
            return own;
        };
        if let Some(backdrop) = &tint.backdrop {
            let clip = ui.clip_rect();
            let rect = egui::Rect::from_min_size(clip.min, vec2(clip.width(), height));
            let strength = if theme.dark { 0.26 } else { 0.18 };
            ui.painter()
                .add(backdrop_mesh(backdrop.id(), rect, strength));
        }
        tint.hue.map_or(own, |hue| {
            crate::ambience::readable(hue, theme.primary.foreground)
        })
    }

    /// A track's entry in its service, asked once: it holds the ids of
    /// its artist and album.
    pub fn track_entry(&mut self, uri: &str) -> Lookup {
        let Some((service, id)) = catalog::track_id(uri) else {
            return Lookup::Never;
        };
        let place = crate::library::track_place(service, &id);
        if let Some(folder) = self.shelf.folders.get(&place) {
            return match folder.page.as_ref().and_then(|p| p.entries.first()) {
                Some(entry) => Lookup::Found(Box::new((service, entry.clone()))),
                None if folder.error.is_none() && folder.page.is_none() => Lookup::Waiting,
                None => Lookup::Never,
            };
        }
        let usable = self
            .shelf
            .service(service)
            .is_some_and(|s| s.access.usable());
        if !self.shelf.ready {
            return Lookup::Waiting;
        }
        if !usable {
            return Lookup::Never;
        }
        if self.asked_track.as_ref() != Some(&place) {
            self.library.ask(Ask::Track { service, id });
            self.asked_track = Some(place);
        }
        Lookup::Waiting
    }

    /// The artist's page in Explore at `place` (its service and id), or
    /// a search of their name without one. Going back returns to `from`.
    pub fn open_artist(&mut self, artist: &str, place: Option<(u32, String)>, from: View) {
        self.view = View::Explore;
        match place {
            Some((service, id)) => self.explore.show_from(
                service,
                Entry {
                    id,
                    title: artist.to_string(),
                    kind: Kind::Artist,
                    container: true,
                    ..Entry::default()
                },
                from,
            ),
            None => self.explore.look_up(artist),
        }
    }

    pub fn open_album(
        &mut self,
        album: &str,
        artist: &str,
        art: Option<&str>,
        place: Option<(u32, String)>,
        from: View,
    ) {
        self.view = View::Explore;
        match place {
            Some((service, id)) => self.explore.show_from(
                service,
                Entry {
                    id,
                    title: album.to_string(),
                    subtitle: artist.to_string(),
                    art: art.map(str::to_string),
                    kind: Kind::Album,
                    container: true,
                    can_play: true,
                    ..Entry::default()
                },
                from,
            ),
            None => self.explore.look_up(&format!("{album} {artist}")),
        }
    }

    /// A kept album's or playlist's page in Explore, when Ondes can read
    /// its service.
    pub fn open_kept(&mut self, item: &Item) {
        if let Some((service, entry)) = catalog::kept_page(item)
            && self
                .shelf
                .service(service)
                .is_some_and(|s| s.access.usable())
        {
            self.explore.show_from(service, entry, View::Playing);
            self.view = View::Explore;
        }
    }

    /// What a group plays, as something to act on; nothing for the TV
    /// and the inputs.
    /// Opens Explore on the song a radio airs.
    pub fn look_up_aired(&mut self, aired: &str) {
        self.explore.look_up(&crate::history::aired_term(aired));
        self.view = View::Explore;
    }

    pub fn now_playable(&mut self, group: &Group) -> Option<Playable> {
        let now = &group.now;
        if now.address.is_empty() {
            return None;
        }
        let radio = now.source == Source::Radio;
        let artist = if radio { "" } else { now.subtitle.as_str() };
        let mut item = catalog::to_keep(
            &now.address,
            &now.title,
            artist,
            now.art.as_deref(),
            &self.accounts,
        );
        item.description = now.service.unwrap_or_default().to_string();
        if !radio {
            item.album = now.album.clone();
        }
        let mut playable = Playable::item(item, View::Playing);
        if !radio && let Some((_, entry)) = self.track_entry(&now.address).found() {
            playable.artist_id = entry.artist_id;
            playable.album_id = entry.album_id;
        }
        Some(playable)
    }

    fn progress(&mut self, ui: &mut Ui, group: &Group, accent: Color32) {
        let theme = tokens(ui.ctx());
        let now = &group.now;
        match (now.duration, now.elapsed) {
            (Some(duration), Some(_)) if now.source.steps() => {
                let live = group.live_elapsed().unwrap_or(0);
                let mut value = self.seek.unwrap_or(live as f32);
                let [mut lead, mut bar, mut trail] = self.grid.row(ui, 24.0);
                caption(&mut lead, clock(value as u32));
                let response = bar.add(
                    Slider::new(&mut value, 0.0..=duration as f32)
                        .bar_color(accent)
                        .thumb_on_hover(true)
                        .label(l("Position dans le titre", "Position in track")),
                );
                if response.dragged() || response.changed() {
                    self.seek = Some(value);
                }
                if Slider::committed(&response) {
                    self.engine
                        .send(Command::Seek(group.id.clone(), value as u32));
                    self.seek = None;
                }
                caption(&mut trail, clock(duration));
            }
            _ if now.source == Source::Radio => {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                    let color = if group.playback == Playback::Playing {
                        accent
                    } else {
                        theme.muted_foreground
                    };
                    ui.painter().circle_filled(rect.center(), 3.5, color);
                    ui.add(
                        Label::new(l("En direct", "Live"))
                            .font(TextRole::Subheadline)
                            .color(theme.muted_foreground),
                    );
                });
            }
            _ => {
                ui.add_space(18.0);
            }
        }
    }

    fn transport(&mut self, ui: &mut Ui, group: &Group, accent: Color32) {
        let id = group.id.clone();
        let steps = group.now.source.steps();
        let queue = group.now.source == Source::Queue;
        // The buttons centre on the bars above and below them. egui lays
        // a row out left to right, so the row's width measured on the
        // last frame gives the indent. The row is as tall as the play
        // button from the start, so the buttons before it centre on it.
        let span = self.grid.right - self.grid.lead;
        let indent = ((span - self.transport_width) / 2.0).max(0.0);
        let (row, _) = ui.allocate_exact_size(vec2(span, 46.0), Sense::hover());
        let rect = egui::Rect::from_min_size(pos2(row.left() + indent, row.top()), row.size());
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let ui = &mut inner;
        {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.add_enabled_ui(queue, |ui| {
                if mode_button(
                    ui,
                    Icon::Shuffle,
                    l("Lecture aléatoire", "Shuffle"),
                    group.shuffle,
                    accent,
                )
                .clicked()
                {
                    self.engine
                        .send(Command::PlayMode(id.clone(), !group.shuffle, group.repeat));
                }
            });
            ui.add_enabled_ui(steps, |ui| {
                let tip = format!("{} ({})", l("Précédent", "Previous"), keys("⌘←"));
                if icon_button(ui, Icon::Previous, &tip, false).clicked() {
                    self.engine.send(Command::Previous(id.clone()));
                }
            });
            self.play_button(
                ui,
                group,
                46.0,
                20.0,
                Some((
                    l("Pause (espace)", "Pause (space)"),
                    l("Lecture (espace)", "Play (space)"),
                )),
                accent,
            );
            // The queue's last track, nothing after it: Sonos would refuse.
            let last = queue
                && !group.shuffle
                && group.repeat == Repeat::Off
                && self.model.queue.0 == group.id
                && (1..crate::engine::QUEUE_READ as usize).contains(&self.model.queue.1.len())
                && group.now.track as usize >= self.model.queue.1.len();
            ui.add_enabled_ui(steps && !last, |ui| {
                let tip = format!("{} ({})", l("Suivant", "Next"), keys("⌘→"));
                if icon_button(ui, Icon::Next, &tip, false).clicked() {
                    self.engine.send(Command::Next(id.clone()));
                }
            });
            ui.add_enabled_ui(queue, |ui| {
                let (icon, tip, next) = match group.repeat {
                    Repeat::Off => (Icon::Repeat, l("Répéter", "Repeat"), Repeat::All),
                    Repeat::All => (
                        Icon::Repeat,
                        l("Répéter le titre", "Repeat track"),
                        Repeat::One,
                    ),
                    Repeat::One => (
                        Icon::RepeatOne,
                        l("Ne plus répéter", "Turn off repeat"),
                        Repeat::Off,
                    ),
                };
                if mode_button(ui, icon, tip, group.repeat != Repeat::Off, accent).clicked() {
                    self.engine
                        .send(Command::PlayMode(id.clone(), group.shuffle, next));
                }
            });
        }
        let width = ui.min_rect().width();
        if (width - self.transport_width).abs() > 0.5 {
            self.transport_width = width;
            ui.ctx().request_repaint();
        }
    }

    fn group_volume(&mut self, ui: &mut Ui, group: &Group, accent: Color32) {
        let [mut lead, mut bar, mut trail] = self.grid.row(ui, 32.0);
        let muted = group.muted();
        let icon = if muted { Icon::Mute } else { Icon::Volume };
        if icon_button(&mut lead, icon, mute_tip(muted), muted).clicked() {
            self.engine
                .send(Command::GroupMute(group.id.clone(), !muted));
        }
        let mut value = self.group_level(group);
        let response = bar.add(
            Slider::new(&mut value, 0.0..=100.0)
                .step(1.0)
                .bar_color(accent)
                .label(l("Volume du groupe", "Group volume")),
        );
        if response.changed() {
            self.set_group_level(&group.id, value);
        }
        caption(&mut trail, format!("{}", value.round() as u8));
    }

    /// Each room's own volume, when the group has more than one: small
    /// rows under the group's, the room's name where the bars start.
    fn room_volumes(&mut self, ui: &mut Ui, group: &Group, accent: Color32) {
        if group.rooms.len() < 2 {
            return;
        }
        ui.add_space(6.0);
        // The name takes a bit more than half the bar, the room's bar the
        // rest.
        let split = self.grid.bar_left + (self.grid.bar_right - self.grid.bar_left) * 0.55;
        for room in &group.rooms {
            let [mut lead, bar, mut trail] = self.grid.row(ui, 28.0);
            let icon = if room.mute {
                Icon::Mute
            } else {
                Icon::VolumeLow
            };
            if icon_button(&mut lead, icon, mute_tip(room.mute), room.mute).clicked() {
                self.engine
                    .send(Command::Mute(room.uuid.clone(), !room.mute));
            }
            let row = bar.max_rect();
            let mut words = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(egui::Rect::from_min_max(
                        row.min,
                        pos2(split - 10.0, row.bottom()),
                    ))
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let name = words.add(
                Label::new(room.name.as_str())
                    .font(TextRole::Subheadline)
                    .max_lines(1),
            );
            if room.speakers > 1 {
                name.on_hover_text(l("Paire stéréo", "Stereo pair"));
            }
            let mut level = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(egui::Rect::from_min_max(pos2(split, row.top()), row.max))
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let mut value = self.room_level(room);
            let response = level.add(
                Slider::new(&mut value, 0.0..=100.0)
                    .step(1.0)
                    .bar_color(accent)
                    .thumb_on_hover(true)
                    .label(match lang() {
                        Lang::Fr => format!("Volume de {}", room.name),
                        Lang::En => format!("{} volume", room.name),
                    }),
            );
            if response.changed() {
                self.set_room_level(&room.uuid, value);
            }
            caption(&mut trail, format!("{}", value.round() as u8));
        }
    }
}

impl App {
    /// The next few tracks of the queue, under the cover.
    fn up_next(&mut self, ui: &mut Ui, group: &Group) {
        if group.now.source != Source::Queue || self.model.queue.0 != group.id {
            return;
        }
        let queue = self.model.queue.1.clone();
        let start = group.now.track as usize;
        let next: Vec<_> = queue.iter().enumerate().skip(start).take(4).collect();
        if next.is_empty() {
            return;
        }
        let theme = tokens(ui.ctx());
        // What is left after this track, in number and in time.
        let left = &queue[start..];
        let total: u32 = left.iter().filter_map(|i| i.duration).sum();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.add(Label::new(l("À suivre", "Up next")).font(TextRole::Headline));
            ui.add(
                Label::new(format!(
                    "{} · {}",
                    crate::stats::tracks(left.len() as u32),
                    crate::widgets::length(total)
                ))
                .font(TextRole::Subheadline)
                .color(theme.muted_foreground),
            );
        });
        ui.add_space(8.0);
        let width = self.grid.right - ui.cursor().left();
        for (index, item) in next {
            let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
            if response.hovered() {
                ui.painter()
                    .rect_filled(rect.expand2(vec2(8.0, 0.0)), 6.0, theme.list.hover);
            }
            let painter = ui.painter();
            let y = rect.center().y;
            painter.text(
                pos2(rect.left(), y),
                egui::Align2::LEFT_CENTER,
                (index + 1).to_string(),
                Weight::Regular.font_id(12.0),
                theme.muted_foreground,
            );
            let mut job = egui::text::LayoutJob::default();
            job.append(
                &item.title,
                0.0,
                egui::TextFormat::simple(Weight::Medium.font_id(13.5), theme.foreground),
            );
            // The artist of what plays goes without saying.
            if !item.artist.is_empty() && item.artist != group.now.subtitle {
                job.append(
                    &format!("  {}", item.artist),
                    0.0,
                    egui::TextFormat::simple(Weight::Regular.font_id(13.5), theme.muted_foreground),
                );
            }
            job.wrap.max_width = width - 100.0;
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            ui.painter().galley(
                pos2(rect.left() + 32.0, y - galley.size().y / 2.0),
                galley,
                theme.foreground,
            );
            if let Some(duration) = item.duration {
                ui.painter().text(
                    pos2(rect.right(), y),
                    egui::Align2::RIGHT_CENTER,
                    clock(duration),
                    Weight::Regular.font_id(12.0),
                    theme.muted_foreground,
                );
            }
            if response
                .on_hover_text(l("Double-clic pour écouter", "Double-click to play"))
                .double_clicked()
            {
                self.engine
                    .send(Command::PlayTrack(group.id.clone(), index as u32 + 1));
            }
        }
    }
}

/// A time or a level beside a bar, in the muted caption style.
fn caption(ui: &mut Ui, text: String) {
    let theme = tokens(ui.ctx());
    ui.add(
        Label::new(text)
            .font(TextRole::Caption)
            .color(theme.muted_foreground),
    );
}

/// The playing view's tint, read from one cover.
struct CoverTint {
    /// The cover's address.
    art: String,
    /// The blurred cover, none when its bytes would not decode.
    backdrop: Option<egui::TextureHandle>,
    hue: Option<[u8; 3]>,
}

/// `texture` over `rect` at `strength`, the middle of the picture across
/// its width, full for the top three fifths then fading out.
fn backdrop_mesh(texture: egui::TextureId, rect: egui::Rect, strength: f32) -> egui::Mesh {
    // The rect is wider than tall: a band across the picture's middle
    // keeps its proportions.
    let band = (rect.height() / rect.width()).min(1.0);
    let v = |y: f32| (1.0 - band) / 2.0 + y * band;
    let alpha = (strength * 255.0).round() as u8;
    let full = Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha);
    let mut mesh = egui::Mesh::with_texture(texture);
    for (y, color) in [(0.0, full), (0.6, full), (1.0, Color32::TRANSPARENT)] {
        let top = rect.top() + rect.height() * y;
        mesh.colored_vertex(pos2(rect.left(), top), color);
        mesh.colored_vertex(pos2(rect.right(), top), color);
        let last = mesh.vertices.len();
        mesh.vertices[last - 2].uv = pos2(0.0, v(y));
        mesh.vertices[last - 1].uv = pos2(1.0, v(y));
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    mesh.add_triangle(2, 3, 4);
    mesh.add_triangle(3, 5, 4);
    mesh
}

/// The columns every slider row of the centre shares, so the progress
/// bar, the group's volume and each room's volume start and end
/// together: a lead column (the time played, a mute button), the bar,
/// and a trailing column (the length, the level) flush right.
#[derive(Clone, Copy, Default)]
struct Grid {
    lead: f32,
    bar_left: f32,
    bar_right: f32,
    right: f32,
}

impl Grid {
    const LEAD: f32 = 40.0;
    const TRAIL: f32 = 40.0;
    const GAP: f32 = 10.0;

    fn new(left: f32, right: f32) -> Self {
        Self {
            lead: left,
            bar_left: left + Self::LEAD + Self::GAP,
            bar_right: right - Self::TRAIL - Self::GAP,
            right,
        }
    }

    /// Takes a row of `height` up to the grid's right edge and returns
    /// its three columns, each centred on the row.
    fn row(&self, ui: &mut Ui, height: f32) -> [Ui; 3] {
        let width = (self.right - ui.cursor().left()).max(0.0);
        let (row, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let mut column = |left: f32, right: f32, layout: Layout| {
            let rect = egui::Rect::from_min_max(pos2(left, row.top()), pos2(right, row.bottom()));
            ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout))
        };
        let centred = Layout::left_to_right(Align::Center);
        [
            column(self.lead, self.lead + Self::LEAD, centred),
            column(self.bar_left, self.bar_right, centred),
            column(
                self.right - Self::TRAIL,
                self.right,
                Layout::right_to_left(Align::Center),
            ),
        ]
    }
}

/// The icon of where the group's sound comes from.
fn source_icon(source: &Source) -> Icon {
    match source {
        Source::Queue => Icon::Playlist,
        Source::Radio => Icon::Radio,
        Source::Tv => Icon::Tv,
        Source::LineIn => Icon::LineIn,
        Source::Connect(_) | Source::Nothing => Icon::Speaker,
    }
}

/// Where the group's sound comes from, in a few words.
fn source_label(group: &Group) -> String {
    let now = &group.now;
    match &now.source {
        Source::Nothing => String::new(),
        Source::Tv => l("Télévision", "TV").into(),
        Source::LineIn => l("Entrée ligne", "Line in").into(),
        Source::Radio => match now.service {
            Some(service) => format!("Radio · {service}"),
            None => "Radio".into(),
        },
        Source::Connect(app) => (*app).to_string(),
        Source::Queue => match now.service {
            Some(service) => format!("{service} · {}", l("file d'attente", "queue")),
            None => l("File d'attente", "Queue").into(),
        },
    }
}

fn mute_tip(muted: bool) -> &'static str {
    if muted {
        l("Rétablir le son", "Unmute")
    } else {
        l("Couper le son", "Mute")
    }
}

/// A line of text that opens a page: a hand and an underline under the
/// pointer.
fn link(ui: &mut Ui, text: RichText, tip: &str) -> egui::Response {
    let response = ui.add(egui::Label::new(text).wrap().sense(Sense::click()));
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let color = tokens(ui.ctx()).muted_foreground;
        ui.painter().hline(
            response.rect.x_range(),
            response.rect.bottom(),
            Stroke::new(1.0, color),
        );
    }
    response.on_hover_text(tip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_house_without_favorites_can_add_its_first_service() {
        let mut model = crate::demo::model();
        model.favorites = Arc::default();
        model.playlists = Arc::default();
        model.history = Arc::default();
        assert_eq!(service_setup(&model), Some(("192.0.2.1", vec![])));
        model.library_read = false;
        assert_eq!(service_setup(&model), None);
    }
}
