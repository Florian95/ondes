//! The mini player: a small window above the others, under the menu bar,
//! for the room on screen: its cover, its song, its transport, its
//! volume, and a menu to switch room.

use egui::{Align, Layout, RichText, Sense, Stroke, Ui, ViewportCommand, pos2, vec2};
use fastframe_fonts::Weight;
use fastframe_ui::{Slider, tokens};

use crate::app::App;
use crate::engine::{Command, Playback};
use crate::i18n::l;
use crate::icons::Icon;
use crate::widgets::{art, icon_button, mono, one_line};

pub const SIZE: [f32; 2] = [392.0, 156.0];
const PAD: f32 = 14.0;

/// Shows the window while it is open; its own close button, or the
/// system's, closes it.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.mini_open {
        return;
    }
    let monitor = ctx
        .input(|i| i.viewport().monitor_size)
        .unwrap_or(vec2(1440.0, 900.0));
    let builder = egui::ViewportBuilder::default()
        .with_title(l("Ondes · mini-lecteur", "Ondes · Mini player"))
        .with_inner_size(SIZE)
        .with_resizable(false)
        .with_decorations(false)
        .with_titlebar_buttons_shown(false)
        .with_transparent(true)
        .with_always_on_top()
        // Top right, under the menu bar, where the menu-bar item is.
        .with_position(pos2(monitor.x - SIZE[0] - 12.0, 38.0));
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("ondes-mini"),
        builder,
        |ui, _| {
            let close_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W));
            if ui.input(|i| i.viewport().close_requested()) || close_key {
                app.set_mini(ui.ctx(), false);
            }
            content(app, ui);
        },
    );
}

pub fn content(app: &mut App, ui: &mut Ui) {
    let theme = tokens(ui.ctx());
    if !app.model.live() {
        ui.disable();
    }
    let rect = ui.max_rect();
    // The window is clear; the card is drawn, so its corners are round.
    ui.painter().rect(
        rect.shrink(0.5),
        14.0,
        theme.background,
        Stroke::new(1.0, theme.border),
        egui::StrokeKind::Inside,
    );
    // Dragging anywhere else moves the window.
    let drag = ui.interact(rect, ui.scope_id().with("deplacer"), Sense::drag());
    if drag.drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    let Some(group) = app.group().cloned() else {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            l("Recherche des enceintes…", "Looking for speakers…"),
            Weight::Regular.font_id(13.0),
            theme.muted_foreground,
        );
        return;
    };
    let inner = rect.shrink(PAD);
    let side = inner.height();
    let mut cover = ui.new_child(
        egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(inner.min, vec2(side, side))),
    );
    art(
        &mut cover,
        group.now.art.as_deref(),
        &group.now.source,
        side,
        8,
    );

    let left = inner.left() + side + 14.0;
    let column = egui::Rect::from_min_max(pos2(left, inner.top()), inner.max);
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(column)
            .layout(Layout::top_down(Align::Min)),
    );
    let ui = &mut ui;

    // The room, which opens a menu of the others, and the window's buttons.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let groups = app.model.groups.clone();
        ui.menu_button(
            RichText::new(format!("{}  ▾", short(&group.name(), 18)))
                .font(mono(11.0))
                .color(theme.muted_foreground),
            |ui| {
                for other in &groups {
                    let mut label = other.name();
                    if other.playback == Playback::Playing {
                        label = format!("{label} · {}", l("en lecture", "playing"));
                    }
                    if ui.button(label).clicked() {
                        app.select(other.id.clone());
                        ui.close();
                    }
                }
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_button(
                ui,
                Icon::Close,
                l("Fermer le mini-lecteur", "Close mini player"),
                false,
            )
            .clicked()
            {
                app.set_mini(ui.ctx(), false);
            }
            // The window takes over from the mini player.
            if icon_button(
                ui,
                Icon::Expand,
                l("Ouvrir la fenêtre d'Ondes", "Open the Ondes window"),
                false,
            )
            .clicked()
            {
                app.show_window(ui.ctx());
                app.set_mini(ui.ctx(), false);
            }
        });
    });

    let width = column.width();
    let now = &group.now;
    let (title, subtitle) = if now.title.is_empty() {
        (
            l("Rien en lecture", "Nothing playing").to_string(),
            String::new(),
        )
    } else {
        (now.title.clone(), now.subtitle.clone())
    };
    let title = one_line(
        ui,
        &title,
        Weight::SemiBold.font_id(14.0),
        theme.foreground,
        width,
    );
    // What the stream is made of goes under the artist, in a line kept
    // for it, so the title does not move when it shows.
    let quality = app.quality(&group);
    let top = inner.top() + 30.0;
    ui.painter()
        .galley(pos2(left, top), title, theme.foreground);
    if !subtitle.is_empty() {
        let subtitle = one_line(
            ui,
            &subtitle,
            Weight::Regular.font_id(12.0),
            theme.muted_foreground,
            width,
        );
        ui.painter()
            .galley(pos2(left, top + 19.0), subtitle, theme.muted_foreground);
    }
    if let Some(quality) = &quality {
        let line = egui::Rect::from_min_size(pos2(left, top + 40.0), vec2(width, 20.0));
        let mut line = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(line)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let accent = fastframe_ui::tokens(line.ctx()).primary.background;
        crate::widgets::quality(&mut line, quality, true, accent);
    }

    // The transport and the group's volume along the bottom.
    let bottom = egui::Rect::from_min_max(pos2(left, inner.bottom() - 32.0), inner.max);
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bottom)
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 4.0;
    let id = group.id.clone();
    let steps = now.source.steps();
    row.add_enabled_ui(steps, |ui| {
        if icon_button(ui, Icon::Previous, l("Précédent", "Previous"), false).clicked() {
            app.engine.send(Command::Previous(id.clone()));
        }
    });
    let fill = fastframe_ui::tokens(row.ctx()).primary.background;
    app.play_button(&mut row, &group, 32.0, 14.0, None, fill);
    row.add_enabled_ui(steps, |ui| {
        if icon_button(ui, Icon::Next, l("Suivant", "Next"), false).clicked() {
            app.engine.send(Command::Next(id.clone()));
        }
    });
    row.add_space(8.0);
    let mut value = app.group_level(&group);
    let number = 26.0;
    let slider_width = (row.available_width() - number - 6.0).max(40.0);
    row.allocate_ui(vec2(slider_width, 32.0), |ui| {
        let response = ui.add(
            Slider::new(&mut value, 0.0..=100.0)
                .step(1.0)
                .label(l("Volume du groupe", "Group volume")),
        );
        if response.changed() {
            app.set_group_level(&group.id, value);
        }
    });
    row.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.label(
            RichText::new(format!("{}", value.round() as u8))
                .font(mono(11.0))
                .color(theme.muted_foreground),
        );
    });
}

/// The first `max` characters, with an ellipsis when cut.
fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::short;

    #[test]
    fn long_names_are_cut_with_an_ellipsis() {
        assert_eq!(short("Salon", 18), "Salon");
        assert_eq!(short("Bureau Flo 3 et 2 autres", 10), "Bureau Fl…");
        assert_eq!(short("Salon", 0), "…");
    }
}
