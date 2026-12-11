//! The launcher (⌘K): type a few letters to play a favourite, a playlist
//! or something heard earlier, to go to a room, or to run a command. A
//! room's name among the words plays there: "fip salon".

use egui::{Key, KeyboardShortcut, Modifiers};
use fastframe_ui::{Command as Palette, CommandDialog, CommandGroup, CommandItem, tokens};

use crate::app::{App, View};
use crate::catalog;
use crate::engine::{Command, Group, Playback};
use crate::history::Heard;
use crate::i18n::{Lang, l, lang};
use crate::icons::Icon;
use crate::sonos::Item;
use crate::widgets::{fold, matches};

/// What a launcher line does.
#[derive(Clone)]
enum Launch {
    Select(String),
    Play(String, Item),
    Toggle,
    Next,
    Previous,
    PauseAll,
    View(View),
    Search(String),
    Mini,
    Scene(usize),
}

/// A line of the launcher: its label, its icon, what it does.
type Line = (String, Icon, Launch);

/// The room a word of the query names, and the other words.
fn split_room<'a>(words: &[&'a str], groups: &'a [Group]) -> (Option<&'a Group>, Vec<&'a str>) {
    for (index, word) in words.iter().enumerate() {
        let word = fold(word);
        if word.chars().count() < 3 {
            continue;
        }
        let found = groups.iter().find(|g| {
            g.rooms.iter().any(|r| {
                fold(&r.name)
                    .split_whitespace()
                    .any(|part| part.starts_with(&word))
            })
        });
        if let Some(group) = found {
            let rest = words
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .map(|(_, w)| *w)
                .collect();
            return (Some(group), rest);
        }
    }
    (None, words.to_vec())
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let theme = tokens(ctx);
    let query = app.launcher_query.clone();
    let words: Vec<&str> = query.split_whitespace().collect();
    let groups = app.model.groups.clone();
    let (room, words) = split_room(&words, &groups);
    let folded: Vec<String> = words.iter().map(|w| fold(w)).collect();
    let target = room.map(|g| g.id.clone()).or_else(|| app.selected.clone());
    let target_name = room.map(Group::name);
    let limit = if words.is_empty() { 5 } else { 8 };

    let mut sections: Vec<(&str, Vec<Line>)> = Vec::new();
    let in_room = |title: &str| match &target_name {
        Some(name) => format!("{title}  →  {name}"),
        None => title.to_string(),
    };

    if let Some(target) = &target {
        let mut playable = Vec::new();
        for item in app.model.favorites.iter().chain(app.model.playlists.iter()) {
            if matches(&format!("{} {}", item.title, item.description), &folded) {
                playable.push((
                    in_room(&item.title),
                    if catalog::playing(&item.uri) == catalog::Playing::Stream {
                        Icon::Radio
                    } else {
                        Icon::Playlist
                    },
                    Launch::Play(target.clone(), item.clone()),
                ));
            }
        }
        playable.truncate(limit);
        sections.push((l("Favoris", "Favorites"), playable));

        let accounts = std::sync::Arc::clone(&app.accounts);
        let mut heard = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for entry in app.model.history.iter() {
            if entry.heard == Heard::Aired || !seen.insert((&entry.title, &entry.artist)) {
                continue;
            }
            if !matches(&format!("{} {}", entry.title, entry.artist), &folded) {
                continue;
            }
            let item = catalog::from_address(
                &entry.uri,
                &entry.title,
                &entry.artist,
                entry.art.as_deref(),
                &accounts,
            );
            let title = if entry.artist.is_empty() {
                entry.title.clone()
            } else {
                format!("{} · {}", entry.title, entry.artist)
            };
            let icon = if entry.heard == Heard::Station {
                Icon::Radio
            } else {
                Icon::History
            };
            heard.push((in_room(&title), icon, Launch::Play(target.clone(), item)));
            if heard.len() == limit {
                break;
            }
        }
        sections.push((l("Écouté récemment", "Recently played"), heard));
    }

    let scenes: Vec<Line> = app
        .scenes
        .iter()
        .enumerate()
        // "scène" and "scene" fold to the same word, so either finds them.
        .filter(|(_, scene)| matches(&format!("scene {}", scene.name), &folded))
        .map(|(index, scene)| {
            (
                format!(
                    "{} {}  ·  {}",
                    l("Scène", "Scene"),
                    scene.name,
                    scene.summary(&groups)
                ),
                Icon::Speaker,
                Launch::Scene(index),
            )
        })
        .collect();
    sections.push((l("Scènes", "Scenes"), scenes));

    let rooms: Vec<_> = groups
        .iter()
        .filter(|g| {
            words.is_empty() && room.is_none() || matches(&g.name(), &folded) && !words.is_empty()
        })
        .map(|g| {
            let playing = if g.playback == Playback::Playing {
                format!("  ·  {}", g.now.title)
            } else {
                String::new()
            };
            (
                match lang() {
                    Lang::Fr => format!("Aller à {}{playing}", g.name()),
                    Lang::En => format!("Go to {}{playing}", g.name()),
                },
                Icon::Speaker,
                Launch::Select(g.id.clone()),
            )
        })
        .collect();
    sections.push((l("Pièces", "Rooms"), rooms));

    let playing = app.group().is_some_and(|g| g.playback == Playback::Playing);
    // Each command is found by its words in either language.
    let commands: Vec<Line> = [
        (
            if playing {
                ("Pause", "Pause")
            } else {
                ("Lecture", "Play")
            },
            Icon::Play,
            Launch::Toggle,
        ),
        (("Titre suivant", "Next track"), Icon::Next, Launch::Next),
        (
            ("Titre précédent", "Previous track"),
            Icon::Previous,
            Launch::Previous,
        ),
        (
            ("Tout mettre en pause", "Pause all"),
            Icon::Pause,
            Launch::PauseAll,
        ),
        (
            ("Explorer les services", "Explore services"),
            Icon::Search,
            Launch::View(View::Explore),
        ),
        (
            ("Historique", "History"),
            Icon::History,
            Launch::View(View::History),
        ),
        (
            ("Services", "Services"),
            Icon::Services,
            Launch::View(View::Services),
        ),
        (
            ("Réglages", "Settings"),
            Icon::Settings,
            Launch::View(View::Settings),
        ),
        (("Mini-lecteur", "Mini player"), Icon::Mini, Launch::Mini),
    ]
    .into_iter()
    .filter(|((fr, en), ..)| matches(&format!("{fr} {en}"), &folded))
    .map(|((fr, en), icon, launch)| (l(fr, en).to_string(), icon, launch))
    .collect();
    sections.push((l("Commandes", "Commands"), commands));

    let term = words.join(" ");
    if !term.is_empty() {
        sections.push((
            l("Services", "Services"),
            vec![(
                match lang() {
                    Lang::Fr => format!("Chercher « {term} » dans les services"),
                    Lang::En => format!("Search services for “{term}”"),
                },
                Icon::Search,
                Launch::Search(term.clone()),
            )],
        ));
    }

    let sections: Vec<_> = sections
        .into_iter()
        .filter(|(_, l)| !l.is_empty())
        .collect();
    let mut palette = Palette::new("lanceur")
        .placeholder(l(
            "Favori, pièce, commande… « fip salon » lance FIP dans le Salon",
            "Favorite, room, command… “fip kitchen” plays FIP in the Kitchen",
        ))
        .filterable(false)
        .highlight_matches(false)
        .max_height(420.0)
        .empty_text(l("Rien ne correspond.", "No results."));
    for (heading, lines) in &sections {
        palette = palette.group(CommandGroup::new(*heading).items(lines.iter().map(
            |(label, icon, _)| {
                CommandItem::new(label.as_str()).icon(icon.image(theme.foreground, 16.0))
            },
        )));
    }
    let shortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::K);
    let Some(response) = CommandDialog::new(&mut app.launcher_open)
        .shortcut(shortcut)
        .width(560.0)
        .show(ctx, palette)
    else {
        app.launcher_query.clear();
        return;
    };
    if response.query != app.launcher_query {
        app.launcher_query = response.query.clone();
        ctx.request_repaint();
    }
    let Some(chosen) = response.confirmed else {
        return;
    };
    let Some((_, _, launch)) = sections
        .get(chosen.group)
        .and_then(|(_, lines)| lines.get(chosen.item))
        .cloned()
    else {
        return;
    };
    app.launcher_query.clear();
    run(app, ctx, launch);
}

fn run(app: &mut App, ctx: &egui::Context, launch: Launch) {
    match launch {
        Launch::Select(id) => {
            app.select(id);
            app.view = View::Playing;
        }
        Launch::Play(id, item) => {
            app.engine.send(Command::PlayItem(id.clone(), item));
            app.select(id);
        }
        Launch::Toggle => {
            if let Some(group) = app.group() {
                app.toggle(group);
            }
        }
        Launch::Next => {
            if let Some(id) = app.selected.clone() {
                app.engine.send(Command::Next(id));
            }
        }
        Launch::Previous => {
            if let Some(id) = app.selected.clone() {
                app.engine.send(Command::Previous(id));
            }
        }
        Launch::PauseAll => app.pause_all(),
        Launch::View(view) => app.view = view,
        Launch::Search(term) => {
            app.explore.look_up(&term);
            app.view = View::Explore;
        }
        Launch::Mini => app.toggle_mini(ctx),
        Launch::Scene(index) => app.apply_scene(index),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Room;

    fn group(id: &str, names: &[&str]) -> Group {
        let mut group = Group::alone(Room {
            uuid: id.into(),
            name: names[0].into(),
            ip: String::new(),
            speakers: 1,
            models: Vec::new(),
            volume: 0,
            mute: false,
            battery: None,
            sub: false,
            surrounds: false,
        });
        for name in &names[1..] {
            group.rooms.push(Room {
                name: (*name).into(),
                ..group.rooms[0].clone()
            });
        }
        group
    }

    #[test]
    fn a_room_among_the_words_is_where_it_plays() {
        let groups = [
            group("a", &["Salon"]),
            group("b", &["SdB Étage", "Bureau Flo"]),
        ];
        let (room, rest) = split_room(&["fip", "salon"], &groups);
        assert_eq!(room.map(|g| g.id.as_str()), Some("a"));
        assert_eq!(rest, ["fip"]);
        let (room, rest) = split_room(&["jazz", "etage"], &groups);
        assert_eq!(room.map(|g| g.id.as_str()), Some("b"));
        assert_eq!(rest, ["jazz"]);
        let (room, rest) = split_room(&["fip", "cultes"], &groups);
        assert!(room.is_none());
        assert_eq!(rest.len(), 2);
    }

    #[test]
    fn short_words_and_no_rooms_leave_the_query_whole() {
        let groups = [group("a", &["Salon"])];
        let (room, rest) = split_room(&["sa", "fip"], &groups);
        assert!(room.is_none(), "two letters name no room");
        assert_eq!(rest, ["sa", "fip"]);
        let (room, rest) = split_room(&["salon"], &[]);
        assert!(room.is_none());
        assert_eq!(rest, ["salon"]);
    }

    #[test]
    fn the_first_word_naming_a_room_wins() {
        let groups = [group("a", &["Salon"]), group("b", &["Bureau"])];
        let (room, rest) = split_room(&["bureau", "salon"], &groups);
        assert_eq!(room.map(|g| g.id.as_str()), Some("b"));
        assert_eq!(rest, ["salon"]);
    }
}
