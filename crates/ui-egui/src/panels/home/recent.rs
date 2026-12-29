//! The start page's recent projects: the one worked on last as a large card, the others as a grid, each with its
//! picture, its length and when it was edited.
//!
//! The cards are File ▸ Open Recent's list (`file.recentProjects` gives the same details to the automation interface).
//! A click or Enter opens a project; Delete or the minus sign in its picture's corner (shown on hover or focus) takes it
//! off the list, leaving its file; and the card's menu also shows it in its folder or clears the list. The open project's
//! card says so, and its Close box and menu close it (File ▸ Close Project).
//! The files' details are read from the host off the UI thread, and kept for [`REFRESH`] once read.

use std::collections::HashMap;
use std::time::Duration;

use craft::theme::TypeRole;
use craft::ui::contract::Entry as MenuEntry;
use craft::ui::menu::Menu;
use craft::ui::runtime::env::{AgeStyle, Env};
use craft::ui::runtime::focus::{self, FocusTarget};
use egui::{Align2, Rect, Ui, Vec2, pos2, vec2};
use filmcraft_engine::recent_projects::RecentProject;

use super::pictures::Poster;
use crate::kit::{Board, Brush, Card, Lit, Weight, fit, moves};

/// How long the files' details are kept before they are read again: a project saved elsewhere shows its new date
/// soon after, and the page does not touch the disk on every pass.
const REFRESH: Duration = Duration::from_secs(5);

/// What the user asked of the list in a pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RecentAction {
    Open(String),
    Remove(String),
    Reveal(String),
    Clear,
    /// Close the open project.
    Close,
}

/// The last read of the files' details, kept in the context's memory and filled by a background read.
#[derive(Default)]
struct Read {
    /// The list the rows were read for.
    paths: Vec<String>,
    /// When that read landed; `None` before any. Not when it started: a read of a share that answers slower than
    /// [`REFRESH`] would land stale and start the next one at once, for as long as Home shows.
    at: Option<web_time::Instant>,
    rows: Vec<RecentProject>,
    /// A read is running.
    busy: bool,
}

impl Read {
    /// Whether the details of `paths` need reading at `now`.
    fn stale(&self, paths: &[String], now: web_time::Instant) -> bool {
        self.paths != paths || self.at.is_none_or(|at| now.duration_since(at) >= REFRESH)
    }

    /// Takes a finished read of `paths`.
    fn land(&mut self, paths: Vec<String>, rows: Vec<RecentProject>, now: web_time::Instant) {
        *self = Self { paths, at: Some(now), rows, busy: false };
    }
}

/// The recent projects with their details. The details are read off the UI thread when the list changed or the last
/// read is older than [`REFRESH`]: a project on a network share that stopped answering can take a long time to look
/// at, and the page keeps drawing meanwhile. Until a read lands, a changed list shows its names with the details
/// unknown.
pub(super) fn rows(ctx: &egui::Context, paths: &[String], services: &std::sync::Arc<dyn filmcraft_engine::Services>) -> Vec<RecentProject> {
    use std::sync::{Arc, Mutex};
    let id = egui::Id::unique("filmcraft.home.recentProjects");
    let state = ctx.data_mut(|d| d.get_temp_mut_or_default::<Arc<Mutex<Read>>>(id).clone());
    let Ok(mut read) = state.lock() else { return names_only(paths) };
    if !read.busy && read.stale(paths, web_time::Instant::now()) {
        read.busy = true;
        let (list, services, shared, ctx) = (paths.to_vec(), services.clone(), state.clone(), ctx.clone());
        let work = move || {
            let rows = filmcraft_engine::recent_projects::recent_projects(&list, &*services);
            if let Ok(mut read) = shared.lock() {
                read.land(list, rows, web_time::Instant::now());
            }
            ctx.request_repaint();
        };
        // The web has no threads, and its host cannot look at a file's details (`Services::file_entry`), so the
        // read there returns at once.
        #[cfg(not(target_arch = "wasm32"))]
        if std::thread::Builder::new().name("filmcraft-recent-projects".into()).spawn(work).is_err() {
            // Tried again after a while, not on every pass.
            let rows = names_only(paths);
            read.land(paths.to_vec(), rows, web_time::Instant::now());
        }
        #[cfg(target_arch = "wasm32")]
        {
            drop(read);
            work();
            return state.lock().map_or_else(|_| names_only(paths), |read| read.rows.clone());
        }
    }
    if read.paths == paths { read.rows.clone() } else { names_only(paths) }
}

/// The rows of `paths` with no file details: what a changed list shows until its read lands.
fn names_only(paths: &[String]) -> Vec<RecentProject> {
    struct Blind;
    impl filmcraft_engine::Services for Blind {
        fn read_file(&self, path: &str) -> std::io::Result<Vec<u8>> {
            Err(std::io::Error::new(std::io::ErrorKind::Unsupported, path.to_string()))
        }
        fn write_file(&self, path: &str, _: &[u8]) -> std::io::Result<()> {
            Err(std::io::Error::new(std::io::ErrorKind::Unsupported, path.to_string()))
        }
    }
    filmcraft_engine::recent_projects::recent_projects(paths, &Blind)
}

/// Between the cards, and between the large one and the grid.
const GAP: f32 = 14.0;
const PART: f32 = 28.0;
/// A heading's height with the room under it.
const HEADING: f32 = 36.0;
/// The words under a picture, in the large card and in the grid.
const LARGE_WORDS: f32 = 62.0;
const WORDS: f32 = 50.0;
const LEAST_CARD: f32 = 190.0;

/// Where the cards stand in the list's room.
pub(super) struct Grid {
    /// Each card's row in the list and its place, the large one first. While searching there is no large one.
    cards: Vec<(usize, Rect)>,
    /// Whether the first card is the large one.
    large: bool,
    /// Where the grid begins across the room.
    beside: f32,
    pub height: f32,
}

impl Grid {
    /// The places for `rows`, or those of them whose name has `query` in it, in a room `width` wide.
    pub fn of(rows: &[RecentProject], query: &str, width: f32) -> Grid {
        let query = query.trim();
        let shown: Vec<usize> = (0..rows.len()).filter(|at| query.is_empty() || crate::i18n::matches_query(&rows[*at].name, query)).collect();
        let large = query.is_empty() && !rows.is_empty();
        let mut cards = Vec::new();
        let mut height = HEADING;
        // beside each other where the window has the room for it
        let beside = if large && width >= 860.0 { (width * 0.36).min(420.0) } else { 0.0 };
        let mut top = HEADING;
        if large {
            let wide = if beside > 0.0 { beside } else { width.min(420.0) };
            let rect = Rect::from_min_size(pos2(0.0, HEADING), vec2(wide, wide * 9.0 / 16.0 + LARGE_WORDS));
            height = rect.bottom();
            cards.push((shown[0], rect));
            if beside == 0.0 {
                top = rect.bottom() + PART + HEADING;
            }
        }
        let left = if beside > 0.0 { beside + PART } else { 0.0 };
        let others = &shown[usize::from(large)..];
        let columns = (((width - left + GAP) / (LEAST_CARD + GAP)).floor() as usize).max(1);
        let w = (width - left - GAP * (columns - 1) as f32) / columns as f32;
        let h = w * 9.0 / 16.0 + WORDS;
        for (n, at) in others.iter().enumerate() {
            let rect = Rect::from_min_size(pos2(left + (n % columns) as f32 * (w + GAP), top + (n / columns) as f32 * (h + GAP)), vec2(w, h));
            height = height.max(rect.bottom());
            cards.push((*at, rect));
        }
        Grid { cards, large, beside: left, height }
    }
}

/// When a project was edited, or that its file is gone, in words.
fn edited_text(env: &Env, row: &RecentProject, now: u64) -> String {
    match (row.exists, row.modified) {
        (Some(false), _) => tl!("Missing").to_string(),
        (_, Some(at)) => env.relative_age(now.saturating_sub(at), AgeStyle::Long),
        _ => String::new(),
    }
}

/// `0:42`, `12:05`, `1:02:03`.
fn length(seconds: f64) -> String {
    let s = seconds.round().max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Shows the projects in `area` and returns what the user asked. `open` is the open project's file, as the list holds it.
pub(super) fn show(
    ui: &mut Ui,
    rows: &[RecentProject],
    grid: &Grid,
    area: Rect,
    posters: &HashMap<String, Poster>,
    open: Option<&str>,
    (brush, low): (&Brush, Vec2),
) -> Option<RecentAction> {
    let env = Env::of(ui);
    let c = brush.tokens().color;
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let heading = brush.font(TypeRole::Heading, Weight::Semibold);
    let title = |x: f32, y: f32, text: &str| {
        brush.text(area.min + low + vec2(x, y), Align2::LEFT_TOP, text, heading.clone(), c.text.normal, area.width());
    };
    if grid.large {
        title(0.0, 0.0, tl!("Continue"));
    }
    if let Some((_, first)) = grid.cards.get(usize::from(grid.large)) {
        title(grid.beside, first.top() - HEADING, tl!("Recent Projects"));
    } else if !grid.large {
        title(0.0, 0.0, tl!("Recent Projects"));
        let body = brush.font(TypeRole::Body, Weight::Regular);
        brush.text(area.min + low + vec2(0.0, HEADING), Align2::LEFT_TOP, tl!("No project has that name."), body, c.text.muted, area.width());
    }

    let cards: Vec<Card> = grid
        .cards
        .iter()
        .map(|(at, rect)| {
            let row = &rows[*at];
            let is_open = open == Some(row.path.as_str());
            let edited = edited_text(&env, row, now);
            let state = if is_open { tlf!("This project is open. Saved: {modified}", modified = edited) } else { edited };
            let size = row.size.map(filmcraft_engine::media_browser::format_size).unwrap_or_default();
            let words = [state, size, row.folder.clone()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n");
            Card::new(*rect, row.name.clone(), format!("home.recent.{at}")).description(words.clone()).tip(words)
        })
        .collect();
    let out = Board::new(tl!("Recent Projects"), area.size(), &cards).menus().deletable().show_at(ui, area);
    let row_of = |n: usize| &rows[grid.cards[n].0];

    let mut action = None;
    for (n, card) in cards.iter().enumerate() {
        let row = row_of(n);
        let is_open = open == Some(row.path.as_str());
        let home = card.rect.translate(area.min.to_vec2());
        let picture = project_card(brush, home.translate(low), row, posters.get(&row.path), &edited_text(&env, row, now), Lit { ..out.lit[n] }, (is_open, moves(ui)));
        let key = if is_open { "home.recent.close".to_string() } else { format!("home.recentRemove.{}", grid.cards[n].0) };
        if !ui.rect_contains_pointer(home) && !out.lit[n].focused && !super::corner_focused(ui.ctx(), &key) {
            continue;
        }
        if is_open {
            if super::close_box(ui, super::Corner::Picture(picture, 0), &row.name, &key) {
                action = Some(RecentAction::Close);
            }
        } else if super::remove_box(ui, picture, &row.name, &key) {
            // The box goes with its card: the keyboard's place stays with the list.
            if super::corner_focused(ui.ctx(), &key) {
                focus::request(ui.ctx(), FocusTarget::Id(out.response.id));
            }
            action = Some(RecentAction::Remove(row.path.clone()));
        }
    }
    // A press on a card's box is not the card's.
    if action.is_none() {
        action = match (out.picked, out.deleted) {
            (Some(n), _) => Some(RecentAction::Open(row_of(n).path.clone())),
            (_, Some(n)) => Some(RecentAction::Remove(row_of(n).path.clone())),
            _ => None,
        };
    }
    if let Some(row) = out.menu.filter(|n| *n < cards.len()).map(row_of) {
        let mut choices = vec![MenuEntry::new("open", tl!("Open")).full_key("home.recentMenu.open")];
        if open == Some(row.path.as_str()) {
            choices.push(MenuEntry::new("close", tl!("Close")).full_key("home.recentMenu.close"));
        }
        choices.extend([
            MenuEntry::new("reveal", tl!("Show in Folder")).full_key("home.recentMenu.reveal"),
            MenuEntry::new("remove", tl!("Remove from Recent Files")).full_key("home.recentMenu.remove"),
            MenuEntry::new("clear", tl!("Clear Recent Files")).full_key("home.recentMenu.clear"),
        ]);
        let path = row.path.clone();
        match Menu::context(tl!("Recent Projects"), &out.response).pick(ui, &choices).picked {
            Some("open") => action = Some(RecentAction::Open(path)),
            Some("reveal") => action = Some(RecentAction::Reveal(path)),
            Some("remove") => action = Some(RecentAction::Remove(path)),
            Some("clear") => action = Some(RecentAction::Clear),
            Some("close") => action = Some(RecentAction::Close),
            _ => {}
        }
    }
    action
}

/// A project's card: its picture in its own shape, its name, and when it was edited. Returns the picture's place.
fn project_card(brush: &Brush, rect: Rect, row: &RecentProject, poster: Option<&Poster>, edited: &str, lit: Lit, (open, lifts): (bool, bool)) -> Rect {
    let c = brush.tokens().color;
    let large = rect.width() > 300.0;
    let rect = super::page::face(brush, rect, 12.0, lit, lifts);
    let well = Rect::from_min_size(rect.min, vec2(rect.width(), rect.width() * 9.0 / 16.0)).shrink(6.0);
    let radius = 8.0;
    brush.fill(well, radius, c.surface.sunken);
    let gone = row.exists == Some(false);
    match poster.and_then(|poster| poster.texture.as_ref()) {
        Some((texture, size)) => {
            let aspect = size.x / size.y.max(1.0);
            // a wide picture fills its room; an upright one stands in the middle of it
            let place = if aspect > 1.5 { well } else { fit(well, aspect) };
            brush.picture(place, if aspect > 1.5 { radius } else { 4.0 }, texture.id(), *size);
        }
        None => {
            let side = if large { 34.0 } else { 24.0 };
            brush.icon(Rect::from_center_size(well.center(), Vec2::splat(side)), if gone { "warning" } else { "film" }, c.text.disabled);
        }
    }
    let small = brush.font(TypeRole::Caption, Weight::Regular);
    if let Some(seconds) = poster.map(|poster| poster.seconds).filter(|s| *s > 0.0) {
        let text = length(seconds);
        let wide = brush.width(&text, small.clone()) + 12.0;
        let badge = Rect::from_min_size(well.right_bottom() - vec2(wide + 6.0, 24.0), vec2(wide, 18.0));
        brush.fill(badge, 5.0, egui::Color32::from_black_alpha(170));
        brush.text(badge.center(), Align2::CENTER_CENTER, &text, small.clone(), egui::Color32::WHITE, wide);
    }
    let stem = std::path::Path::new(&row.name).file_stem().map_or_else(|| row.name.clone(), |name| name.to_string_lossy().into_owned());
    let words = rect.left_bottom() - vec2(-14.0, if large { LARGE_WORDS - 8.0 } else { WORDS - 5.0 });
    let room = rect.width() - 28.0;
    let name = brush.font(if large { TypeRole::Heading } else { TypeRole::Body }, if large { Weight::Semibold } else { Weight::Medium });
    let line = brush.text(words, Align2::LEFT_TOP, &stem, name, if gone { c.text.muted } else { c.text.normal }, room);
    let (detail, color) = match (open, gone) {
        (true, _) => (tl!("Open now").to_owned(), c.accent.text),
        (_, true) => (edited.to_owned(), c.status.warn.fg),
        _ => (edited.to_owned(), c.text.muted),
    };
    let detail = match poster.filter(|_| large).map(|poster| poster.size) {
        Some((w, h)) if !detail.is_empty() => format!("{detail}  ·  {w} × {h}"),
        _ => detail,
    };
    brush.text(pos2(words.x, line.bottom() + 3.0), Align2::LEFT_TOP, &detail, small, color, room);
    well
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A read that took longer than [`REFRESH`] still leaves that long before the next one, so a slow share isn't read
    /// without a break.
    #[test]
    fn details_are_kept_from_when_they_landed() {
        let paths = vec!["/share/a.cutkala".to_string()];
        let started = web_time::Instant::now();
        let landed = started + REFRESH * 3;
        let mut read = Read { busy: true, ..Read::default() };
        assert!(read.stale(&paths, started));
        read.land(paths.clone(), names_only(&paths), landed);
        assert!(!read.busy && !read.stale(&paths, landed));
        assert!(!read.stale(&paths, landed + REFRESH / 2));
        assert!(read.stale(&paths, landed + REFRESH));
        assert!(read.stale(&[], landed), "a changed list is read at once");
    }

    #[test]
    fn the_cards_stay_apart_and_in_the_room_at_every_width() {
        let rows = names_only(&(0..9).map(|n| format!("/films/film {n}.cutkala")).collect::<Vec<_>>());
        for width in [320.0, 700.0, 900.0, 1180.0] {
            let grid = Grid::of(&rows, "", width);
            assert_eq!(grid.cards.len(), rows.len());
            for (n, (_, rect)) in grid.cards.iter().enumerate() {
                assert!(rect.left() >= 0.0 && rect.right() <= width + 0.5 && rect.bottom() <= grid.height + 0.5, "{width}: {rect:?}");
                assert!(grid.cards[n + 1..].iter().all(|(_, other)| !other.shrink(0.5).intersects(*rect)), "{width}: card {n} overlaps");
            }
        }
        let found = Grid::of(&rows, "film 3", 1180.0);
        assert_eq!(found.cards.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [3]);
        assert!(Grid::of(&rows, "nothing", 1180.0).cards.is_empty());
    }

    #[test]
    fn lengths_read_as_a_clock() {
        assert_eq!([length(42.4), length(725.0), length(3723.0)], ["0:42", "12:05", "1:02:03"]);
    }
}
