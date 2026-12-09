//! The History view: what played, day by day, to play it again or, for
//! a song a radio aired, to look it up in a service.

use chrono::{DateTime, Datelike, Local, TimeZone};
use egui::{Align, Layout, Ui};
use fastframe_ui::{Input, Label, Picker, TextRole, picker_styles, tokens};

use crate::actions::{self, Playable};
use crate::app::{App, View};
use crate::catalog;
use crate::engine::{Command, service};
use crate::history::{Entry, Heard, rooms, rooms_label};
use crate::i18n::{Lang, l, lang};
use crate::icons::Icon;
use crate::widgets::{Act, LINE_HEIGHT, Line, chip, confirm_button, line, matches, words};

#[derive(Default)]
pub struct Journal {
    pub filter: String,
    /// Only what played in this room.
    pub room: Option<String>,
    /// The stats instead of the list, over this many days.
    pub stats: Option<u32>,
}

/// The weekday, `index` from Monday.
fn weekday_name(index: usize) -> &'static str {
    const FR: [&str; 7] = [
        "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche",
    ];
    const EN: [&str; 7] = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    l(FR[index], EN[index])
}

/// The month, `index` from January.
pub fn month_name(index: usize) -> &'static str {
    const FR: [&str; 12] = [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ];
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    l(FR[index], EN[index])
}

/// "8 décembre" in French, "December 8" in English.
pub fn day_month(day: u32, month0: usize) -> String {
    match lang() {
        Lang::Fr => format!("{day} {}", month_name(month0)),
        Lang::En => format!("{} {day}", month_name(month0)),
    }
}

/// "Aujourd'hui", "Hier", or "lundi 7 décembre".
fn day_name(day: DateTime<Local>, today: DateTime<Local>) -> String {
    let days = today
        .date_naive()
        .signed_duration_since(day.date_naive())
        .num_days();
    match days {
        0 => l("Aujourd'hui", "Today").into(),
        1 => l("Hier", "Yesterday").into(),
        _ => {
            let weekday = weekday_name(day.weekday().num_days_from_monday() as usize);
            let date = day_month(day.day(), day.month0() as usize);
            let same_year = day.year() == today.year();
            match lang() {
                Lang::Fr => {
                    let mut name = format!("{weekday} {date}");
                    if !same_year {
                        name.push_str(&format!(" {}", day.year()));
                    }
                    crate::widgets::capitalized(&name)
                }
                Lang::En if same_year => format!("{weekday}, {date}"),
                Lang::En => format!("{weekday}, {date}, {}", day.year()),
            }
        }
    }
}

fn local(at: i64) -> DateTime<Local> {
    Local
        .timestamp_opt(at, 0)
        .single()
        .unwrap_or_else(Local::now)
}

/// A line of the list: a day's heading, or an entry.
enum Row {
    Day(String),
    Entry(usize),
}

/// "8 écoutes depuis le 8 décembre", or nothing for an empty history.
pub fn summary(history: &[Entry]) -> String {
    let Some(first) = history.last() else {
        return String::new();
    };
    let since = day_month(local(first.at).day(), local(first.at).month0() as usize);
    match lang() {
        Lang::Fr => format!("{} écoutes depuis le {since}", history.len()),
        Lang::En if history.len() == 1 => format!("1 listen since {since}"),
        Lang::En => format!("{} listens since {since}", history.len()),
    }
}

/// Empties the history after a second press. Shared with other Macs, it
/// asks instead whether on this Mac only or on all of them.
pub fn clear_button(
    app: &mut App,
    ui: &mut Ui,
    id: &'static str,
    label: &str,
    size: fastframe_ui::Size,
) {
    let enabled = !app.model.history.is_empty();
    if app.model.sharing.is_none() {
        if confirm_button(ui, id, label, enabled, size) {
            app.engine.send(Command::ClearHistory(false));
        }
        return;
    }
    let theme = tokens(ui.ctx());
    let button = fastframe_ui::Button::new(label)
        .size(size)
        .style(&fastframe_ui::button_styles::Ghost)
        .disabled(!enabled);
    let response = ui.add(button);
    egui::Popup::menu(&response).show(|ui| {
        ui.set_width(280.0);
        let caption = |ui: &mut Ui, text: &str| {
            ui.add(
                Label::new(text)
                    .font(TextRole::Caption)
                    .color(theme.muted_foreground),
            );
        };
        caption(
            ui,
            l(
                "L'historique est partagé avec vos autres Mac.",
                "History is shared with your other Macs.",
            ),
        );
        ui.add_space(6.0);
        if ui
            .button(l("Sur ce Mac seulement", "On this Mac only"))
            .clicked()
        {
            app.engine.send(Command::ClearHistory(false));
            ui.close();
        }
        caption(
            ui,
            l(
                "Les autres Mac gardent ce qu'ils ont noté.",
                "Other Macs keep what they logged.",
            ),
        );
        ui.separator();
        let everywhere = egui::RichText::new(l("Sur tous les Mac", "On all Macs"))
            .color(theme.danger.background);
        if ui.button(everywhere).clicked() {
            app.engine.send(Command::ClearHistory(true));
            ui.close();
        }
        caption(
            ui,
            l(
                "Efface aussi l'historique des autres Mac.",
                "Also clears history on your other Macs.",
            ),
        );
    });
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let theme = tokens(ui.ctx());
    let history = app.model.history.clone();
    let subtitle = summary(&history);
    crate::app::header(app, ui, l("Historique", "History"), &subtitle);
    ui.add_space(18.0);
    // A row of one height whichever control it holds, the search field
    // or the period, so the list below does not move between the two.
    let row = egui::vec2(ui.available_width(), 40.0);
    ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(row.y);
        let mut mode = app.journal.stats.is_some();
        ui.add(
            Picker::new("historique-mode", &mut mode)
                .items([
                    (false, l("Journal", "Log")),
                    (true, l("Statistiques", "Stats")),
                ])
                .style(&picker_styles::Segmented)
                .small(),
        );
        if mode != app.journal.stats.is_some() {
            app.journal.stats = mode.then_some(7);
        }
        ui.add_space(8.0);
        match &mut app.journal.stats {
            None => {
                let width = (ui.available_width() - 120.0).max(200.0);
                ui.add(
                    Input::search(&mut app.journal.filter)
                        .placeholder(l("Titre, artiste, pièce", "Title, artist, room"))
                        .width(width),
                );
            }
            Some(days) => {
                ui.add(
                    Picker::new("historique-periode", days)
                        .items(crate::stats::periods())
                        .style(&picker_styles::Segmented)
                        .small(),
                );
            }
        }
        // Not over the stats: the periods need the room.
        if app.journal.stats.is_some() {
            return;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            clear_button(
                app,
                ui,
                "effacer-historique",
                l("Effacer", "Clear"),
                fastframe_ui::Size::Small,
            );
        });
    });
    ui.add_space(10.0);
    room_chips(app, ui, &history);
    ui.add_space(6.0);
    if history.is_empty() {
        ui.add_space(10.0);
        ui.add(Label::new(l("Rien pour l'instant", "Nothing yet")).font(TextRole::Headline));
        ui.add(
            Label::new(l(
                "Chaque titre, radio et playlist écoutés sur les enceintes s'inscrit ici, tant qu'Ondes est ouvert.",
                "Every track, radio station and playlist played on the speakers shows up here while Ondes is open.",
            ))
                .font(TextRole::Subheadline)
                .color(theme.muted_foreground),
        );
        return;
    }
    if let Some(days) = app.journal.stats {
        let stats = crate::stats::compute(
            &history,
            Local::now().date_naive(),
            days,
            app.journal.room.as_deref(),
        );
        if let Some(picked) = crate::stats::show(ui, &stats) {
            pick(app, &history, picked);
        }
        return;
    }
    let words = words(&app.journal.filter);
    let today = Local::now();
    let mut rows = Vec::new();
    let mut last_day = None;
    for (index, entry) in history.iter().enumerate() {
        let text = format!(
            "{} {} {} {}",
            entry.title, entry.artist, entry.album, entry.room
        );
        if !words.is_empty() && !matches(&text, &words) {
            continue;
        }
        if let Some(room) = &app.journal.room
            && !rooms(&entry.room).contains(&room.as_str())
        {
            continue;
        }
        let day = local(entry.at).date_naive();
        if last_day != Some(day) {
            rows.push(Row::Day(day_name(local(entry.at), today)));
            last_day = Some(day);
        }
        rows.push(Row::Entry(index));
    }
    let accounts = std::sync::Arc::clone(&app.accounts);
    // A line plays again where the sidebar points, not where it played.
    let target = app.group().map(|g| g.name()).unwrap_or_default();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("historique")
        .show_rows(ui, LINE_HEIGHT, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for row in &rows[range] {
                match row {
                    Row::Day(name) => {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), LINE_HEIGHT),
                            egui::Sense::hover(),
                        );
                        ui.painter().text(
                            egui::pos2(rect.left(), rect.bottom() - 10.0),
                            egui::Align2::LEFT_BOTTOM,
                            name,
                            fastframe_fonts::Weight::SemiBold.font_id(14.0),
                            theme.foreground,
                        );
                    }
                    Row::Entry(index) => entry_line(app, ui, &history[*index], &accounts, &target),
                }
            }
        });
}

/// A chip per room the history saw, in the house's order, to keep only
/// what played there.
fn room_chips(app: &mut App, ui: &mut Ui, history: &[Entry]) {
    let mut seen: Vec<&str> = Vec::new();
    for entry in history {
        for room in rooms(&entry.room) {
            if !seen.contains(&room) {
                seen.push(room);
            }
        }
    }
    if seen.len() < 2 {
        app.journal.room = None;
        return;
    }
    let order: Vec<String> = app
        .model
        .groups
        .iter()
        .flat_map(|g| g.rooms.iter().map(|r| r.name.clone()))
        .collect();
    seen.sort_by_key(|room| order.iter().position(|o| o == room).unwrap_or(usize::MAX));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        if chip(
            ui,
            l("Toutes les pièces", "All rooms"),
            app.journal.room.is_none(),
        ) {
            app.journal.room = None;
        }
        for room in seen {
            let on = app.journal.room.as_deref() == Some(room);
            if chip(ui, room, on) {
                app.journal.room = (!on).then(|| room.to_string());
            }
        }
    });
}

/// Whether a line's address plays it again. A track another app played
/// (Spotify Connect) was long kept under the app's session, which names
/// no track.
/// A name clicked in the stats: an artist opens in Explore, a radio
/// plays on the group on screen, a room keeps the stats to it, or to all
/// the rooms again.
fn pick(app: &mut App, history: &[Entry], picked: crate::stats::Picked) {
    use crate::stats::Picked;
    match picked {
        Picked::Artist(artist) => app.open_artist(&artist, None, View::History),
        Picked::Radio(radio) => {
            let station = history
                .iter()
                .find(|e| e.heard == Heard::Station && e.title == radio && replayable(e));
            match station {
                Some(entry) if app.model.live() => {
                    let item = catalog::to_keep(
                        &entry.uri,
                        &entry.title,
                        "",
                        entry.art.as_deref(),
                        &app.accounts,
                    );
                    app.act(item, Act::Play);
                }
                // Only its songs were heard, or nothing answers: look it up.
                _ => {
                    app.explore.look_up(&radio);
                    app.view = View::Explore;
                }
            }
        }
        Picked::Room(room) => {
            app.journal.room = (app.journal.room.as_deref() != Some(room.as_str())).then_some(room);
        }
    }
}

fn replayable(entry: &Entry) -> bool {
    !entry.uri.is_empty() && !entry.uri.starts_with("x-sonos-vli:")
}

fn entry_line(
    app: &mut App,
    ui: &mut Ui,
    entry: &Entry,
    accounts: &std::collections::HashMap<u32, catalog::Account>,
    target: &str,
) {
    let time = local(entry.at).format("%H:%M").to_string();
    // The service's name as the library reads it, else the few the engine
    // knows.
    let service_id = catalog::service_id(&entry.uri);
    let source = service_id
        .and_then(|id| app.shelf.service(id).map(|s| s.name.clone()))
        .or_else(|| service(&entry.uri).map(str::to_string))
        .unwrap_or_default();
    // The service's logo goes with its name, not with "Radio".
    let logo = service_id
        .filter(|_| entry.heard == Heard::Track)
        .and_then(|id| app.logos.uri(id));
    let again = match lang() {
        Lang::Fr => format!("Réécouter sur {target}"),
        Lang::En => format!("Play again on {target}"),
    };
    let look_up = (
        Icon::Search,
        l(
            "Chercher ce titre dans les services",
            "Look up this track in services",
        ),
        Act::LookUp,
    );
    let add = (
        Icon::AddToQueue,
        l("Ajouter à la file", "Add to queue"),
        Act::AddToQueue,
    );
    let (icon, tag, actions): (Icon, String, Vec<(Icon, &str, Act)>) = match entry.heard {
        Heard::Track if !replayable(entry) => (Icon::Track, source, vec![look_up]),
        // Heard before its address was read: it cannot play again.
        Heard::Station if entry.uri.is_empty() => (Icon::Radio, source, Vec::new()),
        Heard::Track => (
            Icon::Track,
            source,
            vec![(Icon::Play, again.as_str(), Act::Play), add],
        ),
        Heard::Station => (
            Icon::Radio,
            "Radio".into(),
            vec![(Icon::Play, again.as_str(), Act::Play)],
        ),
        Heard::Aired => (
            Icon::Radio,
            format!("{} {}", l("Sur", "On"), entry.artist),
            vec![look_up],
        ),
    };
    // Out of reach, nothing plays again; looking a title up still works.
    let mut actions = actions;
    if !app.model.live() {
        actions.retain(|(_, _, act)| matches!(act, Act::LookUp));
    }
    // What plays it again, with its artist and album for the menu.
    let playable = (entry.heard != Heard::Aired && replayable(entry)).then(|| {
        let mut item = catalog::to_keep(
            &entry.uri,
            &entry.title,
            &entry.artist,
            entry.art.as_deref(),
            accounts,
        );
        item.album = entry.album.clone();
        Playable::item(item, View::History)
    });
    // A track's artist and album open their pages, even when it cannot
    // play again.
    let mut links: Vec<(&str, &str)> = Vec::new();
    if entry.heard == Heard::Track && !entry.artist.is_empty() {
        links.push((&entry.artist, l("Voir l'artiste", "Go to artist")));
        if !entry.album.is_empty() {
            links.push((&entry.album, l("Voir l'album", "Go to album")));
        }
    }
    let subtitle = match entry.heard {
        Heard::Aired => format!(
            "{} {} · {}",
            l("Entendu sur", "Heard on"),
            entry.artist,
            rooms_label(&entry.room)
        ),
        _ if entry.artist.is_empty() || !links.is_empty() => rooms_label(&entry.room),
        _ => format!("{} · {}", entry.artist, rooms_label(&entry.room)),
    };
    let shown = line(
        ui,
        &Line {
            lead: Some(time),
            art: entry.art.as_deref(),
            icon,
            title: &entry.title,
            subtitle: &subtitle,
            tag: &tag,
            tag_logo: logo.as_deref(),
            actions: &actions,
            // Every line has one: to take it out of the history.
            menu: true,
            links: &links,
            figure_room: false,
            ..Line::default()
        },
    );
    if actions::opening(app, &entry.uri, &entry.title)
        && let Some(cover) = shown.cover
    {
        crate::widgets::waiting_over(ui, cover, 6);
    }
    // Asked while the pointer is on the line, the page opens at once.
    if !links.is_empty() && shown.response.hovered() {
        let _ = app.track_entry(&entry.uri);
    }
    let menu = |app: &mut App, ui: &mut Ui| {
        match &playable {
            Some(playable) => {
                actions::menu(app, ui, playable);
                ui.separator();
            }
            None => ui.set_min_width(220.0),
        }
        if ui
            .button(l("Retirer de l'historique", "Remove from history"))
            .clicked()
        {
            app.engine.send(Command::ForgetHeard(entry.clone()));
        }
    };
    if let Some(more) = &shown.more {
        egui::Popup::menu(more)
            .id(shown.menu_id)
            .show(|ui| menu(app, ui));
    }
    egui::Popup::context_menu(&shown.response).show(|ui| menu(app, ui));
    if let Some(index) = shown.link {
        let named = playable.clone().unwrap_or_else(|| {
            let item = crate::sonos::Item {
                title: entry.title.clone(),
                artist: entry.artist.clone(),
                album: entry.album.clone(),
                art: entry.art.clone(),
                uri: entry.uri.clone(),
                ..Default::default()
            };
            Playable::item(item, View::History)
        });
        if index == 0 {
            actions::open_artist(app, &named);
        } else {
            actions::open_album(app, &named);
        }
        return;
    }
    // A double click does what the first button does.
    let first = actions.first().map(|(.., act)| *act);
    let Some(act) = shown
        .action
        .or_else(|| first.filter(|_| shown.response.double_clicked()))
    else {
        return;
    };
    match (act, playable) {
        (Act::LookUp, _) => {
            let term = match entry.heard {
                Heard::Aired => crate::history::aired_term(&entry.title),
                _ => format!("{} {}", entry.title, entry.artist),
            };
            app.explore.look_up(&term);
            app.view = View::Explore;
        }
        (act, Some(playable)) => app.act(playable.item, act),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_another_app_played_is_looked_up_not_replayed() {
        let entry = |uri: &str| Entry {
            at: 0,
            heard: Heard::Track,
            room: "Bureau".into(),
            title: "Élégie".into(),
            artist: "Ezéchiel Pailhès".into(),
            album: "Mélopée".into(),
            art: None,
            uri: uri.into(),
        };
        let session =
            "x-sonos-vli:RINCON_000E58A0B1C201400:2,spotify:00000000000000000000000000000000";
        assert!(!replayable(&entry(session)));
        assert!(!replayable(&entry("")));
        assert!(replayable(&entry(
            "x-sonos-spotify:spotify%3atrack%3a4uLU6hMCjMI75M1A2tKUQC?sid=9&flags=8224&sn=5"
        )));
    }

    #[test]
    fn days_are_named_from_today() {
        let today = Local.with_ymd_and_hms(2026, 12, 8, 10, 0, 0).unwrap();
        let at = |y, m, d| Local.with_ymd_and_hms(y, m, d, 23, 0, 0).unwrap();
        assert_eq!(day_name(at(2026, 12, 8), today), "Aujourd'hui");
        assert_eq!(day_name(at(2026, 12, 7), today), "Hier");
        assert_eq!(day_name(at(2026, 12, 3), today), "Jeudi 3 décembre");
        assert_eq!(
            day_name(at(2025, 12, 31), today),
            "Mercredi 31 décembre 2025"
        );
    }
}
