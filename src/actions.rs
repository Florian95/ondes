//! What can be done with anything that plays, the same wherever it
//! shows (a search, a page, the history, the queue, the favourites,
//! what plays now): play it here or in another group, queue it, keep it
//! among the Sonos favourites, copy its link, see its artist or album.

use std::time::{Duration, Instant};

use egui::{Popup, Ui};

use crate::app::{App, Lookup, View};
use crate::catalog::{self, Playing};
use crate::engine::Command;
use crate::i18n::{Lang, l, lang};
use crate::smapi::{Entry, Kind};
use crate::sonos::Item;
use crate::widgets::{Act, LineResponse};

/// Something that plays, and what the menu needs to know about it.
#[derive(Clone, Debug)]
pub struct Playable {
    pub item: Item,
    /// Its service, and the service's own id: its link, its pages.
    pub service: Option<u32>,
    pub id: Option<String>,
    pub artist: String,
    pub album: String,
    /// The artist's and the album's ids in the service, when known.
    pub artist_id: Option<String>,
    pub album_id: Option<String>,
    /// A track of a group's queue, by its number there: it plays from
    /// the queue rather than being added again.
    pub queued: Option<(String, u32)>,
    /// Where going back from its artist or album returns.
    pub from: View,
}

impl Playable {
    /// A search or browse result, when it plays.
    pub fn entry(
        entry: &Entry,
        service: u32,
        accounts: &std::collections::HashMap<u32, catalog::Account>,
        from: View,
    ) -> Option<Self> {
        let account = catalog::account_for(accounts, service);
        let item = catalog::from_entry(entry, service, &account)?;
        let named = matches!(entry.kind, Kind::Track | Kind::Album);
        Some(Self {
            item,
            service: Some(service),
            id: Some(entry.id.clone()),
            artist: if named {
                entry.subtitle.clone()
            } else {
                String::new()
            },
            album: if entry.kind == Kind::Track {
                entry.album.clone()
            } else {
                String::new()
            },
            artist_id: entry.artist_id.clone(),
            album_id: entry.album_id.clone(),
            queued: None,
            from,
        })
    }

    /// A Sonos item: a favourite, a queued track, a line of the history.
    pub fn item(item: Item, from: View) -> Self {
        let (service, id) = catalog::service_item(&item.uri).unzip();
        Self {
            artist: item.artist.clone(),
            album: item.album.clone(),
            item,
            service,
            id,
            artist_id: None,
            album_id: None,
            queued: None,
            from,
        }
    }

    pub fn link(&self) -> Option<String> {
        self.id.as_deref().and_then(catalog::share_link)
    }

    fn playing(&self) -> Playing {
        catalog::playing(&self.item.uri)
    }
}

/// The favourite keeping `item`, by its id: empty while the players have
/// not listed it yet.
pub fn kept(app: &App, item: &Item) -> Option<String> {
    app.model
        .favorites
        .iter()
        .find(|f| catalog::same_place(&f.uri, &item.uri))
        .map(|f| f.id.clone())
}

/// Keeps `item` among the Sonos favourites, or lets it go.
pub fn toggle_favorite(app: &mut App, mut item: Item) {
    let Some(group) = app.selected.clone() else {
        return;
    };
    let command = match kept(app, &item) {
        // Kept a moment ago, not listed yet: nothing to remove by id.
        Some(id) if id.is_empty() => return,
        Some(id) => Command::RemoveFavorite(group, id),
        None => {
            if item.description.is_empty() {
                item.description = catalog::service_id(&item.uri)
                    .and_then(|id| app.shelf.service(id))
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
            }
            Command::AddFavorite(group, item)
        }
    };
    app.engine.send(command);
}

/// Plays it in `group`: a queued track from the queue, anything else
/// as chosen.
fn play(app: &mut App, playable: &Playable, group: &str) {
    let command = match &playable.queued {
        Some((queue, number)) if queue == group => Command::PlayTrack(group.to_string(), *number),
        _ => Command::PlayItem(group.to_string(), playable.item.clone()),
    };
    app.engine.send(command);
}

/// An artist or an album asked for by name, waiting for its track's
/// service to say which page it is.
#[derive(Clone)]
pub struct Opening {
    /// The track's address and title, which name it.
    pub uri: String,
    pub title: String,
    artist: String,
    album: String,
    art: Option<String>,
    to_album: bool,
    from: View,
    since: Instant,
}

/// How long a click on an artist or an album waits for the service
/// before searching for it instead.
const OPEN_WAIT: Duration = Duration::from_secs(3);

pub fn open_artist(app: &mut App, playable: &Playable) {
    open(app, playable, false);
}

pub fn open_album(app: &mut App, playable: &Playable) {
    open(app, playable, true);
}

fn open(app: &mut App, playable: &Playable, to_album: bool) {
    let known = if to_album {
        &playable.album_id
    } else {
        &playable.artist_id
    };
    if let (Some(service), Some(id)) = (playable.service, known) {
        go(
            app,
            playable_opening(playable, to_album),
            Some((service, id.clone())),
        );
        return;
    }
    app.opening = Some(playable_opening(playable, to_album));
    follow(app);
}

fn playable_opening(playable: &Playable, to_album: bool) -> Opening {
    Opening {
        uri: playable.item.uri.clone(),
        title: playable.item.title.clone(),
        artist: playable.artist.clone(),
        album: playable.album.clone(),
        art: playable.item.art.clone(),
        to_album,
        from: playable.from,
        since: Instant::now(),
    }
}

/// Opens the page asked for once the track's service says which it is,
/// or searches for it when the service cannot say or is slow. Called on
/// every frame.
pub fn follow(app: &mut App) {
    let Some(opening) = app.opening.clone() else {
        return;
    };
    let track = match app.track_entry(&opening.uri) {
        Lookup::Found(track) => Some(*track),
        Lookup::Waiting if opening.since.elapsed() < OPEN_WAIT => return,
        _ => None,
    };
    app.opening = None;
    let place = track.as_ref().and_then(|(service, entry)| {
        let id = if opening.to_album {
            entry.album_id.clone()
        } else {
            entry.artist_id.clone()
        };
        Some((*service, id?))
    });
    let mut opening = opening;
    if let Some((_, entry)) = &track
        && entry.art.is_some()
    {
        opening.art = entry.art.clone();
    }
    go(app, opening, place);
}

fn go(app: &mut App, opening: Opening, place: Option<(u32, String)>) {
    if opening.to_album {
        app.open_album(
            &opening.album,
            &opening.artist,
            opening.art.as_deref(),
            place,
            opening.from,
        );
    } else {
        app.open_artist(&opening.artist, place, opening.from);
    }
}

/// Whether the page of this line's artist or album is being asked for.
pub fn opening(app: &App, uri: &str, title: &str) -> bool {
    app.opening
        .as_ref()
        .is_some_and(|o| o.uri == uri && o.title == title)
}

/// A line's menu, from its "more" button and from a right click.
pub fn attach(app: &mut App, line: &LineResponse, playable: &Playable) {
    if let Some(more) = &line.more {
        Popup::menu(more)
            .id(line.menu_id)
            .show(|ui| menu(app, ui, playable));
    }
    Popup::context_menu(&line.response).show(|ui| menu(app, ui, playable));
}

/// Everything that can be done with `playable`.
pub fn menu(app: &mut App, ui: &mut Ui, playable: &Playable) {
    ui.set_min_width(220.0);
    let here = app.group().map(|g| (g.id.clone(), g.name()));
    let groups: Vec<(String, String)> = app
        .model
        .groups
        .iter()
        .map(|g| (g.id.clone(), g.name()))
        .collect();
    // Playing, queueing and keeping go through the players; the link and
    // the pages do not.
    let live = app.model.live();
    ui.add_enabled_ui(live, |ui| {
        if let Some((id, name)) = &here
            && ui
                .button(match lang() {
                    Lang::Fr => format!("Lire sur {name}"),
                    Lang::En => format!("Play on {name}"),
                })
                .clicked()
        {
            play(app, playable, id);
        }
        if groups.len() > 1 {
            ui.menu_button(l("Lire sur", "Play on"), |ui| {
                for (id, name) in &groups {
                    if ui.button(name).clicked() {
                        play(app, playable, id);
                    }
                }
            });
        }
        if let Some((group, number)) = &playable.queued {
            // Positions shift with each removal: one at a time.
            let free = !app.model.busy(&format!("queue:{group}"));
            if ui
                .add_enabled(
                    free,
                    egui::Button::new(l("Retirer de la file", "Remove from queue")),
                )
                .clicked()
            {
                app.engine
                    .send(Command::RemoveTrack(group.clone(), *number));
            }
        } else if here.is_some() && playable.playing() != Playing::Stream {
            if ui.button(l("Lire ensuite", "Play next")).clicked() {
                app.act(playable.item.clone(), Act::PlayNext);
            }
            if ui.button(l("Ajouter à la file", "Add to queue")).clicked() {
                app.act(playable.item.clone(), Act::AddToQueue);
            }
        }
        ui.separator();
        let label = if kept(app, &playable.item).is_some() {
            l("Retirer des favoris Sonos", "Remove from Sonos favorites")
        } else {
            l("Ajouter aux favoris Sonos", "Add to Sonos favorites")
        };
        let free = !app.model.busy("fav") && here.is_some();
        if ui.add_enabled(free, egui::Button::new(label)).clicked() {
            toggle_favorite(app, playable.item.clone());
        }
    });
    if let Some(link) = playable.link() {
        let service = playable
            .service
            .and_then(|id| app.shelf.service(id))
            .map(|s| format!(" {}", s.name))
            .unwrap_or_default();
        let copy = match lang() {
            Lang::Fr => format!("Copier le lien{service}"),
            Lang::En => format!("Copy{service} link"),
        };
        if ui.button(copy).clicked() {
            ui.ctx().copy_text(link);
            app.notice = Some((l("Lien copié", "Link copied").into(), Instant::now()));
        }
    }
    let track = playable.playing() == Playing::Track;
    let artist = !playable.artist.is_empty();
    let album = track && !playable.album.is_empty();
    if artist || album {
        ui.separator();
    }
    if artist && ui.button(l("Voir l'artiste", "Go to artist")).clicked() {
        open_artist(app, playable);
    }
    if album && ui.button(l("Voir l'album", "Go to album")).clicked() {
        open_album(app, playable);
    }
}
