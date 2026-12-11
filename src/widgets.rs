//! Small pieces the views share: icon buttons, cover art, times, and the
//! sliders' local values while they are dragged.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::{Color32, CornerRadius, Rect, Sense, Ui, Vec2};
use fastframe_ui::{Button, Rounded, button_styles, tokens};

use crate::engine::Source;
use crate::i18n::{Lang, l, lang};
use crate::icons::Icon;

/// A shortcut written with the Mac's keys ("⌥⌘S"), as this system
/// writes it: unchanged on the Mac, "Ctrl+Alt+S" on Linux.
pub fn keys(mac: &str) -> String {
    if cfg!(target_os = "macos") {
        return mac.to_string();
    }
    mac.replace("⌥⌘", "Ctrl+Alt+").replace('⌘', "Ctrl+")
}

/// A round icon button with no frame until hovered.
pub fn icon_button(ui: &mut Ui, icon: Icon, tip: &str, selected: bool) -> egui::Response {
    let color = tokens(ui.ctx()).foreground;
    ui.add(
        Button::icon_only(icon.image(color, 16.0))
            .small()
            .style(&button_styles::Ghost)
            .rounded(Rounded::Full)
            .selected(selected)
            .tooltip(tip),
    )
}

/// A play mode's button (shuffle, repeat): on, its icon takes `accent`
/// with a dot under it, as a light that is lit.
pub fn mode_button(
    ui: &mut Ui,
    icon: Icon,
    tip: &str,
    on: bool,
    accent: Color32,
) -> egui::Response {
    let color = if on {
        accent
    } else {
        tokens(ui.ctx()).foreground
    };
    let response = ui.add(
        Button::icon_only(icon.image(color, 16.0))
            .small()
            .style(&button_styles::Ghost)
            .rounded(Rounded::Full)
            .tooltip(tip),
    );
    if on {
        let rect = response.rect;
        ui.painter().circle_filled(
            egui::pos2(rect.center().x, rect.bottom() - 1.0),
            2.0,
            accent,
        );
    }
    response
}

/// A small chip button, filled when `selected`; true when clicked.
pub fn chip(ui: &mut Ui, label: &str, selected: bool) -> bool {
    ui.add(
        Button::new(label)
            .xsmall()
            .style(&button_styles::Ghost)
            .selected(selected),
    )
    .clicked()
}

/// A button that asks twice: the first press reads "Confirmer", the
/// second one returns true. A click elsewhere disarms it.
pub fn confirm_button(
    ui: &mut Ui,
    id: &'static str,
    idle: &str,
    enabled: bool,
    size: fastframe_ui::Size,
) -> bool {
    let id = egui::Id::unique(id);
    let armed = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let button = Button::new(if armed {
        l("Confirmer", "Confirm")
    } else {
        idle
    })
    .size(size)
    .style(&button_styles::Ghost)
    .disabled(!enabled);
    let response = ui.add(button);
    if response.clicked() {
        ui.data_mut(|d| d.insert_temp(id, !armed));
        armed
    } else {
        if armed && response.clicked_elsewhere() {
            ui.data_mut(|d| d.insert_temp(id, false));
        }
        false
    }
}

/// What a stream is made of, on one line: its codec in a small outlined
/// tag, its figures, then "Hi-Res" or "Sans perte" for a lossless one.
/// `compact` leaves "Sans perte" out when the codec already says it.
/// How wide [`battery`] draws.
pub const BATTERY_WIDTH: f32 = 17.0;

/// A portable speaker's battery as a small gauge, its left edge at `left`:
/// green while it charges, red when it runs low.
pub fn battery(painter: &egui::Painter, left: egui::Pos2, battery: crate::sonos::Battery) {
    let theme = tokens(painter.ctx());
    let body = Rect::from_min_size(
        egui::pos2(left.x, left.y - 4.0),
        Vec2::new(BATTERY_WIDTH - 2.0, 8.0),
    );
    let outline = theme.muted_foreground.gamma_multiply(0.8);
    painter.rect_stroke(
        body,
        2.0,
        egui::Stroke::new(1.0, outline),
        egui::StrokeKind::Inside,
    );
    painter.rect_filled(
        Rect::from_min_size(
            egui::pos2(body.right() + 0.5, left.y - 1.75),
            Vec2::new(1.5, 3.5),
        ),
        0.5,
        outline,
    );
    let fill = if battery.charging {
        theme.success.background
    } else if battery.level <= 20 {
        theme.danger.background
    } else {
        theme.muted_foreground
    };
    let inner = body.shrink(2.0);
    let width = (inner.width() * f32::from(battery.level) / 100.0).max(1.0);
    painter.rect_filled(
        Rect::from_min_size(inner.min, Vec2::new(width, inner.height())),
        1.0,
        fill,
    );
}

/// "Batterie 87 %", "Batterie 100 %, en charge".
pub fn battery_text(battery: crate::sonos::Battery) -> String {
    let mut text = match lang() {
        Lang::Fr => format!("Batterie {}\u{202f}%", battery.level),
        Lang::En => format!("Battery {}%", battery.level),
    };
    if battery.charging {
        text.push_str(l(", en charge", ", charging"));
    }
    text
}

/// A stream's quality: its codec, its detail and, for Hi-Res or
/// immersive sound, a mark in `accent`.
pub fn quality(ui: &mut Ui, quality: &crate::quality::Quality, compact: bool, accent: Color32) {
    let theme = tokens(ui.ctx());
    let tag = |ui: &mut Ui, text: &str, fill: Color32, stroke: Color32, color: Color32| {
        egui::Frame::new()
            .fill(fill)
            .stroke(egui::Stroke::new(1.0, stroke))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(egui::Margin::symmetric(5, 1))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(text)
                        .font(fastframe_fonts::Weight::Medium.font_id(10.5))
                        .color(color),
                );
            });
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let muted = theme.muted_foreground;
        match quality.codec.map(crate::quality::codec_label) {
            Some(codec) if quality.immersive() => {
                tag(ui, codec, accent, accent, theme.primary.foreground);
            }
            Some(codec) => tag(
                ui,
                codec,
                Color32::TRANSPARENT,
                muted.gamma_multiply(0.6),
                muted,
            ),
            None => {}
        }
        let detail = quality.detail();
        if !detail.is_empty() {
            ui.label(
                egui::RichText::new(detail)
                    .font(fastframe_fonts::Weight::Regular.font_id(11.5))
                    .color(muted),
            );
        }
        if quality.hi_res() {
            tag(ui, "Hi-Res", accent, accent, theme.primary.foreground);
        } else if quality.lossless && !(compact && quality.codec.is_some()) {
            tag(
                ui,
                l("Sans perte", "Lossless"),
                theme.border.gamma_multiply(0.5),
                Color32::TRANSPARENT,
                muted,
            );
        }
    });
}

/// A small spinner for what loads.
pub fn spinner(ui: &mut Ui) {
    ui.add(fastframe_ui::Progress::new().size(fastframe_ui::Size::Small));
}

/// A hairline across `x` at `y`, in the border colour at `alpha`.
pub fn rule(ui: &Ui, x: egui::Rangef, y: f32, alpha: f32) {
    let color = tokens(ui.ctx()).border.gamma_multiply(alpha);
    ui.painter().hline(x, y, egui::Stroke::new(1.0, color));
}

/// `seconds` as a clock: `3:07`, or `1:02:07` past an hour.
pub fn clock(seconds: u32) -> String {
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

/// A length for people, to the nearest minute: `2 h 41` or `38 min`.
pub fn length(seconds: u32) -> String {
    let minutes = (seconds + 30) / 60;
    if minutes >= 60 {
        format!("{} h {:02}", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} min")
    }
}

/// The picture for what a group plays: its cover, or a quiet tile with
/// the source's icon until the cover arrives or when there is none.
pub fn art(
    ui: &mut Ui,
    url: Option<&str>,
    source: &Source,
    side: f32,
    radius: u8,
) -> egui::Response {
    let icon = match source {
        Source::Radio => Icon::Radio,
        Source::Tv => Icon::Tv,
        Source::LineIn => Icon::LineIn,
        Source::Nothing => Icon::Speaker,
        _ => Icon::Disc,
    };
    cover(ui, url, icon, side, radius)
}

/// A cover that failed to load: egui keeps the failure for as long as the
/// app runs, so it is forgotten after a while and asked for again. A
/// speaker can fail to serve a cover for a moment, while the menu bar,
/// which downloads it on its own, shows it.
fn retry_later(ctx: &egui::Context, url: &str) {
    let id = egui::Id::unique(("cover-retry", url));
    let now = ctx.input(|i| i.time);
    let (due, attempts) = ctx
        .data(|d| d.get_temp::<(f64, u32)>(id))
        .unwrap_or((now + retry_wait(0), 0));
    if now >= due {
        ctx.forget_image(url);
        let attempts = attempts + 1;
        ctx.data_mut(|d| d.insert_temp(id, (now + retry_wait(attempts), attempts)));
    } else {
        ctx.data_mut(|d| d.insert_temp(id, (due, attempts)));
        ctx.request_repaint_after(Duration::from_secs_f64(due - now));
    }
}

/// Seconds before asking again for a cover that failed `attempts` times
/// already: soon at first, then less and less often.
fn retry_wait(attempts: u32) -> f64 {
    (3.0 * 2f64.powi(attempts.min(10) as i32)).min(300.0)
}

/// A veil and a turning wheel over a cover while the players catch up
/// with a click.
pub fn waiting_over(ui: &Ui, rect: Rect, radius: u8) {
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(radius),
        Color32::from_black_alpha(110),
    );
    let wheel = (rect.width() * 0.2).clamp(12.0, 28.0);
    fastframe_ui::Progress::new()
        .color(Color32::WHITE)
        .paint_at(
            ui,
            Rect::from_center_size(rect.center(), Vec2::splat(wheel)),
        );
    ui.ctx().request_repaint();
}

/// How covers and logos are sampled. They come at 128 to 600 pixels and
/// show at 14 to 300 points; mipmaps keep the small ones smooth instead
/// of aliased.
pub const SMOOTH: egui::TextureOptions = egui::TextureOptions {
    mipmap_mode: Some(egui::TextureFilter::Linear),
    ..egui::TextureOptions::LINEAR
};

/// A cover, or `fallback` on a quiet tile while it loads or when there
/// is none.
pub fn cover(
    ui: &mut Ui,
    url: Option<&str>,
    fallback: Icon,
    side: f32,
    radius: u8,
) -> egui::Response {
    let theme = tokens(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let corner = CornerRadius::same(radius);
    let painter = ui.painter_at(rect.expand(24.0));
    if side > 100.0 {
        // The one shadow in the app: a sleeve resting on a shelf.
        let shadow = egui::epaint::Shadow {
            offset: [0, 6],
            blur: 20,
            spread: 0,
            color: Color32::from_black_alpha(if theme.dark { 100 } else { 40 }),
        };
        painter.add(shadow.as_shape(rect, corner));
    }
    painter.rect_filled(rect, corner, theme.muted);
    let image = url.map(|url| {
        egui::Image::new(url)
            .texture_options(SMOOTH)
            .corner_radius(corner)
            .show_loading_spinner(false)
    });
    let loaded =
        image
            .as_ref()
            .is_some_and(|image| match image.load_for_size(ui.ctx(), rect.size()) {
                Ok(egui::load::TexturePoll::Ready { .. }) => true,
                Err(egui::load::LoadError::Loading(_)) => {
                    url.inspect(|url| retry_later(ui.ctx(), url));
                    false
                }
                _ => false,
            });
    match image {
        Some(image) if loaded => image.paint_at(ui, rect),
        // No picture, or one still loading or broken: the icon.
        _ => {
            let size = (side * 0.3).round().max(12.0);
            let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(size));
            fallback
                .image(theme.muted_foreground, size)
                .paint_at(ui, icon_rect);
        }
    }
    // A hairline inside the edge keeps a dark cover from melting into a
    // dark window.
    let edge = if theme.dark {
        Color32::from_white_alpha(18)
    } else {
        Color32::from_black_alpha(20)
    };
    painter.rect_stroke(rect, corner, (1.0, edge), egui::StrokeKind::Inside);
    response
}

/// Small figures beside text: times, counts, a service's answer time.
pub fn mono(size: f32) -> egui::FontId {
    egui::FontId::monospace(size)
}

/// Slider values the user is moving. While a slider is held, and for a
/// moment after, it shows what the hand set rather than what the player
/// last reported, so it never jumps under the pointer.
#[derive(Default)]
pub struct Levels {
    values: HashMap<String, (f32, Instant)>,
}

impl Levels {
    pub fn get(&self, key: &str, reported: f32) -> f32 {
        match self.values.get(key) {
            Some((value, at)) if at.elapsed() < Duration::from_millis(2500) => *value,
            _ => reported,
        }
    }

    pub fn set(&mut self, key: &str, value: f32) {
        self.values.insert(key.to_string(), (value, Instant::now()));
    }
}

/// One line of a list, as Explore, the history and the side panel draw
/// them: a time, a cover, a title over a subtitle, a tag and a figure in
/// small mono columns, and buttons that show while the pointer is on the
/// line, the last one opening its menu.
pub struct Line<'a> {
    pub lead: Option<String>,
    pub art: Option<&'a str>,
    pub icon: Icon,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub tag: &'a str,
    /// The service's logo, before the tag.
    pub tag_logo: Option<&'a str>,
    pub figure: String,
    pub actions: &'a [(Icon, &'a str, Act)],
    /// A "more" button after the others, for the line's menu.
    pub menu: bool,
    /// Opens on more lines: a chevron at the end, and a click opens it.
    pub opens: bool,
    /// The picture at the start; an album's tracks go without.
    pub cover: bool,
    /// Parts of the subtitle that open a page (an artist, an album), with
    /// their tooltip; they come first, before `subtitle`.
    pub links: &'a [(&'a str, &'a str)],
    /// What plays now, in a queue: a quiet fill and an amber title.
    pub current: bool,
    /// The side panel's narrower line: its buttons take the figure's
    /// place while the pointer is on it, not a column of their own.
    pub dense: bool,
    /// Keeps the figure's column when this line has no figure, so its tag
    /// lines up with the tags of lines that have one. A list that never
    /// shows a figure gives that room to the title.
    pub figure_room: bool,
}

impl Default for Line<'_> {
    fn default() -> Self {
        Self {
            lead: None,
            art: None,
            icon: Icon::Track,
            title: "",
            subtitle: "",
            tag: "",
            tag_logo: None,
            figure: String::new(),
            actions: &[],
            menu: false,
            opens: false,
            cover: true,
            links: &[],
            current: false,
            dense: false,
            figure_room: true,
        }
    }
}

/// What a line's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Play,
    PlayNext,
    AddToQueue,
    /// Look the line up in the services.
    LookUp,
    /// Take it out of the queue.
    Remove,
}

/// What a line did: the line's response, and which of its buttons was
/// pressed.
pub struct LineResponse {
    pub response: egui::Response,
    pub action: Option<Act>,
    /// Which of the subtitle's links was clicked.
    pub link: Option<usize>,
    /// Where the cover sits, to draw over it.
    pub cover: Option<Rect>,
    /// The "more" button, to hang the menu on, while it shows.
    pub more: Option<egui::Response>,
    /// The menu's popup: the line keeps its buttons while it is open.
    pub menu_id: egui::Id,
}

pub const LINE_HEIGHT: f32 = 56.0;
pub const DENSE_HEIGHT: f32 = 52.0;

/// Room left at the right of a line for the scroll bar.
pub const SCROLL_GUTTER: f32 = 16.0;

const BUTTON: f32 = 30.0;
/// Below this width for the title, a line shows its service as a logo
/// alone.
const TITLE_ROOM: f32 = 220.0;

pub fn line(ui: &mut Ui, line: &Line) -> LineResponse {
    let theme = tokens(ui.ctx());
    let width = ui.available_width();
    let height = if line.dense {
        DENSE_HEIGHT
    } else {
        LINE_HEIGHT
    };
    let (whole, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let menu_id = response.id.with("menu");
    let mut shown = LineResponse {
        action: None,
        link: None,
        cover: None,
        more: None,
        menu_id,
        response,
    };
    if !ui.is_rect_visible(whole) {
        return shown;
    }
    let response = shown.response.clone();
    // Lines sit in scroll areas: keep the hover and the buttons clear of
    // the scroll bar.
    let rect = Rect::from_min_max(
        whole.min,
        egui::pos2(whole.right() - SCROLL_GUTTER, whole.bottom()),
    );
    // While its menu is open, a line stays as under the pointer, so the
    // button the menu hangs on stays.
    let menu_open = egui::Popup::is_id_open(ui.ctx(), menu_id)
        || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let hovered = ui.rect_contains_pointer(whole) || menu_open;
    let back = rect.expand2(Vec2::new(8.0, -2.0));
    if line.current {
        ui.painter().rect_filled(back, 6.0, theme.list.active);
    } else if hovered {
        ui.painter().rect_filled(back, 6.0, theme.list.hover);
    }
    let y = rect.center().y;
    let mut x = rect.left();
    if let Some(lead) = &line.lead {
        ui.painter().text(
            egui::pos2(x, y),
            egui::Align2::LEFT_CENTER,
            lead,
            mono(11.0),
            theme.muted_foreground,
        );
        // A time ("15:04") takes its column; a track's number less.
        x += if lead.chars().count() <= 2 {
            32.0
        } else {
            48.0
        };
    }
    if line.cover {
        let (side, radius) = if line.dense { (38.0, 5) } else { (44.0, 6) };
        let mut cover_ui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(
            egui::pos2(x, y - side / 2.0),
            Vec2::splat(side),
        )));
        shown.cover = Some(cover(&mut cover_ui, line.art, line.icon, side, radius).rect);
        x += side + 12.0;
    }

    // From the right: the figure or the chevron, the tag, then the
    // buttons. They show only while the pointer is on the line, over the
    // end of its text, so no empty column waits for them.
    let buttons = line.actions.len() + usize::from(line.menu);
    let show_buttons = hovered && buttons > 0;
    let buttons_width = if show_buttons {
        buttons as f32 * BUTTON + 4.0
    } else {
        0.0
    };
    // In the panel the buttons take the figure's place.
    let figure = if line.dense && show_buttons {
        ""
    } else {
        line.figure.as_str()
    };
    // The figure's column also holds an album's chevron, and a tag keeps
    // it even without either, so every tag of a list lines up; a list
    // that never shows a figure gives that room to the title.
    let steady = !line.dense && (!line.figure.is_empty() || line.opens);
    let figure_width = if !figure.is_empty() || steady || (line.figure_room && !line.tag.is_empty())
    {
        52.0
    } else {
        0.0
    };
    let right = rect.right();
    let tag_right = right - figure_width;
    let logo = 14.0;
    // Before a figure's column the tag takes a column of its own, so the
    // tags line up; at the end of the line it ends with its text.
    let fit = figure_width == 0.0;
    let tag_text = match (line.tag.is_empty(), fit) {
        (true, _) => 0.0,
        (false, true) => {
            one_line(
                ui,
                line.tag,
                mono(11.0),
                theme.muted_foreground,
                f32::INFINITY,
            )
            .size()
            .x + 4.0
        }
        (false, false) => 112.0,
    };
    let logo_width = if line.tag_logo.is_some() {
        logo + 6.0
    } else {
        0.0
    };
    let full_tag = tag_text + logo_width;
    // A narrow list keeps the service's logo and drops its name, which
    // shows on hover: the title needs the room more.
    let short_tag = line.tag_logo.is_some() && tag_right - full_tag - x - 12.0 < TITLE_ROOM;
    let tag_width = match (short_tag, fit) {
        (false, _) => full_tag,
        (true, true) => logo + 4.0,
        (true, false) => logo + 12.0,
    };
    if !figure.is_empty() {
        ui.painter().text(
            egui::pos2(right - 8.0, y),
            egui::Align2::RIGHT_CENTER,
            figure,
            mono(11.5),
            theme.muted_foreground,
        );
    }
    if line.opens {
        let size = 14.0;
        let at = Rect::from_center_size(egui::pos2(right - 14.0, y), Vec2::splat(size));
        Icon::Open
            .image(theme.muted_foreground, size)
            .paint_at(ui, at);
    }
    if !line.tag.is_empty() {
        let tag_left = tag_right - tag_width;
        if let Some(uri) = line.tag_logo {
            let rect = Rect::from_min_size(egui::pos2(tag_left, y - logo / 2.0), Vec2::splat(logo));
            egui::Image::new(uri)
                .texture_options(SMOOTH)
                .corner_radius(egui::CornerRadius::same(3))
                .paint_at(ui, rect);
            if short_tag {
                ui.interact(rect, response.id.with("service"), Sense::hover())
                    .on_hover_text(line.tag);
            }
        }
    }
    if !line.tag.is_empty() && !short_tag {
        let tag_left = tag_right - tag_width + logo_width;
        let room = tag_right - tag_left - if fit { 0.0 } else { 12.0 };
        let galley = one_line(ui, line.tag, mono(11.0), theme.muted_foreground, room);
        ui.painter().galley(
            egui::pos2(tag_left, y - galley.size().y / 2.0),
            galley,
            theme.muted_foreground,
        );
    }
    let buttons_right = tag_right - tag_width;
    let text_width = (buttons_right - buttons_width - x - 12.0).max(40.0);
    let title_color = if line.current {
        theme.primary.background
    } else {
        theme.foreground
    };
    let title = one_line(
        ui,
        line.title,
        fastframe_fonts::Weight::Medium.font_id(13.0),
        title_color,
        text_width,
    );
    let two = !line.subtitle.is_empty() || !line.links.is_empty();
    let title_y = if two {
        y - title.size().y + 1.0
    } else {
        y - title.size().y / 2.0
    };
    ui.painter()
        .galley(egui::pos2(x, title_y), title, title_color);
    if two {
        let font = fastframe_fonts::Weight::Regular.font_id(12.0);
        let muted = theme.muted_foreground;
        let end = x + text_width;
        let mut at = x;
        // Each link, then a dot, then the rest, as long as room is left.
        for (index, (text, tip)) in line.links.iter().enumerate() {
            if index > 0 && end - at < 48.0 {
                break;
            }
            if index > 0 {
                at += draw_part(ui, " · ", &font, muted, at, y, end);
            }
            let start = at;
            at += draw_part(
                ui,
                text,
                &font,
                theme.foreground.gamma_multiply(0.75),
                at,
                y,
                end,
            );
            let area = Rect::from_min_max(egui::pos2(start, y + 1.0), egui::pos2(at, y + 18.0));
            let part = ui.interact(area, response.id.with(("lien", index)), Sense::click());
            if part.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                ui.painter()
                    .hline(area.x_range(), area.bottom() - 1.0, (1.0, muted));
            }
            if part.on_hover_text(*tip).clicked() {
                shown.link = Some(index);
            }
        }
        // The rest only with room for more than its dot.
        if !line.subtitle.is_empty() && end - at > 48.0 {
            if !line.links.is_empty() {
                at += draw_part(ui, " · ", &font, muted, at, y, end);
            }
            draw_part(ui, line.subtitle, &font, muted, at, y, end);
        }
    }

    if show_buttons {
        let slot = Rect::from_min_max(
            egui::pos2(buttons_right - buttons_width, rect.top()),
            egui::pos2(buttons_right, rect.bottom()),
        );
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(slot)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        row.spacing_mut().item_spacing.x = 2.0;
        if line.menu {
            shown.more = Some(icon_button(
                &mut row,
                Icon::More,
                l("Plus d'actions", "More actions"),
                false,
            ));
        }
        for (icon, tip, act) in line.actions.iter().rev() {
            if icon_button(&mut row, *icon, tip, false).clicked() {
                shown.action = Some(*act);
            }
        }
    }
    shown
}

/// A piece of a subtitle at `x`, cut to end before `end`; returns its
/// width.
fn draw_part(
    ui: &Ui,
    text: &str,
    font: &egui::FontId,
    color: Color32,
    x: f32,
    y: f32,
    end: f32,
) -> f32 {
    if end - x < 8.0 {
        return 0.0;
    }
    let galley = one_line(ui, text, font.clone(), color, end - x);
    let width = galley.size().x;
    ui.painter().galley(egui::pos2(x, y + 2.0), galley, color);
    width
}

/// Text on one line, cut with an ellipsis to `width`.
pub fn one_line(
    ui: &Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_string(),
        egui::TextFormat::simple(font, color),
    );
    job.wrap.max_width = width.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    ui.fonts_mut(|f| f.layout_job(job))
}

/// The text with a capital at the start: "radio" reads "Radio".
pub fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

/// Lower case without accents, so "eta" finds "SdB Étage".
pub fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

/// Whether every word is in the text, ignoring case and accents; the
/// words are folded already.
pub fn matches(text: &str, words: &[String]) -> bool {
    let text = fold(text);
    words.iter().all(|w| text.contains(w.as_str()))
}

/// The words of a query, folded for [`matches`].
pub fn words(query: &str) -> Vec<String> {
    query.split_whitespace().map(fold).collect()
}

#[cfg(test)]
mod text_tests {
    use super::*;

    #[test]
    fn shortcuts_use_the_keys_of_the_system() {
        if cfg!(target_os = "macos") {
            assert_eq!(keys("⌥⌘S"), "⌥⌘S");
            assert_eq!(keys("⌘1"), "⌘1");
        } else {
            assert_eq!(keys("⌥⌘S"), "Ctrl+Alt+S");
            assert_eq!(keys("⌘1"), "Ctrl+1");
            assert_eq!(keys("⌘←"), "Ctrl+←");
        }
    }

    #[test]
    fn a_broken_cover_is_asked_again_less_and_less_often() {
        assert_eq!(retry_wait(0), 3.0);
        assert_eq!(retry_wait(1), 6.0);
        assert_eq!(retry_wait(4), 48.0);
        // Then every five minutes at most.
        assert_eq!(retry_wait(7), 300.0);
        assert_eq!(retry_wait(u32::MAX), 300.0);
    }

    #[test]
    fn lengths_round_to_the_nearest_minute() {
        assert_eq!(length(29), "0 min");
        assert_eq!(length(30), "1 min");
        assert_eq!(length(52 * 60 + 20), "52 min");
        assert_eq!(length(72 * 60), "1 h 12");
    }

    #[test]
    fn matching_ignores_case_and_accents() {
        assert!(matches("Électro Matinale", &words("electro MAT")));
        assert!(matches("anything", &words("  ")));
        assert!(!matches("FIP Jazz", &words("rock")));
    }
}
