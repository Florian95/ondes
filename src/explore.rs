//! The Explore view: search every music service of the house at once or
//! one at a time, open their folders, and send what you find to the room
//! on screen.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align, Layout, Ui, Vec2, pos2, vec2};
use fastframe_ui::{Button, ButtonRole, Input, Label, TextRole, button_styles, tokens};

use crate::actions::{self, Playable};
use crate::app::{App, View};
use crate::catalog::{self, Account, Playing};
use crate::i18n::{Lang, l, lang};
use crate::icons::Icon;
use crate::library::{Ask, Batch, Place, Shelf, Source, artist_tracks_id};
use crate::smapi::{Entry, Kind};
use crate::widgets::{
    Act, Line, SCROLL_GUTTER, capitalized, chip, clock, icon_button, length, line, mono, rule,
    spinner,
};

/// A search as sent: its words, service, type, and the services it could
/// reach.
type Sent = (String, Option<u32>, Option<Kind>, Vec<u32>);

/// What the view remembers between frames.
pub struct Explore {
    pub term: String,
    pub scope: Option<u32>,
    pub kind: Option<Kind>,
    /// The search last sent, and the services it could reach, so it goes
    /// again when either changes (a service just signed in, say).
    sent: Option<Sent>,
    edited: Instant,
    /// The folders opened, from a service's top level down.
    pub trail: Vec<(u32, Entry)>,
    /// The folder last asked for.
    asked: Option<Place>,
    /// The artist's best tracks last asked for.
    asked_top: Option<Place>,
    /// Ten of the artist's best tracks rather than five.
    all_tracks: bool,
    /// A folder just opened starts at its top, not where an earlier
    /// visit (even in an earlier session) left it.
    to_top: bool,
    /// The view the page was opened from (what plays, the history):
    /// going back returns there.
    return_to: Option<View>,
    /// Give the search field the keyboard on the next frame.
    pub focus: bool,
    pub sort: Sort,
}

impl Default for Explore {
    fn default() -> Self {
        Self {
            term: String::new(),
            scope: None,
            kind: None,
            sent: None,
            edited: Instant::now(),
            trail: Vec::new(),
            asked: None,
            asked_top: None,
            all_tracks: false,
            to_top: true,
            return_to: None,
            focus: false,
            sort: Sort::default(),
        }
    }
}

impl Explore {
    pub fn forget_service(&mut self, id: u32) {
        self.sent = None;
        if self.trail.iter().any(|(service, _)| *service == id) {
            self.trail.clear();
            self.return_to = None;
            self.asked = None;
        }
        if self.asked_top.as_ref().is_some_and(|p| p.0 == id) {
            self.asked_top = None;
        }
    }

    /// Opens a folder named on the command line, for captures:
    /// "service|kind|id|title|subtitle|art".
    pub fn open_from(&mut self, folder: &str) {
        let parts: Vec<&str> = folder.split('|').collect();
        let [service, kind, id, title, rest @ ..] = parts.as_slice() else {
            return;
        };
        let Ok(service) = service.parse() else {
            return;
        };
        let kind = match *kind {
            "album" => Kind::Album,
            "artist" => Kind::Artist,
            "playlist" => Kind::Playlist,
            _ => Kind::Folder,
        };
        self.trail.push((
            service,
            Entry {
                id: id.to_string(),
                title: title.to_string(),
                subtitle: rest.first().unwrap_or(&"").to_string(),
                art: rest.get(1).map(|a| a.to_string()),
                kind,
                container: true,
                can_play: kind != Kind::Artist,
                ..Entry::default()
            },
        ));
    }

    /// Opens an artist's or an album's page from another view.
    pub fn show_from(&mut self, service: u32, entry: Entry, view: View) {
        self.trail = vec![(service, entry)];
        self.all_tracks = false;
        self.asked = None;
        self.to_top = true;
        self.return_to = Some(view);
    }

    /// Looks `term` up in every service, from elsewhere in the app.
    pub fn look_up(&mut self, term: &str) {
        self.return_to = None;
        self.term = term.to_string();
        self.scope = None;
        self.kind = None;
        self.trail.clear();
        self.sent = None;
        let now = Instant::now();
        self.edited = now.checked_sub(Duration::from_secs(1)).unwrap_or(now);
    }
}

/// The order of the results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    /// As the services rank them.
    #[default]
    Relevance,
    Title,
    Artist,
    Shortest,
    Longest,
}

impl Sort {
    const ALL: [Sort; 5] = [
        Sort::Relevance,
        Sort::Title,
        Sort::Artist,
        Sort::Shortest,
        Sort::Longest,
    ];

    fn name(self) -> &'static str {
        match self {
            Sort::Relevance => l("Pertinence", "Relevance"),
            Sort::Title => l("Titre", "Title"),
            Sort::Artist => l("Artiste", "Artist"),
            Sort::Shortest => l("Plus courts", "Shortest"),
            Sort::Longest => l("Plus longs", "Longest"),
        }
    }

    /// Sorts one section; entries without the key keep their place at
    /// the end, in the services' order.
    fn apply(self, entries: &mut [(u32, &Entry)]) {
        use crate::widgets::fold;
        match self {
            Sort::Relevance => {}
            Sort::Title => entries.sort_by_cached_key(|(_, e)| fold(&e.title)),
            Sort::Artist => {
                entries.sort_by_cached_key(|(_, e)| {
                    (e.subtitle.is_empty(), fold(&e.subtitle), fold(&e.title))
                });
            }
            Sort::Shortest => entries.sort_by_key(|(_, e)| e.duration.unwrap_or(u32::MAX)),
            Sort::Longest => {
                entries.sort_by_key(|(_, e)| std::cmp::Reverse(e.duration.unwrap_or(0)))
            }
        }
    }
}

/// Where a right-aligned control ends: clear of the scroll bar, level with
/// the lines' chevrons.
const RIGHT_EDGE: f32 = SCROLL_GUTTER + 2.0;

/// What a line's buttons do: play it, queue it.
fn line_buttons() -> [(Icon, &'static str, Act); 2] {
    [
        (Icon::Play, l("Lire maintenant", "Play now"), Act::Play),
        (
            Icon::AddToQueue,
            l("Ajouter à la file", "Add to queue"),
            Act::AddToQueue,
        ),
    ]
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let shelf = app.shelf.clone();
    let search_id = egui::Id::unique("ondes-recherche");
    crate::app::header(app, ui, l("Explorer", "Explore"), &target(app));
    ui.add_space(18.0);

    let field = Input::search(&mut app.explore.term)
        .placeholder(l(
            "Un titre, un album, un artiste, une radio",
            "Track, album, artist, radio",
        ))
        .id(search_id)
        .show(ui);
    if app.explore.focus {
        Input::focus(ui.ctx(), search_id);
        app.explore.focus = false;
    }
    // Typing or Enter goes back to the results, from any page; Enter
    // also asks the services again, even for the same words.
    if field.response.changed() || field.submitted {
        app.explore.edited = Instant::now();
        app.explore.trail.clear();
        app.explore.return_to = None;
    }
    if field.submitted {
        app.explore.sent = None;
    }
    ui.add_space(12.0);
    scopes(app, ui, &shelf);
    send_search(app, ui.ctx(), field.submitted);
    ui.add_space(10.0);
    let below = ui.available_rect_before_wrap();
    rule(ui, below.x_range(), below.top(), 0.6);
    ui.add_space(6.0);

    if !app.explore.trail.is_empty() {
        folder(app, ui, &shelf);
    } else if app.explore.term.trim().is_empty() {
        start(app, ui, &shelf);
    } else {
        results(app, ui, &shelf);
    }
}

/// "dans Salon": where what you pick will play.
fn target(app: &App) -> String {
    app.group()
        .map(|g| match lang() {
            Lang::Fr => format!("Lecture dans {}", g.name()),
            Lang::En => format!("Plays in {}", g.name()),
        })
        .unwrap_or_default()
}

/// The services to search and what to look for, as two rows of chips.
fn scopes(app: &mut App, ui: &mut Ui, shelf: &Shelf) {
    let theme = tokens(ui.ctx());
    let usable: Vec<_> = shelf
        .services
        .iter()
        .filter(|s| s.access.usable())
        .collect();
    let waiting = shelf.services.len() - usable.len();
    // Wrapped: a row wider than the column would widen the whole page
    // under the side panel.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        if chip(
            ui,
            l("Tous les services", "All services"),
            app.explore.scope.is_none(),
        ) {
            app.explore.scope = None;
        }
        for source in &usable {
            if service_chip(app, ui, source, app.explore.scope == Some(source.id)) {
                app.explore.scope = Some(source.id);
                app.explore.trail.clear();
            }
        }
        if waiting > 0 {
            ui.add_space(6.0);
            let text = match (lang(), waiting) {
                (Lang::Fr, 1) => "1 service à autoriser".to_string(),
                (Lang::Fr, n) => format!("{n} services à autoriser"),
                (Lang::En, 1) => "1 service to authorize".to_string(),
                (Lang::En, n) => format!("{n} services to authorize"),
            };
            let link = Button::new(text).xsmall().style(&button_styles::Ghost);
            if ui.add(link).clicked() {
                app.view = View::Services;
            }
        }
    });
    let kinds: Vec<Kind> = Kind::SEARCHED
        .into_iter()
        .filter(|kind| {
            usable
                .iter()
                .filter(|s| app.explore.scope.is_none_or(|id| id == s.id))
                .any(|s| s.kinds.contains(kind))
        })
        .collect();
    if app.explore.kind.is_some_and(|k| !kinds.contains(&k)) {
        app.explore.kind = None;
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        if chip(ui, l("Tout", "All"), app.explore.kind.is_none()) {
            app.explore.kind = None;
        }
        for kind in kinds {
            if chip(ui, kind.plural(), app.explore.kind == Some(kind)) {
                app.explore.kind = Some(kind);
                app.explore.trail.clear();
            }
        }
        if !shelf.ready {
            ui.add_space(8.0);
            ui.add(
                Label::new(l(
                    "Lecture des services des enceintes…",
                    "Reading the speakers' services…",
                ))
                .font(TextRole::Caption)
                .color(theme.muted_foreground),
            );
        }
    });
}

/// A service's chip, its logo where a chip's icon goes. The button
/// tints its icon in one colour, so it holds the place with an empty
/// picture and the logo is painted over it.
fn service_chip(app: &App, ui: &mut Ui, source: &Source, selected: bool) -> bool {
    const LOGO: f32 = 14.0;
    let response = ui.add(
        Button::new(source.name.as_str())
            .xsmall()
            .style(&button_styles::Ghost)
            .selected(selected)
            .icon(egui::Image::from_bytes("bytes://vide.png", EMPTY_PNG))
            .icon_size(LOGO),
    );
    let padding =
        fastframe_ui::look(ui.ctx()).shape().controls.paddings[fastframe_ui::Size::XSmall];
    let rect = egui::Rect::from_min_size(
        pos2(
            response.rect.left() + padding,
            response.rect.center().y - LOGO / 2.0,
        ),
        Vec2::splat(LOGO),
    );
    app.logos.paint(ui, source.id, rect);
    response.clicked()
}

/// A transparent pixel.
const EMPTY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x00, 0x02, 0x00,
    0x00, 0x05, 0x00, 0x01, 0x7a, 0x5e, 0xab, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
    0xae, 0x42, 0x60, 0x82,
];

/// Sends the search a moment after the typing stops, or at once on Enter.
fn send_search(app: &mut App, ctx: &egui::Context, now: bool) {
    let reachable = app
        .shelf
        .services
        .iter()
        .filter(|s| s.access.usable())
        .map(|s| s.id)
        .collect();
    let wanted = (
        app.explore.term.trim().to_string(),
        app.explore.scope,
        app.explore.kind,
        reachable,
    );
    if app.explore.sent.as_ref() == Some(&wanted) || !app.shelf.ready {
        return;
    }
    let quiet = app.explore.edited.elapsed() > Duration::from_millis(350);
    if now || quiet {
        app.library.ask(Ask::Search {
            term: wanted.0.clone(),
            scope: wanted.1,
            kind: wanted.2,
        });
        app.explore.sent = Some(wanted);
    } else {
        ctx.request_repaint_after(Duration::from_millis(120));
    }
}

/// The empty view: the services ready to browse, one line each.
fn start(app: &mut App, ui: &mut Ui, shelf: &Shelf) {
    let theme = tokens(ui.ctx());
    ui.add_space(14.0);
    if !shelf.ready {
        spinner(ui);
        return;
    }
    ui.add(Label::new(l("Parcourir un service", "Browse a service")).font(TextRole::Headline));
    ui.add_space(6.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    for source in shelf.services.iter().filter(|s| s.access.usable()) {
        let kinds: Vec<&str> = source.kinds.iter().map(|k| k.plural()).collect();
        let subtitle = capitalized(&kinds.join(", ").to_lowercase());
        let logo = app.logos.uri(source.id);
        let shown = line(
            ui,
            &Line {
                lead: None,
                art: logo.as_deref(),
                icon: Icon::Services,
                title: &source.name,
                subtitle: &subtitle,
                opens: true,
                ..Line::default()
            },
        );
        if shown.response.clicked() {
            open(app, source.id, &root(&source.name));
        }
    }
    ui.add_space(14.0);
    let waiting = shelf.services.iter().filter(|s| !s.access.usable()).count();
    if waiting > 0 || shelf.error.is_some() {
        let text = match (lang(), waiting) {
            (Lang::Fr, 0) => "Les services n'ont pas pu être lus".to_string(),
            (Lang::Fr, 1) => "1 autre service attend votre autorisation".to_string(),
            (Lang::Fr, n) => format!("{n} autres services attendent votre autorisation"),
            (Lang::En, 0) => "The services couldn't be read".to_string(),
            (Lang::En, 1) => "1 other service needs your authorization".to_string(),
            (Lang::En, n) => format!("{n} other services need your authorization"),
        };
        let size = egui::vec2(ui.available_width(), 32.0);
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            ui.add(
                Label::new(text)
                    .font(TextRole::Subheadline)
                    .color(theme.muted_foreground),
            );
            let open = Button::new(l("Gérer les services", "Manage services"))
                .small()
                .style(&button_styles::Ghost);
            if ui.add(open).clicked() {
                app.view = View::Services;
            }
        });
    }
}

fn root(name: &str) -> Entry {
    Entry {
        id: "root".into(),
        title: name.to_string(),
        container: true,
        ..Entry::default()
    }
}

/// Each service's answer time: the view's status line.
fn status_line(ui: &mut Ui, shelf: &Shelf, batches: &[&Batch]) {
    let theme = tokens(ui.ctx());
    let mut per_service: Vec<(u32, u32, usize, bool)> = Vec::new();
    for batch in batches {
        match per_service.iter_mut().find(|(id, ..)| *id == batch.service) {
            Some(entry) => {
                entry.1 = entry.1.max(batch.millis);
                entry.2 += batch.entries.len();
                entry.3 |= batch.error.is_some();
            }
            None => per_service.push((
                batch.service,
                batch.millis,
                batch.entries.len(),
                batch.error.is_some(),
            )),
        }
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(14.0, 2.0);
        for (id, millis, count, failed) in per_service {
            let name = shelf
                .service(id)
                .map(|s| s.name.clone())
                .unwrap_or_default();
            let (text, color) = if failed && count == 0 {
                (
                    format!("{name} · {}", l("erreur", "error")),
                    theme.danger.background,
                )
            } else {
                (format!("{name} {millis} ms"), theme.muted_foreground)
            };
            ui.label(egui::RichText::new(text).font(mono(10.0)).color(color));
        }
        if shelf.search.pending > 0 {
            spinner(ui);
        }
    });
}

/// "Trier : Pertinence", a menu of the orders.
fn sort_menu(app: &mut App, ui: &mut Ui) {
    ui.add(
        fastframe_ui::Picker::new("tri", &mut app.explore.sort)
            .items(Sort::ALL.map(|sort| (sort, sort.name())))
            .title_prefix(l("Trier : ", "Sort: "))
            .style(&fastframe_ui::picker_styles::Menu)
            .xsmall(),
    );
}

fn results(app: &mut App, ui: &mut Ui, shelf: &Shelf) {
    let theme = tokens(ui.ctx());
    let search = &shelf.search;
    let current = search.term == app.explore.term.trim()
        && search.scope == app.explore.scope
        && search.kind == app.explore.kind;
    let batches: Vec<&Batch> = if current {
        search.batches.iter().map(|b| b.as_ref()).collect()
    } else {
        Vec::new()
    };
    ui.horizontal(|ui| {
        // Room left for the sort menu at the right.
        let room = (ui.available_width() - 200.0).max(120.0);
        ui.vertical(|ui| {
            ui.set_max_width(room);
            status_line(ui, shelf, &batches);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(RIGHT_EDGE);
            sort_menu(app, ui);
        });
    });
    ui.add_space(4.0);
    if current && search.pending == 0 && batches.iter().all(|b| b.entries.is_empty()) {
        let errors: Vec<&str> = batches.iter().filter_map(|b| b.error.as_deref()).collect();
        ui.add_space(16.0);
        ui.add(Label::new(l("Rien trouvé", "Nothing found")).font(TextRole::Headline));
        let hint = if errors.is_empty() {
            l(
                "Essayez moins de mots, ou un autre service.",
                "Try fewer words, or another service.",
            )
            .to_string()
        } else {
            errors.join(" · ")
        };
        ui.add(
            Label::new(hint)
                .font(TextRole::Subheadline)
                .color(theme.muted_foreground),
        );
        return;
    }
    let accounts = Arc::clone(&app.accounts);
    // Entries of each kind, taking from each service in turn so that
    // "every service" mixes them rather than lists one after the other.
    let mut sections: Vec<(Kind, Vec<(u32, &Entry)>)> = Vec::new();
    for kind in Kind::SEARCHED {
        if app.explore.kind.is_some_and(|k| k != kind) {
            continue;
        }
        let mut lists: Vec<(u32, &Vec<Entry>)> = batches
            .iter()
            .filter(|b| b.kind == kind)
            .map(|b| (b.service, &b.entries))
            .collect();
        lists.sort_by_key(|(id, _)| shelf.services.iter().position(|s| s.id == *id));
        let mut merged = Vec::new();
        let longest = lists.iter().map(|(_, e)| e.len()).max().unwrap_or(0);
        for index in 0..longest {
            for (id, entries) in &lists {
                if let Some(entry) = entries.get(index) {
                    merged.push((*id, entry));
                }
            }
        }
        app.explore.sort.apply(&mut merged);
        if !merged.is_empty() {
            sections.push((kind, merged));
        }
    }
    let wide = app.explore.kind.is_none();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("resultats")
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (kind, entries) in sections {
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add(Label::new(kind.plural()).font(TextRole::Headline));
                    if wide && entries.len() > 6 {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            // Ends where the lines' chevrons end, clear of
                            // the scroll bar.
                            ui.add_space(RIGHT_EDGE);
                            let more = Button::new(l("Voir plus", "See more"))
                                .xsmall()
                                .style(&button_styles::Ghost);
                            if ui.add(more).clicked() {
                                app.explore.kind = Some(kind);
                            }
                        });
                    }
                });
                ui.add_space(4.0);
                let shown = if wide { 6 } else { entries.len() };
                for (service, entry) in entries.into_iter().take(shown) {
                    let look = Look {
                        tagged: true,
                        ..Look::default()
                    };
                    entry_line(app, ui, shelf, &accounts, service, entry, &look);
                }
            }
            ui.add_space(24.0);
        });
}

/// How a line shows its entry.
#[derive(Default)]
struct Look<'a> {
    /// The service's name at the right, for mixed results.
    tagged: bool,
    /// The track's place on the album, instead of its cover.
    number: Option<u32>,
    /// Left out of the subtitle: the album's artist, the album itself.
    artist: Option<&'a str>,
    album: bool,
}

/// One entry: a click opens a folder, the buttons play or queue it.
fn entry_line(
    app: &mut App,
    ui: &mut Ui,
    shelf: &Shelf,
    accounts: &HashMap<u32, Account>,
    service: u32,
    entry: &Entry,
    look: &Look,
) {
    let playable = Playable::entry(entry, service, accounts, View::Explore);
    // Out of reach, nothing plays: the menu keeps the link and the pages.
    let buttons = line_buttons();
    let actions: &[(Icon, &str, Act)] = match &playable {
        _ if !app.model.live() => &[],
        Some(p) if catalog::playing(&p.item.uri) == Playing::Stream => &buttons[..1],
        Some(_) => &buttons,
        None => &[],
    };
    let artist = match look.artist {
        Some(shown)
            if crate::widgets::fold(shown).starts_with(&crate::widgets::fold(&entry.subtitle)) =>
        {
            ""
        }
        _ => entry.subtitle.as_str(),
    };
    let album = if look.album { "" } else { entry.album.as_str() };
    let subtitle = match (artist.is_empty(), album.is_empty()) {
        (false, false) => format!("{artist} · {album}"),
        (false, true) => artist.to_string(),
        (true, _) => album.to_string(),
    };
    let tag = if look.tagged {
        shelf
            .service(service)
            .map(|s| s.name.clone())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let logo = look.tagged.then(|| app.logos.uri(service)).flatten();
    let shown = line(
        ui,
        &Line {
            lead: look.number.map(|n| n.to_string()),
            art: entry.art.as_deref(),
            icon: kind_icon(entry.kind),
            title: &entry.title,
            subtitle: &subtitle,
            tag: &tag,
            tag_logo: logo.as_deref(),
            figure: entry.duration.map(clock).unwrap_or_default(),
            actions,
            menu: playable.is_some(),
            opens: entry.container,
            // An album's tracks share its sleeve; an artist's best tracks each show theirs.
            cover: !look.album,
            ..Line::default()
        },
    );
    let Some(playable) = playable else {
        if shown.response.clicked() && entry.container {
            open(app, service, entry);
        }
        return;
    };
    actions::attach(app, &shown, &playable);
    if let Some(act) = shown.action {
        app.act(playable.item, act);
    } else if shown.response.clicked() && entry.container {
        open(app, service, entry);
    } else if shown.response.double_clicked() {
        app.act(playable.item, Act::Play);
    }
}

fn kind_icon(kind: Kind) -> Icon {
    match kind {
        Kind::Track => Icon::Track,
        Kind::Album => Icon::Disc,
        Kind::Artist => Icon::Artist,
        Kind::Playlist => Icon::Playlist,
        Kind::Stream | Kind::Program => Icon::Radio,
        Kind::Podcast => Icon::Podcast,
        Kind::Folder => Icon::Open,
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Track => l("Titre", "Track"),
        Kind::Album => l("Album", "Album"),
        Kind::Artist => l("Artiste", "Artist"),
        Kind::Playlist => l("Playlist", "Playlist"),
        Kind::Stream => l("Radio", "Radio"),
        Kind::Program => l("Émission", "Show"),
        Kind::Podcast => l("Podcast", "Podcast"),
        Kind::Folder => l("Dossier", "Folder"),
    }
}

/// Goes into a folder.
fn open(app: &mut App, service: u32, entry: &Entry) {
    app.explore.trail.push((service, entry.clone()));
    app.explore.all_tracks = false;
    app.explore.asked = None;
    app.explore.to_top = true;
}

/// Asks for a folder unless it is kept or already asked for.
fn want(app: &mut App, shelf: &Shelf, place: &Place) {
    // Before the services are read, there is no one to ask yet.
    if shelf.ready
        && !shelf.folders.contains_key(place)
        && app.explore.asked.as_ref() != Some(place)
    {
        app.library.ask(Ask::Browse {
            service: place.0,
            id: place.1.clone(),
        });
        app.explore.asked = Some(place.clone());
    }
}

/// Back one level: to the folder above, or to the results.
fn back(app: &mut App, ui: &mut Ui) {
    let trail = &app.explore.trail;
    let to_view = app.explore.return_to.filter(|_| trail.len() == 1);
    let label = if trail.len() > 1 {
        trail[trail.len() - 2].1.title.clone()
    } else if let Some(view) = to_view {
        match view {
            View::History => l("Historique", "History"),
            _ => l("En cours", "Now Playing"),
        }
        .to_string()
    } else if app.explore.term.trim().is_empty() {
        l("Explorer", "Explore").to_string()
    } else {
        match lang() {
            Lang::Fr => format!("Résultats pour « {} »", app.explore.term.trim()),
            Lang::En => format!("Results for “{}”", app.explore.term.trim()),
        }
    };
    let theme = tokens(ui.ctx());
    let button = Button::new(label)
        .xsmall()
        .style(&button_styles::Ghost)
        .icon(Icon::Back.image(theme.muted_foreground, 14.0))
        .tooltip(l("Retour (Échap)", "Back (Esc)"));
    let escape = !ui.ctx().egui_wants_keyboard_input()
        && !app.launcher_open
        && ui.input(|i| i.key_pressed(egui::Key::Escape));
    if ui.add(button).clicked() || escape {
        app.explore.trail.pop();
        app.explore.all_tracks = false;
        app.explore.asked = None;
        if let Some(view) = to_view {
            app.explore.return_to = None;
            app.view = view;
        }
    }
}

/// A folder of a service: its header, then what it holds.
fn folder(app: &mut App, ui: &mut Ui, shelf: &Shelf) {
    let theme = tokens(ui.ctx());
    let Some((service, open)) = app.explore.trail.last().cloned() else {
        return;
    };
    let place = (service, open.id.clone());
    want(app, shelf, &place);
    ui.add_space(6.0);
    back(app, ui);
    if app.explore.trail.is_empty() {
        return;
    }
    let kept = shelf.folders.get(&place).cloned();
    let page = kept.as_ref().and_then(|f| f.page.as_ref());
    let accounts = Arc::clone(&app.accounts);
    let mut scroll = egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt(("dossier", service, &open.id));
    if std::mem::take(&mut app.explore.to_top) {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    scroll.show(ui, |ui| {
        ui.add_space(12.0);
        hero(app, ui, shelf, service, &open, kept.as_deref());
        ui.add_space(20.0);
        let Some(kept) = &kept else {
            return;
        };
        if let Some(error) = &kept.error {
            ui.add(
                Label::new(error.as_str())
                    .font(TextRole::Subheadline)
                    .color(theme.danger.background),
            );
            if ui
                .add(Button::new(l("Réessayer", "Try again")).small())
                .clicked()
            {
                app.library.ask(Ask::Browse {
                    service,
                    id: open.id.clone(),
                });
            }
            return;
        }
        let Some(page) = page else {
            spinner(ui);
            return;
        };
        ui.spacing_mut().item_spacing.y = 0.0;
        if open.kind == Kind::Artist {
            artist(app, ui, shelf, &accounts, service, &open, &page.entries);
        } else if is_shelf_of_albums(&page.entries) {
            tiles(app, ui, &accounts, service, &page.entries, None);
        } else {
            let album = open.kind == Kind::Album;
            for (index, entry) in page.entries.iter().enumerate() {
                let look = Look {
                    number: album.then(|| entry.number.unwrap_or(index as u32 + 1)),
                    artist: album.then_some(open.subtitle.as_str()),
                    album,
                    ..Look::default()
                };
                entry_line(app, ui, shelf, &accounts, service, entry, &look);
            }
        }
        ui.add_space(24.0);
    });
}

/// A folder that only holds albums shows them as sleeves.
fn is_shelf_of_albums(entries: &[Entry]) -> bool {
    entries.len() >= 4 && entries.iter().all(|e| e.kind == Kind::Album)
}

/// The folder's sleeve, name and figures, and what to do with it.
fn hero(
    app: &mut App,
    ui: &mut Ui,
    shelf: &Shelf,
    service: u32,
    open: &Entry,
    kept: Option<&crate::library::Folder>,
) {
    let theme = tokens(ui.ctx());
    let side = 168.0;
    let entries: &[Entry] = kept
        .and_then(|f| f.page.as_ref())
        .map_or(&[], |p| p.entries.as_slice());
    // The figures under the name: who, how many, how long, where.
    let mut figures: Vec<String> = Vec::new();
    if !open.subtitle.is_empty() {
        figures.push(open.subtitle.clone());
    }
    let tracks = entries.iter().filter(|e| e.kind == Kind::Track).count();
    if tracks > 0 && open.kind != Kind::Artist {
        figures.push(match (lang(), tracks) {
            (Lang::Fr, 1) => "1 titre".into(),
            (Lang::Fr, n) => format!("{n} titres"),
            (Lang::En, 1) => "1 track".into(),
            (Lang::En, n) => format!("{n} tracks"),
        });
        let seconds: u32 = entries.iter().filter_map(|e| e.duration).sum();
        if seconds > 0 {
            figures.push(length(seconds));
        }
    }
    if let Some(source) = shelf.service(service) {
        figures.push(source.name.clone());
    }
    let accounts = Arc::clone(&app.accounts);
    let playable = Playable::entry(open, service, &accounts, View::Explore);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), side),
        Layout::left_to_right(Align::Max),
        |ui| {
            let fallback = kind_icon(open.kind);
            crate::widgets::cover(ui, open.art.as_deref(), fallback, side, 10);
            ui.add_space(20.0);
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width() - SCROLL_GUTTER);
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    egui::RichText::new(kind_name(open.kind))
                        .font(fastframe_fonts::Weight::Medium.font_id(12.0))
                        .color(theme.muted_foreground),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&open.title)
                            .font(fastframe_fonts::Weight::SemiBold.font_id(26.0))
                            .color(theme.foreground),
                    )
                    .wrap(),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(figures.join(" · "))
                            .font(fastframe_fonts::Weight::Regular.font_id(13.0))
                            .color(theme.muted_foreground),
                    )
                    .truncate(),
                );
                if let (Some(playable), Some(group)) = (playable, app.selected.clone()) {
                    let item = playable.item.clone();
                    // Each button turns until the players take the order.
                    let starting = app.model.busy(&format!("track:{group}"));
                    let queueing = app.model.busy(&format!("queue:{group}"));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let play = Button::new(l("Tout lire", "Play all"))
                            .small()
                            .role(ButtonRole::Primary)
                            .icon(Icon::Play.image(theme.primary.foreground, 12.0))
                            .loading(starting);
                        let live = app.model.live();
                        if ui.add_enabled(live, play).clicked() {
                            app.act(item.clone(), Act::Play);
                        }
                        let add = Button::new(l("Ajouter à la file", "Add to queue"))
                            .small()
                            .icon(Icon::AddToQueue.image(theme.foreground, 14.0))
                            .loading(queueing);
                        if ui.add_enabled(live, add).clicked() {
                            app.act(item, Act::AddToQueue);
                        }
                        let more =
                            icon_button(ui, Icon::More, l("Plus d'actions", "More actions"), false);
                        egui::Popup::menu(&more).show(|ui| actions::menu(app, ui, &playable));
                    });
                }
            });
        },
    );
}

/// An artist: their best tracks, the rest of what the service lists
/// (a radio, say), then their albums as sleeves.
fn artist(
    app: &mut App,
    ui: &mut Ui,
    shelf: &Shelf,
    accounts: &HashMap<u32, Account>,
    service: u32,
    open: &Entry,
    entries: &[Entry],
) {
    // The service's own list of their best tracks when it has one,
    // else a search of their name.
    let top = entries
        .iter()
        .find(|e| e.container && e.id.to_lowercase().contains("toptracks"));
    let place = match top {
        Some(top) => (service, top.id.clone()),
        None => (service, artist_tracks_id(&open.title)),
    };
    if shelf.ready
        && !shelf.folders.contains_key(&place)
        && app.explore.asked_top.as_ref() != Some(&place)
    {
        app.library.ask(match top {
            Some(top) => Ask::Browse {
                service,
                id: top.id.clone(),
            },
            None => Ask::ArtistTracks {
                service,
                name: open.title.clone(),
            },
        });
        app.explore.asked_top = Some(place.clone());
    }
    let tracks: Vec<Entry> = shelf
        .folders
        .get(&place)
        .and_then(|f| f.page.as_ref())
        .map(|p| {
            p.entries
                .iter()
                .filter(|e| e.kind == Kind::Track)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if !tracks.is_empty() {
        let shown = if app.explore.all_tracks { 10 } else { 5 };
        section_title(ui, l("Titres populaires", "Popular tracks"), |ui| {
            if tracks.len() > 5 {
                let label = if app.explore.all_tracks {
                    l("Afficher moins", "Show less")
                } else {
                    l("Afficher plus", "Show more")
                };
                let more = Button::new(label).xsmall().style(&button_styles::Ghost);
                if ui.add(more).clicked() {
                    app.explore.all_tracks = !app.explore.all_tracks;
                }
            }
        });
        for (index, entry) in tracks.iter().take(shown).enumerate() {
            let look = Look {
                number: Some(index as u32 + 1),
                artist: Some(open.title.as_str()),
                ..Look::default()
            };
            entry_line(app, ui, shelf, accounts, service, entry, &look);
        }
        ui.add_space(20.0);
    }
    let others: Vec<&Entry> = entries
        .iter()
        .filter(|e| e.kind != Kind::Album && Some(*e) != top)
        .collect();
    for entry in others {
        entry_line(app, ui, shelf, accounts, service, entry, &Look::default());
    }
    let albums: Vec<Entry> = entries
        .iter()
        .filter(|e| e.kind == Kind::Album)
        .cloned()
        .collect();
    if !albums.is_empty() {
        ui.add_space(20.0);
        section_title(ui, l("Albums", "Albums"), |_| {});
        tiles(app, ui, accounts, service, &albums, Some(&open.title));
    }
}

fn section_title(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add(Label::new(title).font(TextRole::Headline));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(RIGHT_EDGE);
            right(ui);
        });
    });
    ui.add_space(6.0);
}

/// Albums as sleeves in rows: a click opens one, the button on the
/// sleeve plays it.
fn tiles(
    app: &mut App,
    ui: &mut Ui,
    accounts: &HashMap<u32, Account>,
    service: u32,
    albums: &[Entry],
    artist: Option<&str>,
) {
    let theme = tokens(ui.ctx());
    let gap = 20.0;
    let width = ui.available_width() - SCROLL_GUTTER;
    let columns = ((width + gap) / (150.0 + gap)).floor().max(2.0);
    let side = ((width + gap) / columns - gap).floor();
    let height = side + 48.0;
    for row in albums.chunks(columns as usize) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, height + 12.0), egui::Sense::hover());
        for (index, album) in row.iter().enumerate() {
            let x = rect.left() + index as f32 * (side + gap);
            let tile = egui::Rect::from_min_size(pos2(x, rect.top()), vec2(side, height));
            let response = ui.interact(
                tile,
                ui.scope_id().with(("pochette", &album.id)),
                egui::Sense::click(),
            );
            let mut sleeve = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(egui::Rect::from_min_size(tile.min, Vec2::splat(side))),
            );
            crate::widgets::cover(&mut sleeve, album.art.as_deref(), Icon::Disc, side, 8);
            let painter = ui.painter();
            // Qobuz gives "Artist - 4 Sep 2001": under the artist's
            // page, the date says more.
            let detail = match artist {
                Some(name) => album
                    .subtitle
                    .strip_prefix(name)
                    .map(|rest| rest.trim_start_matches(" - ").to_string())
                    .unwrap_or_else(|| album.subtitle.clone()),
                None => album.subtitle.clone(),
            };
            let title = crate::widgets::one_line(
                ui,
                &album.title,
                fastframe_fonts::Weight::Medium.font_id(13.0),
                theme.foreground,
                side,
            );
            painter.galley(pos2(x, tile.top() + side + 10.0), title, theme.foreground);
            let detail = crate::widgets::one_line(
                ui,
                &detail,
                fastframe_fonts::Weight::Regular.font_id(12.0),
                theme.muted_foreground,
                side,
            );
            painter.galley(
                pos2(x, tile.top() + side + 28.0),
                detail,
                theme.muted_foreground,
            );
            let playable = Playable::entry(album, service, accounts, View::Explore);
            if let Some(playable) = &playable {
                egui::Popup::context_menu(&response).show(|ui| actions::menu(app, ui, playable));
            }
            let mut played = false;
            if response.hovered()
                && let Some(item) = playable.map(|p| p.item)
            {
                let spot = egui::Rect::from_min_size(
                    pos2(x + side - 44.0, tile.top() + side - 44.0),
                    Vec2::splat(36.0),
                );
                let mut button = ui.new_child(egui::UiBuilder::new().max_rect(spot));
                let play = Button::icon_only(Icon::Play.image(theme.primary.foreground, 14.0))
                    .small()
                    .role(ButtonRole::Primary)
                    .rounded(fastframe_ui::Rounded::Full)
                    .tooltip(l("Lire l'album", "Play album"));
                if button.add(play).clicked() {
                    app.act(item, Act::Play);
                    played = true;
                }
            }
            if response.clicked() && !played {
                open(app, service, album);
            }
        }
    }
}
