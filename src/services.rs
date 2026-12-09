//! The Services view: the music services the house uses, allowing Ondes
//! to search them, and adding or removing one.

use egui::{Align, Layout, Ui, pos2, vec2};
use fastframe_ui::{Button, Label, TextRole, tokens};

use crate::app::App;
use crate::i18n::{Lang, l, lang};
use crate::icons::Icon;
use crate::library::{Access, Ask, Shelf, Source};
use crate::widgets::{LINE_HEIGHT, icon_button, one_line, rule, spinner};

pub fn show(app: &mut App, ui: &mut Ui) {
    let shelf = app.shelf.clone();
    let usable = shelf.services.iter().filter(|s| s.access.usable()).count();
    let subtitle = if shelf.ready {
        let total = shelf.services.len();
        match lang() {
            Lang::Fr => format!("{usable} sur {total} prêts pour la recherche"),
            Lang::En => format!("{usable} of {total} ready to search"),
        }
    } else {
        String::new()
    };
    crate::app::header(app, ui, l("Services", "Services"), &subtitle);
    ui.add_space(18.0);
    let theme = tokens(ui.ctx());
    ui.add(
        Label::new(
            l(
                "Ceux de vos favoris, et ceux ajoutés ici. Ondes cherche dans ceux qui sont prêts.",
                "Services from your favorites, plus any you add here. Ondes searches the ones that are ready.",
            ),
        )
        .font(TextRole::Subheadline)
        .color(theme.muted_foreground),
    );
    ui.add_space(10.0);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("services")
        .show(ui, |ui| list(app, ui, &shelf));
}

fn list(app: &mut App, ui: &mut Ui, shelf: &Shelf) {
    let theme = tokens(ui.ctx());
    if let Some(error) = &shelf.error {
        ui.add(
            Label::new(error.as_str())
                .font(TextRole::Subheadline)
                .color(theme.danger.background),
        );
        if ui
            .add(Button::new(l("Réessayer", "Try again")).small())
            .clicked()
        {
            app.retry_services();
        }
    }
    if !shelf.ready {
        spinner(ui);
        return;
    }
    // The status column is as wide as the longest status, so the names
    // keep the rest of the room and the columns line up from row to row.
    let status_width = {
        use fastframe_fonts::Weight;
        let theme = tokens(ui.ctx());
        let painter = ui.painter();
        let width = |text: String, font| {
            painter
                .layout_no_wrap(text, font, theme.foreground)
                .size()
                .x
        };
        shelf
            .services
            .iter()
            .map(|source| {
                let (word, detail, _) = status(&source.access, &theme);
                width(word.to_string(), Weight::Medium.font_id(13.0))
                    .max(width(detail, Weight::Regular.font_id(12.0)))
            })
            .fold(0.0, f32::max)
            .clamp(76.0, 176.0)
            + 24.0
    };
    for source in &shelf.services {
        row(app, ui, source, status_width);
    }
    ui.add_space(10.0);
    add_service(app, ui, shelf);
    ui.add_space(14.0);
    ui.add(
        Label::new(l(
            "L'app Sonos ne partage pas ses accès avec les autres apps : pour chercher dans un service, Ondes demande sa propre autorisation, sur la page du service. Elle reste sur ce Mac et ne sert qu'à chercher. La lecture passe toujours par le compte lié à vos enceintes, sans rien de plus.",
            "The Sonos app doesn't share its access with other apps: to search a service, Ondes asks for its own authorization, on the service's page. It stays on this Mac and is only used for searching. Playback always goes through the account linked to your speakers, nothing more.",
        ))
            .font(TextRole::Caption)
            .color(theme.muted_foreground),
    );
    ui.add_space(24.0);
}

/// A menu of the other services the players offer, to list one that no
/// favourite uses yet.
fn add_service(app: &mut App, ui: &mut Ui, shelf: &Shelf) {
    if shelf.offered.is_empty() {
        return;
    }
    let theme = tokens(ui.ctx());
    ui.menu_button(
        egui::RichText::new(l("Ajouter un service…", "Add a service…")).color(theme.foreground),
        |ui| {
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for (id, name) in &shelf.offered {
                        if ui.button(name.as_str()).clicked() {
                            app.library.ask(Ask::Add(*id));
                            ui.close();
                        }
                    }
                });
        },
    );
}

/// What a service's status says, and the colour of its dot.
fn status(access: &Access, theme: &fastframe_ui::Tokens) -> (&'static str, String, egui::Color32) {
    match access {
        Access::Open => (
            l("Prêt", "Ready"),
            l("sans compte", "no account").into(),
            theme.success.background,
        ),
        Access::Ready => (
            l("Prêt", "Ready"),
            l("recherche autorisée", "search allowed").into(),
            theme.success.background,
        ),
        Access::SignIn => (
            l("À autoriser", "Not authorized"),
            String::new(),
            theme.warning.background,
        ),
        Access::Waiting(_) => (
            l("En attente", "Waiting"),
            l("validez dans le navigateur", "confirm in the browser").into(),
            theme.primary.background,
        ),
        Access::Failed(error) => (l("Échec", "Failed"), error.clone(), theme.danger.background),
    }
}

/// A line of text and, when `second` is not empty, a muted text under
/// it on up to `rows` lines, the whole centred on `at.y`. Returns the
/// first line's top and height.
fn two_lines(
    ui: &Ui,
    at: egui::Pos2,
    width: f32,
    (first, size): (&str, f32),
    second: &str,
    rows: usize,
) -> (f32, f32) {
    use fastframe_fonts::Weight;
    let theme = tokens(ui.ctx());
    let galley = one_line(
        ui,
        first,
        Weight::Medium.font_id(size),
        theme.foreground,
        width,
    );
    let height = galley.size().y;
    let below = (!second.is_empty()).then(|| {
        let color = theme.muted_foreground;
        let mut job = egui::text::LayoutJob::simple(
            second.to_string(),
            Weight::Regular.font_id(12.0),
            color,
            width,
        );
        job.wrap.max_rows = rows;
        job.wrap.overflow_character = Some('…');
        ui.painter().layout_job(job)
    });
    let total = height + below.as_ref().map_or(0.0, |g| g.size().y + 2.0);
    let top = at.y - total / 2.0;
    ui.painter()
        .galley(pos2(at.x, top), galley, theme.foreground);
    if let Some(below) = below {
        ui.painter().galley(
            pos2(at.x, top + height + 2.0),
            below,
            theme.muted_foreground,
        );
    }
    (top, height)
}

/// One service: its name and what it holds, its status in a column of
/// its own, then the one thing to do and a menu for the rest.
fn row(app: &mut App, ui: &mut Ui, source: &Source, status_width: f32) {
    const ACTIONS: f32 = 168.0;
    let theme = tokens(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), LINE_HEIGHT),
        egui::Sense::hover(),
    );
    rule(ui, rect.x_range(), rect.bottom(), 0.5);
    let y = rect.center().y;

    // The logo, the name, and what it can find.
    const LOGO: f32 = 32.0;
    let logo = egui::Rect::from_min_size(pos2(rect.left(), y - LOGO / 2.0), vec2(LOGO, LOGO));
    app.logos.paint(ui, source.id, logo);
    let left = rect.left() + LOGO + 12.0;
    let text_width = (rect.width() - LOGO - 12.0 - ACTIONS - status_width - 16.0).max(80.0);
    let kinds: Vec<&str> = source.kinds.iter().map(|k| k.plural()).collect();
    let kinds = crate::widgets::capitalized(&kinds.join(", ").to_lowercase());
    two_lines(
        ui,
        pos2(left, y),
        text_width,
        (&source.name, 14.0),
        &kinds,
        2,
    );

    // The status: a dot, a word, and a detail under it.
    let (word, detail, dot) = status(&source.access, &theme);
    let left = rect.right() - ACTIONS - status_width;
    let (word_y, word_height) = two_lines(
        ui,
        pos2(left + 16.0, y),
        status_width - 24.0,
        (word, 13.0),
        &detail,
        1,
    );
    ui.painter()
        .circle_filled(pos2(left + 4.0, word_y + word_height / 2.0), 4.0, dot);

    // The one thing to do, then the rest in a menu.
    let slot = egui::Rect::from_min_max(
        pos2(rect.right() - ACTIONS, rect.top()),
        rect.right_bottom(),
    );
    let mut actions = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(slot)
            .layout(Layout::right_to_left(Align::Center)),
    );
    actions.spacing_mut().item_spacing.x = 4.0;
    let mut menu: Vec<(&str, Ask)> = Vec::new();
    match &source.access {
        Access::Ready => menu.push((
            l("Retirer l'autorisation", "Remove authorization"),
            Ask::SignOut(source.id),
        )),
        Access::Waiting(_) => menu.push((l("Annuler", "Cancel"), Ask::SignOut(source.id))),
        _ => {}
    }
    if source.added {
        menu.push((
            l("Retirer de la liste", "Remove from list"),
            Ask::Remove(source.id),
        ));
    }
    // The menu's slot is the same width on every line, so the buttons
    // line up whether a menu shows or not.
    actions.allocate_ui_with_layout(
        vec2(32.0, LINE_HEIGHT),
        Layout::centered_and_justified(egui::Direction::LeftToRight),
        |ui| {
            if menu.is_empty() {
                ui.allocate_exact_size(vec2(32.0, 1.0), egui::Sense::hover());
                return;
            }
            let more = icon_button(ui, Icon::More, l("Plus d'actions", "More actions"), false);
            egui::Popup::menu(&more).show(|ui| {
                for (label, ask) in menu {
                    if ui.button(label).clicked() {
                        app.library.ask(ask);
                        ui.close();
                    }
                }
            });
        },
    );
    match &source.access {
        Access::SignIn | Access::Failed(_) => {
            let sign_in = Button::new(l("Autoriser", "Authorize"))
                .small()
                .icon(Icon::Link.image(theme.foreground, 14.0));
            if actions.add(sign_in).clicked() {
                app.library.ask(Ask::SignIn(source.id));
            }
        }
        Access::Waiting(url) => {
            let again = Button::new(l("Rouvrir la page", "Reopen page"))
                .small()
                .icon(Icon::External.image(theme.foreground, 14.0));
            if actions.add(again).clicked() {
                crate::library::open_in_browser(url);
            }
        }
        Access::Open | Access::Ready => {}
    }
}
