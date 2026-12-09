//! Listening stats, from the history: how many tracks a day, at which
//! hours, the artists, radios and rooms heard most over the last days,
//! and a square a day over the year.

use chrono::{Datelike, Local, NaiveDate, TimeZone, Timelike};
use egui::{Align, Align2, Color32, Layout, Rect, Sense, Ui, pos2, vec2};
use fastframe_fonts::Weight;
use fastframe_ui::{Label, TextRole, tokens};

use crate::history::{Entry, Heard, rooms};
use crate::i18n::{Lang, l, lang};
use crate::journal::{day_month, month_name};
use crate::widgets::mono;

/// How many names each ranking shows.
/// The narrowest a ranking gets in a row of three.
const RANKING_WIDTH: f32 = 220.0;
const TOP: usize = 10;

/// The year grid: this many weeks, today's last.
const WEEKS: u64 = 53;

/// The periods offered; 0 is all the history.
pub fn periods() -> [(u32, &'static str); 4] {
    [
        (7, l("7 jours", "7 days")),
        (30, l("30 jours", "30 days")),
        (365, l("1 an", "1 year")),
        (0, l("Tout", "All")),
    ]
}

/// "12 titres", "1 titre".
pub fn tracks(n: u32) -> String {
    match (n, lang()) {
        (1, Lang::Fr) => "1 titre".to_string(),
        (n, Lang::Fr) => format!("{n} titres"),
        (1, Lang::En) => "1 track".to_string(),
        (n, Lang::En) => format!("{n} tracks"),
    }
}

/// "12 écoutes", "1 écoute".
fn listens(n: u32) -> String {
    match (n, lang()) {
        (1, Lang::Fr) => "1 écoute".to_string(),
        (n, Lang::Fr) => format!("{n} écoutes"),
        (1, Lang::En) => "1 listen".to_string(),
        (n, Lang::En) => format!("{n} listens"),
    }
}

/// What sits between a label and its figure in a tip: " : " in French,
/// ": " in English.
fn colon() -> &'static str {
    l(" : ", ": ")
}

/// What a bar of the chart counts: a day, a week or a month, so a long
/// period keeps bars wide enough to read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Day,
    Week,
    Month,
}

impl Step {
    fn of(span: u32) -> Self {
        match span {
            ..=31 => Step::Day,
            32..=400 => Step::Week,
            _ => Step::Month,
        }
    }

    /// The first day of the bar `day` is counted in.
    fn start(self, day: NaiveDate) -> NaiveDate {
        match self {
            Step::Day => day,
            Step::Week => day - chrono::Days::new(u64::from(day.weekday().num_days_from_monday())),
            Step::Month => day.with_day(1).unwrap_or(day),
        }
    }

    fn after(self, start: NaiveDate) -> NaiveDate {
        match self {
            Step::Day => start + chrono::Days::new(1),
            Step::Week => start + chrono::Days::new(7),
            Step::Month => start + chrono::Months::new(1),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Step::Day => l("jour", "day"),
            Step::Week => l("semaine", "week"),
            Step::Month => l("mois", "month"),
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Stats {
    /// The period's first day.
    pub since: NaiveDate,
    /// How many days the period has.
    pub span: u32,
    pub step: Step,
    /// Tracks heard in each day, week or month from the first, today's
    /// last.
    pub bars: Vec<(NaiveDate, u32)>,
    /// Tracks heard: played ones and songs a radio aired.
    pub tracks: u32,
    pub artists: Vec<(String, u32)>,
    /// Each radio by how often it was started and the songs it aired.
    pub radios: Vec<(String, u32)>,
    pub rooms: Vec<(String, u32)>,
    /// Tracks heard by weekday, Monday first, and by hour.
    pub hours: [[u32; 24]; 7],
    /// Tracks heard each day of the last 53 weeks, from a Monday up to
    /// today, whatever the period.
    pub year: Vec<(NaiveDate, u32)>,
}

fn day_of(at: i64) -> Option<NaiveDate> {
    Local.timestamp_opt(at, 0).single().map(|t| t.date_naive())
}

/// The stats of the `days` days up to `today`, or of all the history
/// for 0, in one room or all.
pub fn compute(history: &[Entry], today: NaiveDate, days: u32, room: Option<&str>) -> Stats {
    let span = match days {
        0 => history
            .iter()
            .filter_map(|e| day_of(e.at))
            .min()
            .map_or(1, |oldest| (today - oldest).num_days().max(0) as u32 + 1),
        days => days,
    };
    let first = today - chrono::Days::new(u64::from(span) - 1);
    let step = Step::of(span);
    let mut bars = Vec::new();
    let mut start = step.start(first);
    while start <= today {
        bars.push((start, 0u32));
        start = step.after(start);
    }
    let mut artists = Vec::new();
    let mut radios = Vec::new();
    let mut by_room = Vec::new();
    let mut tracks = 0;
    let mut hours = [[0u32; 24]; 7];
    let monday = Step::Week.start(today);
    let year_first = monday - chrono::Days::new((WEEKS - 1) * 7);
    let mut year = vec![0u32; (today - year_first).num_days() as usize + 1];
    for entry in history {
        let Some(time) = Local.timestamp_opt(entry.at, 0).single() else {
            continue;
        };
        let day = time.date_naive();
        if day > today || day < first.min(year_first) {
            continue;
        }
        let where_ = rooms(&entry.room);
        if room.is_some_and(|room| !where_.contains(&room)) {
            continue;
        }
        let track = matches!(entry.heard, Heard::Track | Heard::Aired);
        if track && day >= year_first {
            year[(day - year_first).num_days() as usize] += 1;
        }
        if day < first {
            continue;
        }
        if track {
            tracks += 1;
            if let Ok(bar) = bars.binary_search_by_key(&step.start(day), |(d, _)| *d) {
                bars[bar].1 += 1;
            }
            hours[day.weekday().num_days_from_monday() as usize][time.hour() as usize] += 1;
        }
        match entry.heard {
            Heard::Track if !entry.artist.is_empty() => count(&mut artists, &entry.artist),
            Heard::Station => count(&mut radios, &entry.title),
            // A song a radio aired keeps the station as its artist.
            Heard::Aired if !entry.artist.is_empty() => count(&mut radios, &entry.artist),
            _ => {}
        }
        if track || entry.heard == Heard::Station {
            for name in where_ {
                count(&mut by_room, name);
            }
        }
    }
    Stats {
        since: first,
        span,
        step,
        bars,
        tracks,
        artists: ranked(artists),
        radios: ranked(radios),
        rooms: ranked(by_room),
        hours,
        year: year
            .into_iter()
            .enumerate()
            .map(|(i, n)| (year_first + chrono::Days::new(i as u64), n))
            .collect(),
    }
}

fn count(list: &mut Vec<(String, u32)>, name: &str) {
    match list.iter_mut().find(|(n, _)| n == name) {
        Some((_, n)) => *n += 1,
        None => list.push((name.to_string(), 1)),
    }
}

/// The most heard first, then by name; the first few only.
fn ranked(mut list: Vec<(String, u32)>) -> Vec<(String, u32)> {
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list.truncate(TOP);
    list
}

/// The weekdays from Monday, as short as the grids' rows.
fn weekdays() -> [&'static str; 7] {
    match lang() {
        Lang::Fr => ["lun", "mar", "mer", "jeu", "ven", "sam", "dim"],
        Lang::En => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
    }
}

/// The hour on a grid's top row: "15h", "3 PM".
fn hour_label(hour: usize) -> String {
    match lang() {
        Lang::Fr => format!("{hour}h"),
        Lang::En => match hour {
            0 => "12 AM".to_string(),
            1..=11 => format!("{hour} AM"),
            12 => "12 PM".to_string(),
            _ => format!("{} PM", hour - 12),
        },
    }
}

/// The grids' squares: never smaller, this far apart, after the labels
/// of the rows.
const SMALLEST: f32 = 10.0;
const GRID_GAP: f32 = 3.0;
const GRID_LEFT: f32 = 36.0;

/// The month's short name, `index` from January.
fn month_short(index: usize) -> &'static str {
    const FR: [&str; 12] = [
        "janv", "févr", "mars", "avr", "mai", "juin", "juil", "août", "sept", "oct", "nov", "déc",
    ];
    const EN: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    l(FR[index], EN[index])
}

/// A name clicked in a ranking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    Artist(String),
    Radio(String),
    Room(String),
}

/// Shows the stats; returns the name clicked in a ranking, if any.
pub fn show(ui: &mut Ui, stats: &Stats) -> Option<Picked> {
    let mut picked = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("stats")
        .show(ui, |ui| {
            // Clear of the scroll bar.
            ui.set_max_width(ui.available_width() - crate::widgets::SCROLL_GUTTER);
            ui.add_space(8.0);
            if stats.tracks == 0 && stats.radios.is_empty() {
                title(
                    ui,
                    l("Rien sur cette période", "Nothing in this period"),
                    l(
                        "Les titres et les radios écoutés tant qu'Ondes est ouvert comptent ici.",
                        "Tracks and radio stations played while Ondes is open count here.",
                    ),
                );
            } else {
                picked = period(ui, stats);
            }
            year(ui, &stats.year);
            ui.add_space(24.0);
        });
    picked
}

fn title(ui: &mut Ui, title: &str, caption: &str) {
    ui.add(Label::new(title).font(TextRole::Headline));
    ui.add(
        Label::new(caption)
            .font(TextRole::Caption)
            .color(tokens(ui.ctx()).muted_foreground),
    );
}

/// A hairline between two parts, with room on both sides.
fn rule(ui: &mut Ui) {
    ui.add_space(32.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        egui::Stroke::new(1.0, tokens(ui.ctx()).border),
    );
    ui.add_space(28.0);
}

/// "en 7 jours", "depuis le 13 janvier".
fn over(stats: &Stats) -> String {
    let since = day_month(stats.since.day(), stats.since.month0() as usize);
    match (stats.step, lang()) {
        (Step::Day, Lang::Fr) => format!("en {} jours", stats.span),
        (Step::Day, Lang::En) if stats.span == 1 => "over 1 day".to_string(),
        (Step::Day, Lang::En) => format!("over {} days", stats.span),
        (_, Lang::Fr) => format!("depuis le {since}"),
        (_, Lang::En) => format!("since {since}"),
    }
}

/// What the chosen period holds: the rankings, the tracks by day, week
/// or month, and the hours. Returns the name clicked in a ranking.
fn period(ui: &mut Ui, stats: &Stats) -> Option<Picked> {
    let mut picked = None;
    // Each ranking: its title, how it counts, what a click does.
    type Pick = fn(String) -> Picked;
    type Count = fn(u32) -> String;
    let lists = [
        (
            l("Artistes", "Artists"),
            tracks as Count,
            l("voir l'artiste", "view the artist"),
            &stats.artists,
            Picked::Artist as Pick,
        ),
        (
            l("Radios", "Radios"),
            listens,
            l("l'écouter", "play it"),
            &stats.radios,
            Picked::Radio,
        ),
        (
            l("Pièces", "Rooms"),
            listens,
            l("n'afficher qu'elle", "show only this room"),
            &stats.rooms,
            Picked::Room,
        ),
    ];
    // Three rankings side by side when each gets room enough for a name
    // on one line. Narrower, the artists keep a column and the radios and
    // rooms, shorter lists, share the other.
    let gutter = 40.0;
    let three = ui.available_width() >= 3.0 * RANKING_WIDTH + 2.0 * gutter;
    let columns: Vec<Vec<_>> = if three {
        lists.into_iter().map(|list| vec![list]).collect()
    } else {
        let mut lists = lists.into_iter();
        let artists = lists.next().into_iter().collect();
        vec![artists, lists.collect()]
    };
    let count = columns.len() as f32;
    let width = ((ui.available_width() - (count - 1.0) * gutter) / count).floor();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gutter;
        for column in columns {
            ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(width);
                for (index, (title, count, hint, list, pick)) in column.into_iter().enumerate() {
                    if index > 0 {
                        ui.add_space(28.0);
                    }
                    ui.add(Label::new(title).font(TextRole::Headline));
                    ui.add_space(8.0);
                    if let Some(name) = ranking(ui, list, count, hint) {
                        picked = Some(pick(name));
                    }
                }
            });
        }
    });
    rule(ui);
    title(
        ui,
        &match lang() {
            Lang::Fr => format!("Titres par {}", stats.step.name()),
            Lang::En => format!("Tracks per {}", stats.step.name()),
        },
        &match lang() {
            Lang::Fr => format!("{} {}, radios comprises", tracks(stats.tracks), over(stats)),
            Lang::En => format!("{} {}, radio included", tracks(stats.tracks), over(stats)),
        },
    );
    ui.add_space(12.0);
    chart(ui, &stats.bars, stats.step);
    rule(ui);
    title(
        ui,
        l("Moments d'écoute", "Listening times"),
        &match lang() {
            Lang::Fr => format!("Par jour de la semaine et par heure, {}", over(stats)),
            Lang::En => format!("By weekday and hour, {}", over(stats)),
        },
    );
    ui.add_space(12.0);
    let hour_labels: Vec<(usize, String)> =
        (0..24).step_by(3).map(|h| (h, hour_label(h))).collect();
    grid(
        ui,
        24,
        22.0,
        &hour_labels,
        |day, hour| Some(stats.hours[day][hour]),
        |day, hour, n| match lang() {
            Lang::Fr => format!("{} {hour}h : {}", weekdays()[day], tracks(n)),
            Lang::En => format!("{}, {}: {}", weekdays()[day], hour_label(hour), tracks(n)),
        },
    );
    picked
}

/// The last twelve months, whatever the period: as many weeks as fit,
/// today's last.
fn year(ui: &mut Ui, year: &[(NaiveDate, u32)]) {
    let fit = ((ui.available_width() - GRID_LEFT) / (SMALLEST + GRID_GAP)) as usize;
    let weeks = year.len().div_ceil(7);
    let shown = &year[(weeks - fit.clamp(1, weeks)) * 7..];
    let heard: u32 = shown.iter().map(|(_, n)| n).sum();
    let Some((first, _)) = shown.first().filter(|_| heard > 0) else {
        return;
    };
    rule(ui);
    let since = if shown.len() == year.len() {
        l("Les 12 derniers mois", "The last 12 months").to_string()
    } else {
        let date = day_month(first.day(), first.month0() as usize);
        match lang() {
            Lang::Fr => format!("Depuis le {date}"),
            Lang::En => format!("Since {date}"),
        }
    };
    title(
        ui,
        l("Sur l'année", "Over the year"),
        &match lang() {
            Lang::Fr => format!(
                "{since}, quelle que soit la période : {}, un carré par jour",
                tracks(heard)
            ),
            Lang::En => format!(
                "{since}, whatever the period: {}, one square per day",
                tracks(heard)
            ),
        },
    );
    ui.add_space(12.0);
    year_grid(ui, shown);
}

/// A square a day, a column a week, Monday on top, as on a GitHub
/// profile.
fn year_grid(ui: &mut Ui, year: &[(NaiveDate, u32)]) {
    let Some(first) = year.first().map(|(day, _)| *day) else {
        return;
    };
    let weeks = year.len().div_ceil(7);
    // Each month's name over the week its first day falls in.
    let months: Vec<(usize, String)> = year
        .iter()
        .enumerate()
        .filter(|(i, (day, _))| day.day() == 1 && i / 7 + 2 < weeks)
        .map(|(i, (day, _))| (i / 7, month_short(day.month0() as usize).to_string()))
        .collect();
    grid(
        ui,
        weeks,
        14.0,
        &months,
        |day, week| year.get(week * 7 + day).map(|(_, n)| *n),
        |day, week, n| {
            let date = first + chrono::Days::new((week * 7 + day) as u64);
            let month = month_short(date.month0() as usize);
            match lang() {
                Lang::Fr => format!("{} {} {month} : {}", weekdays()[day], date.day(), tracks(n)),
                Lang::En => format!("{}, {month} {}: {}", weekdays()[day], date.day(), tracks(n)),
            }
        },
    );
}

/// Squares in seven rows, a day of the week each, the more heard the
/// deeper the accent. Labels name some columns above the squares; a
/// legend under them reads the depths.
fn grid(
    ui: &mut Ui,
    columns: usize,
    largest: f32,
    labels: &[(usize, String)],
    value: impl Fn(usize, usize) -> Option<u32>,
    tip: impl Fn(usize, usize, u32) -> String,
) {
    let theme = tokens(ui.ctx());
    let gap = GRID_GAP;
    let left = GRID_LEFT;
    let top = 18.0;
    let width = ui.available_width();
    let cell = ((width - left) / columns as f32 - gap).clamp(SMALLEST, largest);
    let step = cell + gap;
    let legend = 24.0;
    let size = vec2(width, top + 7.0 * step + legend);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    let origin = pos2(rect.left() + left, rect.top() + top);
    let most = (0..7)
        .flat_map(|row| (0..columns).map(move |column| (row, column)))
        .filter_map(|(row, column)| value(row, column))
        .max()
        .unwrap_or(0)
        .max(1);
    for (column, label) in labels {
        painter.text(
            pos2(origin.x + *column as f32 * step, rect.top()),
            Align2::LEFT_TOP,
            label,
            Weight::Regular.font_id(11.0),
            theme.muted_foreground,
        );
    }
    for (row, label) in weekdays().iter().enumerate() {
        let y = origin.y + row as f32 * step;
        painter.text(
            pos2(rect.left(), y + cell / 2.0),
            Align2::LEFT_CENTER,
            *label,
            Weight::Regular.font_id(11.0),
            theme.muted_foreground,
        );
        for column in 0..columns {
            let Some(n) = value(row, column) else {
                continue;
            };
            let square =
                Rect::from_min_size(pos2(origin.x + column as f32 * step, y), vec2(cell, cell));
            painter.rect_filled(
                square,
                3.0,
                heat(theme.primary.background, theme.muted_foreground, n, most),
            );
        }
    }
    // "Moins", the five depths, "Plus", under the squares' right edge.
    let right = origin.x + columns as f32 * step - gap;
    let y = origin.y + 7.0 * step + legend / 2.0 + 2.0;
    let small = 10.0;
    let plus = painter.text(
        pos2(right, y),
        Align2::RIGHT_CENTER,
        l("Plus", "More"),
        Weight::Regular.font_id(11.0),
        theme.muted_foreground,
    );
    let mut x = plus.left() - 6.0;
    for n in (0..=4).rev() {
        let square = Rect::from_min_size(pos2(x - small, y - small / 2.0), vec2(small, small));
        painter.rect_filled(
            square,
            2.0,
            heat(theme.primary.background, theme.muted_foreground, n, 4),
        );
        x -= small + 3.0;
    }
    painter.text(
        pos2(x - 3.0, y),
        Align2::RIGHT_CENTER,
        l("Moins", "Less"),
        Weight::Regular.font_id(11.0),
        theme.muted_foreground,
    );
    if let Some(pointer) = response.hover_pos() {
        let at = pointer - origin;
        let (column, row) = ((at.x / step).floor(), (at.y / step).floor());
        if at.x >= 0.0 && at.y >= 0.0 && (row as usize) < 7 && (column as usize) < columns {
            let (row, column) = (row as usize, column as usize);
            if let Some(n) = value(row, column) {
                response.on_hover_text_at_pointer(tip(row, column, n));
            }
        }
    }
}

/// Four depths of the accent, as the count nears the most; empty days
/// a faint grey.
fn heat(accent: Color32, muted: Color32, n: u32, most: u32) -> Color32 {
    if n == 0 {
        return muted.gamma_multiply(0.12);
    }
    let level = (4 * n).div_ceil(most).clamp(1, 4) as usize;
    accent.gamma_multiply([0.3, 0.5, 0.75, 1.0][level - 1])
}

/// One bar a day, week or month, the current one in the accent, its
/// count over each bar when they are few enough to read it.
fn chart(ui: &mut Ui, bars: &[(NaiveDate, u32)], step: Step) {
    let theme = tokens(ui.ctx());
    let height = 160.0;
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let painter = ui.painter();
    let labels = 18.0;
    let counts = 16.0;
    let plot = Rect::from_min_max(
        pos2(rect.left(), rect.top() + counts),
        pos2(rect.right(), rect.bottom() - labels),
    );
    painter.hline(
        plot.x_range(),
        plot.bottom(),
        egui::Stroke::new(1.0, theme.border),
    );
    let most = bars.iter().map(|(_, n)| *n).max().unwrap_or(0).max(1) as f32;
    let slot = plot.width() / bars.len().max(1) as f32;
    let bar = (slot * 0.62).min(40.0);
    let few = bars.len() <= 14;
    for (i, (start, n)) in bars.iter().enumerate() {
        let x = plot.left() + slot * (i as f32 + 0.5);
        let current = i + 1 == bars.len();
        if *n > 0 {
            let top = plot.bottom() - plot.height() * (*n as f32 / most);
            let color = if current {
                theme.primary.background
            } else {
                theme.muted_foreground.gamma_multiply(0.45)
            };
            painter.rect_filled(
                Rect::from_min_max(pos2(x - bar / 2.0, top), pos2(x + bar / 2.0, plot.bottom())),
                3.0,
                color,
            );
            if few {
                painter.text(
                    pos2(x, top - 3.0),
                    Align2::CENTER_BOTTOM,
                    n.to_string(),
                    mono(11.0),
                    theme.muted_foreground,
                );
            }
        }
        if let Some(label) = bar_label(*start, step, i, bars.len()) {
            let color = if current {
                theme.foreground
            } else {
                theme.muted_foreground
            };
            let galley = painter.layout_no_wrap(label, Weight::Regular.font_id(11.0), color);
            // Under its bar, but inside the chart at the right.
            let size = galley.size();
            let left = (x - size.x / 2.0).min(rect.right() - size.x);
            painter.galley(pos2(left, rect.bottom() - size.y), galley, color);
        }
    }
    if let Some(pointer) = response.hover_pos() {
        let i = ((pointer.x - plot.left()) / slot).floor();
        if let Some((start, n)) = bars.get(i.max(0.0) as usize) {
            let when = match step {
                Step::Day => format!("{} {}", weekdays()[weekday(*start)], start.day()),
                Step::Week => {
                    let date = day_month(start.day(), start.month0() as usize);
                    match lang() {
                        Lang::Fr => format!("Semaine du {date}"),
                        Lang::En => format!("Week of {date}"),
                    }
                }
                Step::Month => format!("{} {}", month_name(start.month0() as usize), start.year()),
            };
            response.on_hover_text_at_pointer(format!("{when}{}{}", colon(), tracks(*n)));
        }
    }
}

fn weekday(day: NaiveDate) -> usize {
    day.weekday().num_days_from_monday() as usize
}

/// Under bar `i` of `count`: every day when they are few, else each
/// Monday; each month's first week; each month, or every third when the
/// months are many. The current bar always says what it is, and the
/// others leave it room.
fn bar_label(start: NaiveDate, step: Step, i: usize, count: usize) -> Option<String> {
    let current = i + 1 == count;
    // Room for the current bar's label, wider for a week.
    let clear = i + if step == Step::Week { 7 } else { 3 } < count;
    let month = month_short(start.month0() as usize);
    match step {
        Step::Day if count <= 14 => Some(format!("{} {}", weekdays()[weekday(start)], start.day())),
        Step::Day => (current || weekday(start) == 0 && clear).then(|| start.day().to_string()),
        Step::Week if current => Some(l("cette semaine", "this week").to_string()),
        Step::Week => {
            // The week the month's first day falls in.
            let sunday = start + chrono::Days::new(6);
            let begins = start.day() == 1 || sunday.month() != start.month();
            (begins && clear).then(|| month_short(sunday.month0() as usize).to_string())
        }
        Step::Month if start.month0() == 0 => Some(format!("{month} {}", start.year() % 100)),
        Step::Month => {
            (current || count <= 12 || start.month0().is_multiple_of(3)).then(|| month.to_string())
        }
    }
}

/// Names with their count at the right and a hairline as long as their
/// share of the first.
/// Returns the name clicked.
fn ranking(
    ui: &mut Ui,
    list: &[(String, u32)],
    count: fn(u32) -> String,
    hint: &str,
) -> Option<String> {
    let mut clicked = None;
    let theme = tokens(ui.ctx());
    let Some(most) = list.first().map(|(_, n)| *n as f32) else {
        // On the line of a name, as if the list had one.
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        ui.painter().text(
            pos2(rect.left(), rect.top() + 10.0),
            Align2::LEFT_CENTER,
            l("Aucune", "None"),
            Weight::Regular.font_id(13.5),
            theme.muted_foreground,
        );
        return None;
    };
    for (name, n) in list {
        // A name too long even so takes a second line rather than being cut.
        let width = ui.available_width();
        let figure = ui
            .painter()
            .layout_no_wrap(n.to_string(), mono(11.5), theme.muted_foreground);
        let mut job = egui::text::LayoutJob::simple(
            name.clone(),
            Weight::Regular.font_id(13.5),
            theme.foreground,
            width - figure.size().x - 8.0,
        );
        job.wrap.max_rows = 2;
        job.wrap.overflow_character = Some('…');
        let galley = ui.painter().layout_job(job);
        let first_line = galley.rows.first().map_or(17.0, |row| row.height());
        let (rect, response) =
            ui.allocate_exact_size(vec2(width, galley.size().y + 18.0), Sense::click());
        let top = rect.top() + 2.0;
        ui.painter().galley(
            pos2(
                rect.right() - figure.size().x,
                top + (first_line - figure.size().y) / 2.0,
            ),
            figure,
            theme.muted_foreground,
        );
        let y = top + galley.size().y + 6.0;
        ui.painter()
            .galley(pos2(rect.left(), top), galley, theme.foreground);
        ui.painter().hline(
            rect.left()..=rect.right(),
            y,
            egui::Stroke::new(1.0, theme.border.gamma_multiply(0.8)),
        );
        ui.painter().hline(
            rect.left()..=(rect.left() + rect.width() * (*n as f32 / most)),
            y,
            egui::Stroke::new(2.0, theme.muted_foreground.gamma_multiply(0.7)),
        );
        if response.clicked() {
            clicked = Some(name.clone());
        }
        response.on_hover_text(match lang() {
            Lang::Fr => format!("{name} : {}. Cliquer pour {hint}.", count(*n)),
            Lang::En => format!("{name}: {}. Click to {hint}.", count(*n)),
        });
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: NaiveDate, hour: u32) -> i64 {
        Local
            .from_local_datetime(&day.and_hms_opt(hour, 0, 0).unwrap())
            .single()
            .unwrap()
            .timestamp()
    }

    fn entry(at: i64, heard: Heard, room: &str, title: &str, artist: &str) -> Entry {
        Entry {
            at,
            heard,
            room: room.into(),
            title: title.into(),
            artist: artist.into(),
            album: String::new(),
            art: None,
            uri: String::new(),
        }
    }

    #[test]
    fn stats_count_tracks_by_day_and_rank_what_was_heard() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let yesterday = today.pred_opt().unwrap();
        let long_ago = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let history = [
            entry(
                at(today, 10),
                Heard::Track,
                "Salon",
                "Karma Police",
                "Radiohead",
            ),
            entry(
                at(today, 11),
                Heard::Track,
                "Salon, Cuisine",
                "Airbag",
                "Radiohead",
            ),
            entry(at(yesterday, 9), Heard::Station, "Cuisine", "FIP", ""),
            entry(at(yesterday, 9), Heard::Aired, "Cuisine", "Begue", "FIP"),
            entry(at(yesterday, 20), Heard::Track, "Salon", "Done", "Batida"),
            entry(at(long_ago, 9), Heard::Track, "Salon", "Ancien", "Oublié"),
        ];
        let stats = compute(&history, today, 7, None);
        assert_eq!(stats.tracks, 4);
        assert_eq!(stats.step, Step::Day);
        assert_eq!(stats.bars.len(), 7);
        assert_eq!(stats.bars[6], (today, 2));
        assert_eq!(stats.bars[5], (yesterday, 2));
        assert_eq!(
            stats.artists,
            [("Radiohead".to_string(), 2), ("Batida".to_string(), 1)]
        );
        assert_eq!(stats.radios, [("FIP".to_string(), 2)]);
        // Alike counts go by name.
        assert_eq!(
            stats.rooms,
            [("Cuisine".to_string(), 3), ("Salon".to_string(), 3)]
        );

        // Tuesday at 10 and 11, Monday at 9 and 20.
        assert_eq!(stats.hours[1][10], 1);
        assert_eq!(stats.hours[0][9], 1);
        assert_eq!(stats.hours[0][20], 1);
        // The year reaches back to a Monday and counts the older track.
        assert_eq!(
            stats.year.first().unwrap().0.weekday(),
            chrono::Weekday::Mon
        );
        assert_eq!(stats.year.last(), Some(&(today, 2)));
        assert_eq!(stats.year.iter().map(|(_, n)| n).sum::<u32>(), 5);

        let kitchen = compute(&history, today, 7, Some("Cuisine"));
        assert_eq!(kitchen.tracks, 2);
        assert_eq!(kitchen.artists, [("Radiohead".to_string(), 1)]);
    }

    #[test]
    fn long_periods_count_by_week_or_month() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let history = [
            entry(at(today, 10), Heard::Track, "Salon", "Airbag", "Radiohead"),
            entry(
                at(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 10),
                Heard::Track,
                "Salon",
                "Done",
                "Batida",
            ),
            entry(
                at(NaiveDate::from_ymd_opt(2024, 3, 15).unwrap(), 10),
                Heard::Track,
                "Salon",
                "Ancien",
                "Oublié",
            ),
        ];
        let year = compute(&history, today, 365, None);
        assert_eq!(year.step, Step::Week);
        // This week, Monday the 7th, and the week before.
        let last: Vec<u32> = year.bars.iter().rev().take(2).map(|(_, n)| *n).collect();
        assert_eq!(last, [1, 1]);
        assert_eq!(year.bars.last().unwrap().0.weekday(), chrono::Weekday::Mon);

        let all = compute(&history, today, 0, None);
        assert_eq!(all.step, Step::Month);
        assert_eq!(all.tracks, 3);
        assert_eq!(
            all.bars.first().unwrap().0,
            NaiveDate::from_ymd_opt(2024, 3, 1).unwrap()
        );
        assert_eq!(
            all.bars.last(),
            Some(&(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 2))
        );
    }
}
