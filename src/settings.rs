//! The app's own settings, the same whatever group is on screen: its
//! look, the speakers' keys and sound, and the history. The selected
//! group's settings stay in the side panel.

use egui::{Stroke, Ui};
use fastframe_ui::{
    Label, Picker, SettingItem, TextRole, Toggle, picker_styles, toggle_styles, tokens,
};

use crate::app::App;
use crate::i18n::{Choice, Lang, l};

/// Wide enough for a row and its control, narrow enough to read.
const COLUMN: f32 = 560.0;

pub fn show(app: &mut App, ui: &mut Ui) {
    crate::app::header(
        app,
        ui,
        l("Réglages", "Settings"),
        l(
            "Pour toute l'app, quel que soit le groupe",
            "For the whole app, whatever the group",
        ),
    );
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("reglages")
        .show(ui, |ui| {
            ui.set_max_width(COLUMN.min(ui.available_width()));
            card(ui, l("Apparence", "Appearance"), |ui| appearance(app, ui));
            card(ui, l("Enceintes", "Speakers"), |ui| {
                #[cfg(target_os = "macos")]
                volume_keys(app, ui);
                stream_quality(ui);
            });
            card(ui, l("Historique", "History"), |ui| history(app, ui));
            ui.add_space(24.0);
        });
}

/// A titled group of rows on one surface, as System Settings draws them.
pub(crate) fn card(ui: &mut Ui, title: &str, rows: impl FnOnce(&mut Ui)) {
    let theme = tokens(ui.ctx());
    ui.add_space(24.0);
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.add(
            Label::new(title)
                .font(TextRole::Subheadline)
                .color(theme.muted_foreground),
        );
    });
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(theme.group_box.background)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(12.0)
        .inner_margin(egui::Margin::symmetric(16, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            rows(ui);
        });
}

/// The hairline between two rows of a card.
pub(crate) fn divider(ui: &mut Ui) {
    let theme = tokens(ui.ctx());
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, theme.border),
    );
}

/// The switch a row ends with. True when it was flipped.
fn toggle(ui: &mut Ui, on: &mut bool) -> bool {
    ui.add(
        Toggle::without_label(on)
            .style(&toggle_styles::Switch)
            .small(),
    )
    .changed()
}

fn appearance(app: &mut App, ui: &mut Ui) {
    SettingItem::new(l("Thème", "Theme")).show(ui, |ui| {
        let mut choice = ui.ctx().options(|o| o.theme_preference);
        let before = choice;
        ui.add(
            Picker::new("apparence", &mut choice)
                .items([
                    (egui::ThemePreference::System, l("Système", "System")),
                    (egui::ThemePreference::Light, l("Clair", "Light")),
                    (egui::ThemePreference::Dark, l("Sombre", "Dark")),
                ])
                .style(&picker_styles::Segmented)
                .small(),
        );
        if choice != before {
            app.set_appearance(ui.ctx(), choice);
        }
    });
    divider(ui);
    SettingItem::new(l("Langue", "Language")).show(ui, |ui| {
        let mut choice = App::language(ui.ctx());
        let before = choice;
        ui.add(
            Picker::new("langue", &mut choice)
                .items([
                    (Choice::System, l("Système", "System")),
                    (Choice::Fixed(Lang::Fr), "Français"),
                    (Choice::Fixed(Lang::En), "English"),
                ])
                .style(&picker_styles::Segmented)
                .small(),
        );
        if choice != before {
            App::set_language(ui.ctx(), choice);
        }
    });
    divider(ui);
    // Linux has no menu bar item.
    if cfg!(target_os = "macos") {
        SettingItem::new(l(
            "Pochette dans la barre des menus",
            "Cover in the menu bar",
        ))
        .description(l(
            "Remplace l'icône d'Ondes quand le groupe affiché joue.",
            "Replaces the Ondes icon while the group on screen plays.",
        ))
        .show(ui, |ui| {
            let mut cover = App::menu_cover(ui.ctx());
            if toggle(ui, &mut cover) {
                App::set_menu_cover(ui.ctx(), cover);
            }
        });
        divider(ui);
    }
    SettingItem::new(l("Teinte de la pochette", "Tint from the cover"))
        .description(l(
            "La page de lecture prend les couleurs du disque en cours.",
            "The playing view takes the colours of the record playing.",
        ))
        .show(ui, |ui| {
            let mut on = App::cover_tint(ui.ctx());
            if toggle(ui, &mut on) {
                App::set_cover_tint(ui.ctx(), on);
            }
        });
}

/// The keyboard's volume keys on the speakers, and where macOS asks for
/// the permission they need.
#[cfg(target_os = "macos")]
fn volume_keys(app: &mut App, ui: &mut Ui) {
    use crate::volume_keys::Status;
    SettingItem::new(l("Touches de volume du Mac", "Mac volume keys"))
        .description(l(
            "Règlent le groupe affiché tant qu'il joue. \
             Option et Maj pour un pas plus fin.",
            "Set the volume of the group on screen while it plays. \
             Option and Shift for finer steps.",
        ))
        .show(ui, |ui| {
            let mut on = App::volume_keys_on(ui.ctx());
            if toggle(ui, &mut on) {
                app.set_volume_keys(ui.ctx(), on);
            }
        });
    if app.volume_keys_status() == Some(Status::Waiting) {
        divider(ui);
        SettingItem::new(l("Autorisation à donner", "Permission needed"))
            .description(l(
                "Réglages Système > Confidentialité et sécurité > Accessibilité",
                "System Settings > Privacy & Security > Accessibility",
            ))
            .show(ui, |ui| {
                if ui.add(fastframe_ui::Button::new(l("Ouvrir", "Open")).small()).clicked() {
                    let _ = std::process::Command::new("open")
                        .arg(
                            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
                        )
                        .spawn();
                }
            });
        // Allowed in System Settings: say so once the tap starts.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));
    }
    divider(ui);
}

/// What Ondes reads of the sound.
fn stream_quality(ui: &mut Ui) {
    SettingItem::new(l(
        "Codec et débit des radios",
        "Codec and bitrate of radios",
    ))
    .description(l(
        "Ondes lit le début du flux des radios et des fichiers. \
             Spotify donne ces informations sans cela.",
        "Ondes reads the start of radio and file streams. \
             Spotify gives this information without it.",
    ))
    .show(ui, |ui| {
        let mut read = App::read_quality(ui.ctx());
        if toggle(ui, &mut read) {
            App::set_read_quality(ui.ctx(), read);
        }
    });
}

/// How long the history keeps what played, whether the Macs share it,
/// and a way to empty it.
fn history(app: &mut App, ui: &mut Ui) {
    SettingItem::new(l("Garder", "Keep")).show(ui, |ui| {
        let mut days = App::history_days(ui.ctx());
        let before = days;
        ui.add(
            Picker::new("historique", &mut days)
                .items(crate::history::keep_choices())
                .style(&picker_styles::Menu)
                .small(),
        );
        if days != before {
            app.set_history_days(ui.ctx(), days);
        }
    });
    divider(ui);
    #[cfg(target_os = "macos")]
    {
        share(app, ui);
        divider(ui);
    }
    let summary = crate::journal::summary(&app.model.history);
    let summary = if summary.is_empty() {
        l("Rien pour l'instant", "Nothing yet").to_string()
    } else {
        summary
    };
    SettingItem::new(l("Vider l'historique", "Clear history"))
        .description(summary)
        .show(ui, |ui| {
            let size = fastframe_ui::Size::Small;
            crate::journal::clear_button(app, ui, "vider-historique", l("Vider", "Clear"), size);
        });
}

/// Whether the Macs of the house see one history, through iCloud Drive.
#[cfg(target_os = "macos")]
fn share(app: &mut App, ui: &mut Ui) {
    let icloud = crate::history::icloud_folder().is_some();
    let mut on = App::share_history(ui.ctx()) && icloud;
    let description = match &app.model.sharing {
        _ if !icloud => l(
            "iCloud Drive n'est pas activé sur ce Mac.",
            "iCloud Drive is off on this Mac.",
        )
        .to_string(),
        None => l(
            "Par iCloud Drive. Une écoute notée par deux Mac compte une fois.",
            "Through iCloud Drive. A listen noted by two Macs counts once.",
        )
        .to_string(),
        Some(sharing) if !sharing.reachable => l(
            "Ondes n'a pas accès à iCloud Drive : Réglages Système > \
             Confidentialité et sécurité > Fichiers et dossiers.",
            "Ondes cannot reach iCloud Drive: System Settings > \
             Privacy & Security > Files and Folders.",
        )
        .to_string(),
        Some(sharing) if sharing.macs.is_empty() => l(
            "Aucun autre Mac pour l'instant : activez-le aussi sur les autres.",
            "No other Mac yet. Turn sharing on there too.",
        )
        .to_string(),
        Some(sharing) => format!("{} {}", l("Avec", "With"), sharing.macs.join(", ")),
    };
    let mut changed = false;
    SettingItem::new(l("Partager entre mes Mac", "Share between my Macs"))
        .description(description)
        .show(ui, |ui| {
            changed = ui.add_enabled_ui(icloud, |ui| toggle(ui, &mut on)).inner;
        });
    if changed {
        app.set_share_history(ui.ctx(), on);
    }
}
