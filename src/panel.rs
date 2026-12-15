//! The side panel: the selected group's queue, the house's favourites,
//! and the group's settings (who plays with whom, timer, sound). The
//! app's own settings are a view of their own (`settings.rs`).

use std::time::{Duration, Instant};

use egui::{Align, Layout, Sense, Ui, UiBuilder, vec2};
use fastframe_ui::{
    Button, Disclosure, Input, Label, Picker, SettingItem, Slider, Tab, TabBar, TextRole, Toggle,
    button_styles, picker_styles, toggle_styles, tokens,
};

use crate::actions::{self, Playable};
use crate::app::{App, View};
use crate::engine::{Audio, Command, Group, Source, Surround};
use crate::i18n::{Lang, l, lang};
use crate::icons::Icon;
use crate::settings::{card, divider};
use crate::sonos::Item;
use crate::widgets::{Act, DENSE_HEIGHT, Line, clock, length, line, rule, spinner};

const PAD: f32 = 20.0;

/// The sleep timer's presets: minutes, and the label on the picker.
fn sleep_presets() -> [(u32, &'static str); 5] {
    [
        (15, "15 min"),
        (30, "30 min"),
        (45, "45 min"),
        (60, l("1 h", "1 hr")),
        (90, l("1 h 30", "1 hr 30 min")),
    ]
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let Some(group) = app.group().cloned() else {
        return;
    };
    ui.add_space(40.0);
    ui.horizontal(|ui| {
        ui.add_space(PAD);
        ui.allocate_ui(vec2(ui.available_width() - PAD, 32.0), |ui| {
            TabBar::new("onglets", &mut app.tab)
                .tabs([
                    Tab::new(l("File d'attente", "Queue")),
                    Tab::new(l("Favoris", "Favorites")),
                    Tab::new(l("Groupe", "Group")),
                ])
                .small()
                .fill()
                .show(ui);
        });
    });
    ui.add_space(12.0);
    let rect = ui.available_rect_before_wrap();
    rule(ui, rect.x_range(), rect.top(), 0.6);
    // Room at the bottom and the right keeps the scroll bars off the
    // window's rounded corner.
    let mut area = ui.available_rect_before_wrap();
    area.max.y -= 16.0;
    area.max.x -= 4.0;
    let ui = &mut ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    match app.tab {
        0 => queue(app, ui, &group),
        1 => favorites(app, ui, &group),
        _ => settings(app, ui, &group),
    }
}

fn padded<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.add_space(PAD);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width() - PAD, 0.0),
            Layout::top_down(Align::Min),
            add,
        )
        .inner
    })
    .inner
}

fn empty(ui: &mut Ui, title: &str, hint: &str) {
    let theme = tokens(ui.ctx());
    ui.add_space(28.0);
    padded(ui, |ui| {
        ui.add(Label::new(title).font(TextRole::Headline));
        ui.add_space(4.0);
        ui.add(
            Label::new(hint)
                .font(TextRole::Subheadline)
                .color(theme.muted_foreground),
        );
    });
}

/// The panel's lists start where its titles do.
fn list<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: PAD as i8,
            ..Default::default()
        })
        .show(ui, add)
        .inner
}

/// What a favourite or a queued track says under its title.
fn second(item: &Item) -> &str {
    if item.artist.is_empty() {
        &item.description
    } else {
        &item.artist
    }
}

fn queue(app: &mut App, ui: &mut Ui, group: &Group) {
    let theme = tokens(ui.ctx());
    let (owner, items) = &app.model.queue;
    if owner != &group.id {
        ui.add_space(24.0);
        padded(ui, |ui| {
            spinner(ui);
        });
        return;
    }
    let items = items.clone();
    if items.is_empty() {
        let hint = match group.now.source {
            Source::Radio => l(
                "Une radio joue : elle n'a pas de file d'attente.",
                "A radio station is playing, so there is no queue.",
            ),
            Source::Connect(_) => l(
                "Une autre app pilote la lecture de ce groupe.",
                "Another app controls playback for this group.",
            ),
            Source::Tv => l(
                "Le son de la télé passe par cette pièce.",
                "The TV sound plays through this room.",
            ),
            _ => l(
                "Lancez un favori pour la remplir.",
                "Start a favorite to fill it.",
            ),
        };
        empty(ui, l("File d'attente vide", "Queue is empty"), hint);
        return;
    }
    let total: u32 = items.iter().filter_map(|i| i.duration).sum();
    let editing = app.model.editing_queue(&group.id);
    ui.add_space(10.0);
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            ui.add(
                Label::new(format!(
                    "{} {} · {}",
                    items.len(),
                    tracks_word(items.len()),
                    length(total)
                ))
                .font(TextRole::Subheadline)
                .color(theme.muted_foreground),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let clear = Button::new(l("Vider", "Clear"))
                    .xsmall()
                    .style(&button_styles::Ghost)
                    .loading(editing);
                if ui.add(clear).clicked() {
                    app.engine.send(Command::ClearQueue(group.id.clone()));
                }
                let save = Button::new(l("Enregistrer", "Save"))
                    .xsmall()
                    .style(&button_styles::Ghost);
                if ui
                    .add_enabled(app.queue_name.is_none(), save)
                    .on_hover_text(l(
                        "Enregistrer comme playlist Sonos",
                        "Save as Sonos playlist",
                    ))
                    .clicked()
                {
                    app.queue_name = Some(String::new());
                    // The field takes the keys as it opens.
                    Input::focus(ui.ctx(), egui::Id::unique(PLAYLIST_NAME));
                }
            });
        });
        save_queue(app, ui, group);
    });
    ui.add_space(6.0);
    let playing_queue = group.now.source == Source::Queue;
    let current = group.now.track as usize;
    let mut scroll = egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt(("queue", &group.id));
    // Bring the playing track into view when it changes.
    // By the track itself: a track moved around it changes its number.
    let key = (group.id.clone(), group.now.uri.clone());
    if playing_queue && current > 0 && app.queue_scrolled != Some(key.clone()) {
        app.queue_scrolled = Some(key);
        scroll = scroll.vertical_scroll_offset(((current as f32 - 3.0) * DENSE_HEIGHT).max(0.0));
    }
    let remove = [(
        Icon::Close,
        l("Retirer de la file", "Remove from queue"),
        Act::Remove,
    )];
    let ctx = ui.ctx().clone();
    let dragging = egui::DragAndDrop::has_payload_of_type::<u32>(&ctx);
    // Where a dragged track would land: before this track (from 1), and
    // the height to draw the mark at.
    let mut landing: Option<(u32, f32, egui::Rangef)> = None;
    list(ui, |ui| {
        scroll.show_rows(ui, DENSE_HEIGHT, items.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for index in range {
                let item = &items[index];
                let number = index as u32 + 1;
                let shown = line(
                    ui,
                    &Line {
                        art: item.art.as_deref(),
                        icon: Icon::Disc,
                        title: &item.title,
                        subtitle: second(item),
                        figure: item.duration.map(clock).unwrap_or_default(),
                        // Positions shift with each removal: one at a time.
                        actions: if editing { &[] } else { &remove },
                        menu: true,
                        current: playing_queue && number as usize == current,
                        dense: true,
                        ..Line::default()
                    },
                );
                let rect = shown.response.rect;
                // A track moves by dragging it, one change at a time. A
                // press alone is still a click: the drag starts once the
                // pointer has really moved.
                if !editing {
                    let handle = ui.interact(
                        rect,
                        egui::Id::unique(("file", &group.id, number)),
                        Sense::drag(),
                    );
                    if handle.dragged() && ctx.input(|i| i.pointer.is_decidedly_dragging()) {
                        egui::DragAndDrop::set_payload(&ctx, number);
                        ui.painter()
                            .rect_filled(rect, 6.0, theme.background.gamma_multiply(0.6));
                        dragged_title(&ctx, &item.title);
                    }
                }
                if dragging
                    && let Some(pointer) = ctx.pointer_hover_pos()
                    && rect.y_range().contains(pointer.y)
                {
                    let below = pointer.y > rect.center().y;
                    landing = Some((
                        if below { number + 1 } else { number },
                        if below { rect.bottom() } else { rect.top() },
                        rect.x_range(),
                    ));
                }
                let mut playable = Playable::item(item.clone(), View::Playing);
                playable.queued = Some((group.id.clone(), number));
                actions::attach(app, &shown, &playable);
                if shown.action == Some(Act::Remove) {
                    app.engine
                        .send(Command::RemoveTrack(group.id.clone(), number));
                } else if shown.response.double_clicked() {
                    app.engine
                        .send(Command::PlayTrack(group.id.clone(), number));
                }
                shown.response.on_hover_text(l(
                    "Double-clic pour écouter, glisser pour déplacer",
                    "Double-click to play, drag to reorder",
                ));
            }
        });
    });
    if let Some((before, y, x)) = landing {
        let mark = egui::Stroke::new(2.0, theme.primary.background);
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("depot"),
        ))
        .hline(x, y, mark);
        if ctx.input(|i| i.pointer.any_released())
            && let Some(track) = egui::DragAndDrop::take_payload::<u32>(&ctx)
            && before != *track
            && before != *track + 1
        {
            app.engine
                .send(Command::MoveTrack(group.id.clone(), *track, before));
        }
    }
}

/// The title of the track being dragged, beside the pointer.
fn dragged_title(ctx: &egui::Context, title: &str) {
    let Some(pointer) = ctx.pointer_interact_pos() else {
        return;
    };
    let theme = tokens(ctx);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("titre-deplace"),
    ));
    let galley = painter.layout_no_wrap(
        title.to_string(),
        fastframe_fonts::Weight::Medium.font_id(13.0),
        theme.foreground,
    );
    let rect = egui::Rect::from_min_size(
        pointer + vec2(14.0, -12.0),
        galley.size() + vec2(20.0, 10.0),
    );
    painter.rect(
        rect,
        6.0,
        theme.popover,
        egui::Stroke::new(1.0, theme.border),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.min + vec2(10.0, 5.0), galley, theme.foreground);
}

/// Asks the playlist's name, then saves the queue under it.
fn save_queue(app: &mut App, ui: &mut Ui, group: &Group) {
    let Some(name) = app.queue_name.as_mut() else {
        return;
    };
    ui.add_space(8.0);
    match ask_name(
        ui,
        name,
        l("Nom de la playlist", "Playlist name"),
        PLAYLIST_NAME,
    ) {
        Asked::Typing => {}
        Asked::Name(title) => {
            app.engine.send(Command::SaveQueue(group.id.clone(), title));
            app.queue_name = None;
        }
        Asked::Cancelled => app.queue_name = None,
    }
}

/// The name fields' ids, which stay the same in either language; their
/// hints, which also name them, are worded where they are asked.
const PLAYLIST_NAME: &str = "Nom de la playlist";
const SCENE_NAME: &str = "Nom de la scène";
const ROOM_NAME: &str = "Nom de la pièce";

enum Asked {
    Typing,
    Name(String),
    Cancelled,
}

/// A name to type, with its Save and Cancel buttons; Enter saves and
/// Escape gives up. `salt` is the field's id.
fn ask_name(ui: &mut Ui, name: &mut String, placeholder: &str, salt: &str) -> Asked {
    let mut asked = Asked::Typing;
    ui.horizontal(|ui| {
        let field = Input::new(name)
            .placeholder(placeholder)
            .id(egui::Id::unique(salt))
            .small()
            // Room left for Save and Cancel.
            .width((ui.available_width() - 200.0).max(120.0))
            .show(ui);
        // The keyboard goes to the field the frame it appears.
        let frame = ui.ctx().cumulative_frame_nr();
        let id = field.response.id;
        let seen = ui.data_mut(|d| d.get_temp::<u64>(id));
        ui.data_mut(|d| d.insert_temp(id, frame));
        if seen != Some(frame.wrapping_sub(1)) {
            field.response.request_focus();
        }

        let ready = !name.trim().is_empty();
        let save = ui
            .add_enabled(ready, Button::new(l("Enregistrer", "Save")).small())
            .clicked();
        if (save || field.submitted) && ready {
            asked = Asked::Name(name.trim().to_string());
        }
        if ui
            .add(
                Button::new(l("Annuler", "Cancel"))
                    .small()
                    .style(&button_styles::Ghost),
            )
            .clicked()
            || ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            asked = Asked::Cancelled;
        }
    });
    asked
}

/// The saved scenes, each set again in a click, and the group on screen
/// kept as a new one.
fn scenes(app: &mut App, ui: &mut Ui) {
    let theme = tokens(ui.ctx());
    let groups = app.model.groups.clone();
    let mut apply = None;
    let mut remove = None;
    card(ui, l("Scènes", "Scenes"), |ui| {
        for (index, scene) in app.scenes.iter().enumerate() {
            if index > 0 {
                divider(ui);
            }
            row(ui, |ui| {
                let width = ui.available_width();
                let buttons = 120.0;
                let text = ui
                    .allocate_ui_with_layout(
                        vec2(width - buttons - 8.0, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(Label::new(scene.name.as_str()).font(TextRole::Body));
                            ui.add(
                                Label::new(scene.summary(&groups))
                                    .font(TextRole::Caption)
                                    .color(theme.muted_foreground),
                            );
                        },
                    )
                    .response
                    .rect;
                let slot = egui::Rect::from_min_max(
                    egui::pos2(text.left() + width - buttons, text.top()),
                    egui::pos2(text.left() + width, text.bottom()),
                );
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(slot)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                if crate::widgets::icon_button(
                    &mut child,
                    Icon::Close,
                    l("Supprimer la scène", "Delete scene"),
                    false,
                )
                .clicked()
                {
                    remove = Some(index);
                }
                if child
                    .add(
                        Button::new(l("Appliquer", "Apply"))
                            .xsmall()
                            .style(&button_styles::Outline),
                    )
                    .clicked()
                {
                    apply = Some(index);
                }
            });
        }
        if !app.scenes.is_empty() {
            divider(ui);
        }
        row(ui, |ui| match app.scene_name.as_mut() {
            None => {
                if app.scenes.is_empty() {
                    ui.add(
                        Label::new(l(
                            "Une scène garde ces pièces et leurs volumes, pour les retrouver d'un clic.",
                            "A scene keeps these rooms and their volumes, to bring them back in one click.",
                        ))
                        .font(TextRole::Caption)
                        .color(theme.muted_foreground),
                    );
                    ui.add_space(8.0);
                }
                let save = Button::new(l(
                    "Enregistrer ce groupe comme scène",
                    "Save this group as a scene",
                ))
                .xsmall()
                .style(&button_styles::Outline);
                if ui.add(save).clicked() {
                    app.scene_name = Some(String::new());
                    Input::focus(ui.ctx(), egui::Id::unique(SCENE_NAME));
                }
            }
            Some(name) => match ask_name(ui, name, l("Nom de la scène", "Scene name"), SCENE_NAME)
            {
                Asked::Typing => {}
                Asked::Name(name) => {
                    app.save_scene(&name);
                    app.scene_name = None;
                }
                Asked::Cancelled => app.scene_name = None,
            },
        });
    });
    if let Some(index) = apply {
        app.apply_scene(index);
    }
    if let Some(index) = remove {
        app.remove_scene(index);
    }
}

fn favorites(app: &mut App, ui: &mut Ui, group: &Group) {
    let theme = tokens(ui.ctx());
    let favorites = app.model.favorites.clone();
    let playlists = app.model.playlists.clone();
    if favorites.is_empty() && playlists.is_empty() {
        empty(
            ui,
            l("Aucun favori", "No favorites"),
            l(
                "Ajoutez des favoris depuis l'app Sonos, ils apparaîtront ici.",
                "Add favorites from the Sonos app and they will show up here.",
            ),
        );
        return;
    }
    ui.add_space(10.0);
    padded(ui, |ui| {
        ui.add(
            Label::new(match lang() {
                Lang::Fr => format!("Double-clic pour écouter dans {}.", group.name()),
                Lang::En => format!("Double-click to play in {}.", group.name()),
            })
            .font(TextRole::Subheadline)
            .color(theme.muted_foreground),
        );
    });
    ui.add_space(6.0);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (title, kept) in [
                (l("Favoris Sonos", "Sonos favorites"), &favorites),
                (l("Playlists Sonos", "Sonos playlists"), &playlists),
            ] {
                if kept.is_empty() {
                    continue;
                }
                if !playlists.is_empty() {
                    ui.add_space(10.0);
                    padded(ui, |ui| {
                        ui.add(Label::new(title).font(TextRole::Headline));
                    });
                    ui.add_space(4.0);
                }
                for item in kept.iter() {
                    let playing = !group.now.title.is_empty() && group.now.title == item.title;
                    let shown = list(ui, |ui| {
                        line(
                            ui,
                            &Line {
                                art: item.art.as_deref(),
                                icon: Icon::Disc,
                                title: &item.title,
                                subtitle: second(item),
                                menu: true,
                                current: playing,
                                dense: true,
                                ..Line::default()
                            },
                        )
                    });
                    let playable = Playable::item(item.clone(), View::Playing);
                    actions::attach(app, &shown, &playable);
                    // The second click of a double click is a click too.
                    if shown.response.double_clicked() {
                        app.engine
                            .send(Command::PlayItem(group.id.clone(), item.clone()));
                    } else if shown.response.clicked() {
                        app.open_kept(item);
                    }
                }
            }
            ui.add_space(16.0);
        });
}

/// A setting that is on or off: its name (and what it does) on the left,
/// the switch on the right, in line with the others.
pub fn switch(
    ui: &mut Ui,
    on: &mut bool,
    label: &str,
    description: Option<&str>,
) -> egui::Response {
    let theme = tokens(ui.ctx());
    let width = ui.available_width();
    let switch_width = 44.0;
    // The words first, then the switch centred on them at the right edge.
    let text = ui
        .allocate_ui_with_layout(
            vec2(width - switch_width - 12.0, 0.0),
            Layout::top_down(Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(Label::new(label).font(TextRole::Body));
                if let Some(description) = description {
                    ui.add(
                        Label::new(description)
                            .font(TextRole::Caption)
                            .color(theme.muted_foreground),
                    );
                }
            },
        )
        .response
        .rect;
    let slot = egui::Rect::from_min_max(
        egui::pos2(text.left() + width - switch_width, text.top()),
        egui::pos2(text.left() + width, text.bottom()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(slot)
            .layout(Layout::right_to_left(Align::Center)),
    );
    child.add(
        Toggle::without_label(on)
            .style(&toggle_styles::Switch)
            .small(),
    )
}

/// One row of a card: the room above and below it that its neighbours
/// get, so the hairlines between rows sit halfway.
fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(10.0);
    let inner = add(ui);
    ui.add_space(10.0);
    inner
}

fn settings(app: &mut App, ui: &mut Ui, group: &Group) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            padded(ui, |ui| {
                card(ui, l("Pièces du groupe", "Rooms in group"), |ui| {
                    members(app, ui, group)
                });
                scenes(app, ui);
                card(ui, l("Lecture", "Playback"), |ui| playback(app, ui, group));
                card(ui, l("Pièce", "Room"), |ui| room_sound(app, ui, group));
            });
            ui.add_space(24.0);
        });
}

/// Who plays with whom: a switch per room of the house.
fn members(app: &mut App, ui: &mut Ui, group: &Group) {
    let rooms: Vec<_> = app.model.rooms_by_name().into_iter().cloned().collect();
    for (index, room) in rooms.iter().enumerate() {
        if index > 0 {
            divider(ui);
        }
        let mut inside = group.rooms.iter().any(|r| r.uuid == room.uuid);
        let coordinator = room.uuid == group.id;
        // One move at a time per room: the switch waits for the players.
        let moving = app.model.moving(&room.uuid);
        let rect = row(ui, |ui| {
            ui.add_enabled_ui(!coordinator && !moving, |ui| {
                let makeup = [
                    room.makeup(),
                    room.battery
                        .map(crate::widgets::battery_text)
                        .unwrap_or_default(),
                ]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                let makeup = (!makeup.is_empty()).then_some(makeup.as_str());
                let response = switch(ui, &mut inside, room.name.as_str(), makeup);
                if response.changed() {
                    let command = if inside {
                        Command::Join(room.uuid.clone(), group.id.clone())
                    } else {
                        Command::Leave(room.uuid.clone())
                    };
                    app.engine.send(command);
                }
                if coordinator {
                    response.on_disabled_hover_text(l(
                        "La pièce qui mène le groupe en fait toujours partie.",
                        "The room leading the group is always part of it.",
                    ));
                }
            })
            .response
            .rect
        });
        // A right click on the name renames the room, like in the list;
        // the switch keeps its own clicks.
        let mut name = rect;
        name.max.x -= 56.0;
        let name = ui.interact(
            name,
            egui::Id::unique(("pièce", &room.uuid)),
            Sense::click(),
        );
        app.room_menu(&name, std::slice::from_ref(room), |_| Some(0));
    }
}

/// The crossfade and the sleep timer.
fn playback(app: &mut App, ui: &mut Ui, group: &Group) {
    let theme = tokens(ui.ctx());
    row(ui, |ui| {
        let mut crossfade = group.crossfade;
        if switch(
            ui,
            &mut crossfade,
            l(
                "Fondu enchaîné entre les titres",
                "Crossfade between tracks",
            ),
            None,
        )
        .changed()
        {
            app.engine
                .send(Command::Crossfade(group.id.clone(), crossfade));
        }
    });
    divider(ui);
    row(ui, |ui| {
        // The picker first, from the right: the row then has its height,
        // and the words, added after, centre on it.
        let line = vec2(ui.available_width(), 30.0);
        ui.allocate_ui_with_layout(line, Layout::right_to_left(Align::Center), |ui| {
            let mut choice: Option<u32> = group.sleep.map(|left| {
                // While a timer runs, the preset it started from: the
                // shortest one that still covers the time left.
                let minutes = sleep_presets().map(|(minutes, _)| minutes);
                let longest = minutes[minutes.len() - 1];
                minutes
                    .into_iter()
                    .find(|m| m * 60 >= left)
                    .unwrap_or(longest)
            });
            let before = choice;
            ui.add(
                Picker::new(("veille", &group.id), &mut choice)
                    .items(
                        [(None, l("Non", "Off"))]
                            .into_iter()
                            .chain(sleep_presets().map(|(minutes, label)| (Some(minutes), label))),
                    )
                    .style(&picker_styles::Menu)
                    .width(96.0)
                    .small(),
            );
            if choice != before {
                app.engine.send(Command::Sleep(group.id.clone(), choice));
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Icon::Timer.image(theme.muted_foreground, 15.0));
                let text = match group.sleep {
                    Some(left) => format!("{} {}", l("Arrêt dans", "Stops in"), clock(left)),
                    None => l("Minuteur de veille", "Sleep timer").into(),
                };
                ui.add(Label::new(text).font(TextRole::Body));
            });
        });
    });
    divider(ui);
    row(ui, |ui| {
        let mut fade = App::fade_on_sleep(ui.ctx());
        if switch(
            ui,
            &mut fade,
            l("Baisser le son peu à peu", "Fade out gradually"),
            Some(l(
                "Sur les deux dernières minutes, tant qu'Ondes est ouvert",
                "Over the last two minutes, while Ondes is open",
            )),
        )
        .changed()
        {
            app.set_fade_on_sleep(ui.ctx(), fade);
        }
    });
}

/// The room's name and sound, room by room.
fn room_sound(app: &mut App, ui: &mut Ui, group: &Group) {
    let room_ids: Vec<(String, String)> = group
        .rooms
        .iter()
        .map(|r| (r.uuid.clone(), r.name.clone()))
        .collect();
    let selected = app
        .sound_room
        .clone()
        .filter(|id| room_ids.iter().any(|(u, _)| u == id))
        .unwrap_or_else(|| room_ids[0].0.clone());
    if room_ids.len() > 1 {
        row(ui, |ui| {
            let mut pick = selected.clone();
            ui.add(
                Picker::new(("son", &group.id), &mut pick)
                    .items(room_ids.iter().map(|(u, n)| (u.clone(), n.as_str())))
                    .small(),
            );
            if pick != selected {
                app.sound_room = Some(pick);
            }
        });
        divider(ui);
    }
    row(ui, |ui| rename(app, ui, &selected));
    // Read the room's settings when it opens, again every 30 s in case
    // another app changed them, and every 5 s while a read fails, not on
    // every frame.
    let again = if app.model.audio.contains_key(&selected) {
        Duration::from_secs(30)
    } else {
        Duration::from_secs(5)
    };
    if app
        .audio_asked
        .get(&selected)
        .is_none_or(|at| at.elapsed() > again)
    {
        app.audio_asked.insert(selected.clone(), Instant::now());
        app.engine.send(Command::LoadAudio(selected.clone()));
    }
    app.sound_room = Some(selected.clone());
    divider(ui);
    let Some(audio) = app.model.audio.get(&selected).cloned() else {
        row(ui, spinner);
        return;
    };
    let room = selected.as_str();
    let tv = audio.night.is_some() || audio.dialog.is_some();
    // With a sub or rear speakers, a room has too many settings for one
    // list: each kind folds under a line that says its values.
    if audio.sub.is_none() && audio.surround.is_none() {
        eq_rows(app, ui, room, &audio);
        if tv {
            divider(ui);
            tv_rows(app, ui, room, &audio);
        }
        return;
    }
    fold(
        app,
        ui,
        Fold::Eq,
        l("Égaliseur", "EQ"),
        &eq_summary(&audio),
        None,
        |app, ui| eq_rows(app, ui, room, &audio),
    );
    if let Some(level) = audio.sub {
        divider(ui);
        let mut on = audio.sub_on;
        if fold(
            app,
            ui,
            Fold::Sub,
            l("Caisson", "Sub"),
            &sub_summary(level, audio.sub_on),
            on.as_mut(),
            |app, ui| {
                row(ui, |ui| {
                    tone(
                        ui,
                        app,
                        l("Niveau", "Level"),
                        room,
                        level,
                        -15..=15,
                        |u, v| Command::Eq(u, "SubGain", v),
                    )
                })
            },
        ) {
            let on = on.unwrap_or_default();
            app.engine
                .send(Command::Eq(room.to_string(), "SubEnable", on as i32));
        }
    }
    if let Some(surround) = &audio.surround {
        divider(ui);
        let mut on = surround.on;
        if fold(
            app,
            ui,
            Fold::Surround,
            l("Audio surround", "Surround Audio"),
            &surround_summary(surround),
            Some(&mut on),
            |app, ui| surround_rows(app, ui, room, surround),
        ) {
            app.engine
                .send(Command::Eq(room.to_string(), "SurroundEnable", on as i32));
        }
    }
    if tv {
        divider(ui);
        fold(
            app,
            ui,
            Fold::Tv,
            l("Télé", "TV"),
            &tv_summary(&audio),
            None,
            |app, ui| tv_rows(app, ui, room, &audio),
        );
    }
}

/// The kinds of a room's sound settings, each folding under its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fold {
    Eq,
    Sub,
    Surround,
    Tv,
}

/// One kind of settings under a line with its title, its values and, at
/// the end, the switch that turns it off. One kind unfolds at a time.
/// True when the switch was flipped.
fn fold(
    app: &mut App,
    ui: &mut Ui,
    kind: Fold,
    title: &str,
    summary: &str,
    switch: Option<&mut bool>,
    body: impl FnOnce(&mut App, &mut Ui),
) -> bool {
    let theme = tokens(ui.ctx());
    let mut open = app.sound_fold == Some(kind);
    let mut flipped = false;
    Disclosure::new(title)
        .id_salt(("réglages", kind))
        .open(&mut open)
        .show_with_header(
            ui,
            |ui, open| {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
                if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    *open = !*open;
                }
                let angle = if *open {
                    std::f32::consts::FRAC_PI_2
                } else {
                    0.0
                };
                Icon::Open
                    .image(theme.muted_foreground, 14.0)
                    .rotate(angle, egui::Vec2::splat(0.5))
                    .paint_at(
                        ui,
                        egui::Rect::from_center_size(
                            egui::pos2(rect.left() + 6.0, rect.center().y),
                            egui::Vec2::splat(14.0),
                        ),
                    );
                let mut words = ui.new_child(
                    UiBuilder::new()
                        .max_rect(egui::Rect::from_min_max(
                            egui::pos2(rect.left() + 22.0, rect.top() + 9.0),
                            egui::pos2(rect.right() - 56.0, rect.bottom()),
                        ))
                        .layout(Layout::top_down(Align::Min)),
                );
                words.spacing_mut().item_spacing.y = 2.0;
                words.add(Label::new(title).font(TextRole::Body));
                words.add(
                    Label::new(summary)
                        .font(TextRole::Caption)
                        .color(theme.muted_foreground),
                );
                if let Some(on) = switch {
                    let mut end = ui.new_child(
                        UiBuilder::new()
                            .max_rect(egui::Rect::from_min_max(
                                egui::pos2(rect.right() - 44.0, rect.top()),
                                rect.max,
                            ))
                            .layout(Layout::right_to_left(Align::Center)),
                    );
                    flipped = end
                        .add(
                            Toggle::without_label(on)
                                .style(&toggle_styles::Switch)
                                .small(),
                        )
                        .changed();
                }
            },
            |ui| body(app, ui),
        );
    if open != (app.sound_fold == Some(kind)) {
        app.sound_fold = open.then_some(kind);
    }
    flipped
}

/// Bass and treble, then loudness.
fn eq_rows(app: &mut App, ui: &mut Ui, room: &str, audio: &Audio) {
    row(ui, |ui| {
        tone(
            ui,
            app,
            l("Basses", "Bass"),
            room,
            audio.bass,
            -10..=10,
            Command::Bass,
        );
        tone(
            ui,
            app,
            l("Aigus", "Treble"),
            room,
            audio.treble,
            -10..=10,
            Command::Treble,
        );
    });
    divider(ui);
    row(ui, |ui| {
        let mut loudness = audio.loudness;
        if switch(
            ui,
            &mut loudness,
            "Loudness",
            Some(l(
                "Relève graves et aigus à bas volume.",
                "Boosts bass and treble at low volume.",
            )),
        )
        .changed()
        {
            app.engine
                .send(Command::Loudness(room.to_string(), loudness));
        }
    });
}

/// The rear speakers' levels, then what music plays on them.
fn surround_rows(app: &mut App, ui: &mut Ui, room: &str, surround: &Surround) {
    row(ui, |ui| {
        tone(ui, app, "TV", room, surround.tv, -15..=15, |u, v| {
            Command::Eq(u, "SurroundLevel", v)
        });
        tone(
            ui,
            app,
            l("Musique", "Music"),
            room,
            surround.music,
            -15..=15,
            |u, v| Command::Eq(u, "MusicSurroundLevel", v),
        );
    });
    divider(ui);
    SettingItem::new(l("Lecture de musique", "Music Playback")).show(ui, |ui| {
        let mut full = surround.full;
        ui.add(
            Picker::new(("lecture", room), &mut full)
                .items([
                    (false, l("Ambiant", "Ambient")),
                    (true, l("Complet", "Full")),
                ])
                .style(&picker_styles::Segmented)
                .small(),
        );
        if full != surround.full {
            app.engine
                .send(Command::Eq(room.to_string(), "SurroundMode", full as i32));
        }
    });
}

/// Night sound and speech enhancement, where the room has them.
fn tv_rows(app: &mut App, ui: &mut Ui, room: &str, audio: &Audio) {
    if let Some(night) = audio.night {
        row(ui, |ui| {
            let mut on = night;
            if switch(
                ui,
                &mut on,
                l("Son de nuit", "Night Sound"),
                Some(l(
                    "Réduit les écarts de volume des films.",
                    "Evens out volume swings in movies.",
                )),
            )
            .changed()
            {
                app.engine
                    .send(Command::Eq(room.to_string(), "NightMode", on as i32));
            }
        });
    }
    if let Some(dialog) = audio.dialog {
        if audio.night.is_some() {
            divider(ui);
        }
        row(ui, |ui| {
            let mut on = dialog;
            if switch(
                ui,
                &mut on,
                l("Amélioration des dialogues", "Speech Enhancement"),
                None,
            )
            .changed()
            {
                app.engine
                    .send(Command::Eq(room.to_string(), "DialogLevel", on as i32));
            }
        });
    }
}

/// "+2" above zero, "-3" below.
fn signed(level: i32) -> String {
    if level > 0 {
        format!("+{level}")
    } else {
        level.to_string()
    }
}

fn eq_summary(audio: &Audio) -> String {
    let mut parts = vec![
        format!("{} {}", l("Basses", "Bass"), signed(audio.bass)),
        format!("{} {}", l("Aigus", "Treble"), signed(audio.treble)),
    ];
    if audio.loudness {
        parts.push("Loudness".to_string());
    }
    parts.join(" · ")
}

fn sub_summary(level: i32, on: Option<bool>) -> String {
    if on == Some(false) {
        return l("Coupé", "Off").to_string();
    }
    format!("{} {}", l("Niveau", "Level"), signed(level))
}

fn surround_summary(surround: &Surround) -> String {
    if !surround.on {
        return l("Coupées", "Off").to_string();
    }
    let music = if surround.full {
        l("Complet", "Full")
    } else {
        l("Ambiant", "Ambient")
    };
    format!(
        "TV {} · {} {} · {music}",
        signed(surround.tv),
        l("Musique", "Music"),
        signed(surround.music)
    )
}

fn tv_summary(audio: &Audio) -> String {
    let on: Vec<&str> = [
        (audio.night, l("Son de nuit", "Night Sound")),
        (audio.dialog, l("Dialogues", "Speech")),
    ]
    .into_iter()
    .filter(|(state, _)| *state == Some(true))
    .map(|(_, name)| name)
    .collect();
    if on.is_empty() {
        l("Tout est coupé", "All off").to_string()
    } else {
        on.join(" · ")
    }
}

/// The room's name, and a field to rename it on the players.
fn rename(app: &mut App, ui: &mut Ui, uuid: &str) {
    let Some(room) = app.model.rooms().find(|r| r.uuid == uuid).cloned() else {
        return;
    };
    // A name started from the list's menu is typed there, not twice.
    let typing = !app.rename_in_menu && app.room_name.as_ref().is_some_and(|(u, _)| u == uuid);
    if typing {
        rename_field(app, ui, &room);
        return;
    }
    // One height for the name and the button, so they line up.
    let line = vec2(ui.available_width(), 30.0);
    ui.allocate_ui_with_layout(line, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(line.y);
        ui.add(Label::new(&room.name).font(TextRole::Body));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(
                    Button::new(l("Renommer", "Rename"))
                        .small()
                        .style(&button_styles::Ghost),
                )
                .clicked()
            {
                app.room_name = Some((uuid.to_string(), room.name.clone()));
                app.rename_in_menu = false;
            }
        });
    });
}

/// The field to type a room's new name in, while `app.room_name` asks
/// for it: Enter renames the room on the players, Escape gives up.
pub fn rename_field(app: &mut App, ui: &mut Ui, room: &crate::engine::Room) {
    let theme = tokens(ui.ctx());
    let uuid = room.uuid.as_str();
    let Some((_, mut name)) = app.room_name.take().filter(|(u, _)| u == uuid) else {
        return;
    };
    let asked = ask_name(ui, &mut name, l("Nom de la pièce", "Room name"), ROOM_NAME);
    let problem = name_problem(app, uuid, name.trim());
    ui.add_space(4.0);
    ui.add(
        Label::new(problem.unwrap_or(l(
            "Le nouveau nom vaut aussi dans l'app Sonos et les autres.",
            "The new name also applies in the Sonos app.",
        )))
        .font(TextRole::Caption)
        .color(if problem.is_some() {
            theme.danger.background
        } else {
            theme.muted_foreground
        }),
    );
    match asked {
        Asked::Typing => app.room_name = Some((uuid.to_string(), name)),
        Asked::Name(_) if problem.is_some() => app.room_name = Some((uuid.to_string(), name)),
        Asked::Name(new) => {
            if new != room.name {
                if app.journal.room.as_deref() == Some(room.name.as_str()) {
                    app.journal.room = Some(new.clone());
                }
                app.engine.send(Command::RenameRoom(
                    uuid.to_string(),
                    room.name.clone(),
                    new,
                ));
            }
        }
        Asked::Cancelled => {}
    }
}

/// Why a room cannot take this name, if it cannot.
fn name_problem(app: &App, uuid: &str, name: &str) -> Option<&'static str> {
    if name.contains(',') {
        // The history lists a group's rooms with commas.
        return Some(l(
            "Sans virgule : l'historique s'en sert entre les pièces.",
            "No commas: the history uses them between rooms.",
        ));
    }
    app.model
        .rooms()
        .any(|r| r.uuid != uuid && r.name.eq_ignore_ascii_case(name))
        .then_some(l(
            "Une autre pièce porte déjà ce nom.",
            "Another room already has this name.",
        ))
}

/// "titres" or "track", by the count.
fn tracks_word(count: usize) -> &'static str {
    match (lang(), count) {
        (Lang::Fr, 1) => "titre",
        (Lang::Fr, _) => "titres",
        (Lang::En, 1) => "track",
        (Lang::En, _) => "tracks",
    }
}

/// A tone slider from `range`, its value at the right, zero marked.
fn tone(
    ui: &mut Ui,
    app: &mut App,
    name: &str,
    room: &str,
    value: i32,
    range: std::ops::RangeInclusive<i32>,
    command: impl Fn(String, i32) -> Command,
) {
    let theme = tokens(ui.ctx());
    let key = format!("{name}:{room}");
    // Three fixed columns, the same for every row: the names line up,
    // the bars start and end together, and the values sit right under
    // the switches below.
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let name_width = 88.0;
    let value_width = 32.0;
    let gap = 12.0;
    let column = |left: f32, right: f32| {
        egui::Rect::from_min_max(egui::pos2(left, row.top()), egui::pos2(right, row.bottom()))
    };
    let name_rect = column(row.left(), row.left() + name_width);
    let bar_rect = column(name_rect.right() + gap, row.right() - value_width - gap);
    let value_rect = column(row.right() - value_width, row.right());

    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(name_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.add(Label::new(name).font(TextRole::Body));

    let mut level = app.levels.get(&key, value as f32);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bar_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let response = child.add(
        Slider::new(&mut level, *range.start() as f32..=*range.end() as f32)
            .step(1.0)
            .label(name.to_string()),
    );
    if response.changed() {
        app.levels.set(&key, level);
        app.engine
            .send(command(room.to_string(), level.round() as i32));
    }
    let text = signed(level.round() as i32);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(value_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    child.add(
        Label::new(text)
            .font(TextRole::Caption)
            .color(theme.muted_foreground),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folded_kind_says_its_values() {
        let audio = Audio {
            bass: 2,
            treble: -3,
            loudness: true,
            night: Some(true),
            dialog: Some(false),
            ..Audio::default()
        };
        assert_eq!(eq_summary(&audio), "Basses +2 · Aigus -3 · Loudness");
        assert_eq!(tv_summary(&audio), "Son de nuit");
        assert_eq!(tv_summary(&Audio::default()), "Tout est coupé");
        assert_eq!(sub_summary(0, Some(true)), "Niveau 0");
        assert_eq!(sub_summary(5, Some(false)), "Coupé");
        let surround = Surround {
            on: true,
            tv: 1,
            music: 0,
            full: true,
        };
        assert_eq!(surround_summary(&surround), "TV +1 · Musique 0 · Complet");
        let off = Surround {
            on: false,
            ..surround
        };
        assert_eq!(surround_summary(&off), "Coupées");
    }
}
