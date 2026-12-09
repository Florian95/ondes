//! The bubble the volume keys show, where macOS would show its own: the
//! group, its volume as a bar and a figure, for a moment.

use std::time::{Duration, Instant};

use egui::{Stroke, Ui, pos2, vec2};
use fastframe_fonts::Weight;
use fastframe_ui::tokens;

use crate::app::App;
use crate::i18n::l;
use crate::icons::Icon;
use crate::widgets::mono;

const SIZE: [f32; 2] = [280.0, 64.0];
/// How long it stays after the last press.
pub const SHOWN: Duration = Duration::from_millis(1400);

/// What the last press set.
#[derive(Clone, Debug)]
pub struct Shown {
    pub at: Instant,
    pub group: String,
    pub volume: u8,
    pub muted: bool,
}

/// Shows the bubble while a press is recent, under the menu bar at the
/// right, below the mini player when it is open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(shown) = app.volume_shown.clone() else {
        return;
    };
    if shown.at.elapsed() >= SHOWN {
        app.volume_shown = None;
        return;
    }
    ctx.request_repaint_after(SHOWN - shown.at.elapsed());
    let monitor = ctx
        .input(|i| i.viewport().monitor_size)
        .unwrap_or(vec2(1440.0, 900.0));
    let top = if app.mini_open {
        38.0 + crate::mini::SIZE[1] + 8.0
    } else {
        38.0
    };
    let builder = egui::ViewportBuilder::default()
        .with_title("Ondes · volume")
        .with_inner_size(SIZE)
        .with_resizable(false)
        .with_decorations(false)
        .with_titlebar_buttons_shown(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_active(false)
        .with_mouse_passthrough(true)
        .with_taskbar(false)
        .with_position(pos2(monitor.x - SIZE[0] - 12.0, top));
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("ondes-volume"),
        builder,
        |ui, _| content(ui, &shown),
    );
}

pub fn content(ui: &mut Ui, shown: &Shown) {
    let theme = tokens(ui.ctx());
    let rect = ui.max_rect();
    let painter = ui.painter();
    painter.rect(
        rect.shrink(0.5),
        14.0,
        theme.background,
        Stroke::new(1.0, theme.border),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink(16.0);
    let icon = match shown.volume {
        _ if shown.muted => Icon::Mute,
        0..=33 => Icon::VolumeLow,
        _ => Icon::Volume,
    };
    icon.image(theme.foreground, 18.0).paint_at(
        ui,
        egui::Rect::from_center_size(pos2(inner.left() + 9.0, inner.center().y), vec2(18.0, 18.0)),
    );
    let painter = ui.painter();
    let left = inner.left() + 30.0;
    let figure = if shown.muted {
        l("coupé", "muted").to_string()
    } else {
        shown.volume.to_string()
    };
    painter.text(
        pos2(left, inner.top()),
        egui::Align2::LEFT_TOP,
        &shown.group,
        Weight::Medium.font_id(13.0),
        theme.foreground,
    );
    painter.text(
        pos2(inner.right(), inner.top()),
        egui::Align2::RIGHT_TOP,
        figure,
        mono(12.0),
        theme.muted_foreground,
    );
    // The bar: the track, then the level, in amber, quiet while muted.
    let bar = egui::Rect::from_min_max(
        pos2(left, inner.bottom() - 6.0),
        pos2(inner.right(), inner.bottom() - 2.0),
    );
    painter.rect_filled(bar, 2.0, theme.border);
    let level = bar.width() * f32::from(shown.volume.min(100)) / 100.0;
    let fill = if shown.muted {
        theme.muted_foreground
    } else {
        theme.primary.background
    };
    painter.rect_filled(
        egui::Rect::from_min_size(bar.min, vec2(level, bar.height())),
        2.0,
        fill,
    );
}
