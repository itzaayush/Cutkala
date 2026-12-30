//! The start page as it is drawn, from top to bottom.

use std::path::Path;
use std::sync::{Arc, Mutex};

use craft::theme::TypeRole;
use craft::ui::contract::{Bind, Entry as MenuEntry, Props as _, Show as _, Sizing};
use craft::ui::menu::Menu;
use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::text::TextField;
use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, TextureHandle, Ui, Vec2, pos2, vec2};

use super::{Asked, CLOSE_DEMO, Corner, DEMO, HIDE_DEMO, OPEN, close_box, corner_focused, demo_poster, hide_demo_box, pictures, recent};
use crate::FilmcraftApp;
use crate::kit::{Board, BoardOutput, Brush, Card, Lit, Room, Weight, arrival, fit, ink, mix, moves};

/// The page's widest content, the room beside it, between its cards and between its parts.
const WIDEST: f32 = 1180.0;
const SIDE: f32 = 48.0;
const GAP: f32 = 14.0;
const PART: f32 = 34.0;
/// The height of a new video's card, and the room its frame stands in.
const FRESH: f32 = 148.0;
const FRAME: Vec2 = vec2(104.0, 104.0);
const BANNER: f32 = 46.0;
/// The height of what stands in the projects' place while there are none.
const WELCOME: f32 = 250.0;
/// From this many projects on, the list can be searched.
const SEARCH_FROM: usize = 7;

/// A new video: the command that makes it, its name, what is written under it, and its shape (`None`: any).
struct Fresh {
    command: &'static str,
    name: &'static str,
    detail: &'static str,
    aspect: Option<f32>,
}

fn fresh() -> [Fresh; 4] {
    [
        Fresh { command: "file.newReel", name: tl!("New Reel"), detail: tl!("Upright, 9:16"), aspect: Some(9.0 / 16.0) },
        Fresh { command: "file.newStory", name: tl!("New Story"), detail: tl!("9:16, up to 60 s"), aspect: Some(9.0 / 16.0) },
        Fresh { command: "file.newYoutube", name: tl!("New YouTube"), detail: tl!("Wide 16:9, 4K"), aspect: Some(16.0 / 9.0) },
        Fresh { command: "file.newProject", name: tl!("New Project"), detail: tl!("Any size, empty"), aspect: None },
    ]
}

/// A greeting by the computer's clock.
fn greeting(app: &FilmcraftApp) -> &'static str {
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let offset = app.session.persistence.as_ref().map_or(0, |p| i64::from((p.local_offset)(now)));
    match (now + offset).rem_euclid(86_400) / 3600 {
        5..12 => tl!("Good morning"),
        12..17 => tl!("Good afternoon"),
        17..22 => tl!("Good evening"),
        _ => tl!("Up late?"),
    }
}

/// The app's mark as a texture, read once.
fn mark(ctx: &egui::Context) -> Option<egui::TextureId> {
    type Slot = Arc<Mutex<Option<TextureHandle>>>;
    let slot: Slot = ctx.data_mut(|d| d.get_temp_mut_or_default::<Slot>(egui::Id::unique("cutkala.mark")).clone());
    let mut slot = slot.lock().ok()?;
    if slot.is_none() {
        let png = include_bytes!("../../../../../assets/app-icon/cutkala-128.png");
        let png = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.into_rgba8();
        let image = egui::ColorImage::from_rgba_unmultiplied([png.width() as usize, png.height() as usize], png.as_raw());
        *slot = Some(ctx.load_texture("cutkala-mark", image, egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear))));
    }
    slot.as_ref().map(TextureHandle::id)
}

/// The brush for the `at`th part of the page, and how far below its place the part still is: once after the start the
/// parts come one after the other, fading in and rising a little.
fn entrance(ui: &Ui, brush: &Brush, at: usize) -> (Brush, Vec2) {
    match arrival(ui, egui::Id::unique(("cutkala.home.arrival", at)), at as f32 * 30.0, 200.0) {
        None => (brush.clone(), Vec2::ZERO),
        Some(t) => (brush.faded(t), if moves(ui) { vec2(0.0, (1.0 - t) * 10.0) } else { Vec2::ZERO }),
    }
}

/// The face of a card, lifted a little under the pointer where `lifts`. Returns where it is now.
pub(super) fn face(brush: &Brush, rect: Rect, radius: f32, lit: Lit, lifts: bool) -> Rect {
    let c = brush.tokens().color;
    let up = if lifts && !lit.pressed { lit.hover * 3.0 } else { 0.0 };
    let rect = rect.translate(vec2(0.0, -up));
    brush.shadow(rect, radius, up);
    brush.fill(rect, radius, mix(c.surface.panel, c.surface.raised, lit.hover * 0.6));
    brush.edge(rect, radius, 1.0, mix(c.line.border, c.line.control_edge, lit.hover));
    if lit.focused {
        brush.ring(rect, radius);
    }
    rect
}

/// A button the page paints itself: `label` after an icon, on a quiet face.
fn quiet_button(ui: &mut Ui, brush: &Brush, rect: Rect, low: Vec2, card: Card, icon: &'static str) -> BoardOutput {
    let out = Board::new(&card.name.clone(), rect.size(), &[Card { rect: Rect::from_min_size(Pos2::ZERO, rect.size()), ..card }][..]).show_at(ui, rect);
    let c = brush.tokens().color;
    let place = rect.translate(low);
    brush.fill(place, 7.0, mix(c.surface.control, c.state.pressed, out.lit[0].hover));
    brush.icon(Rect::from_center_size(place.left_center() + vec2(19.0, 0.0), Vec2::splat(15.0)), icon, c.text.muted);
    if out.lit[0].focused {
        brush.ring(place, 7.0);
    }
    out
}

/// The page, in a room as wide as the window. Returns what was asked for in this pass.
pub(super) fn show(app: &mut FilmcraftApp, ui: &mut Ui) -> Option<Asked> {
    let ctx = ui.ctx().clone();
    let (view, across) = (ui.clip_rect().height(), ui.available_width());
    let side = if across < 1000.0 { 24.0 } else { SIDE };
    let width = (across - 2.0 * side).clamp(320.0, WIDEST);
    let rows = recent::rows(&ctx, &app.session.prefs.general.recent_projects, &app.session.services);
    let lost: Vec<String> = app.session.recovery_candidates().iter().map(|c| c.meta.project_name.clone()).collect();
    let search_id = egui::Id::unique("cutkala.home.search");
    let mut query: String = if rows.len() < SEARCH_FROM { String::new() } else { ctx.data(|d| d.get_temp(search_id)).unwrap_or_default() };
    let grid = recent::Grid::of(&rows, &query, width);

    // every part's place first: the page scrolls by its whole height
    let top = 32.0;
    let title = top + if lost.is_empty() { 0.0 } else { BANNER + 18.0 } + 28.0 + 30.0;
    let news = title + 66.0 + 22.0;
    // a phone has room for two of them side by side
    let two = width < 560.0;
    let news_height = if two { 2.0 * FRESH + GAP } else { FRESH };
    let rest = news + news_height + PART;
    let end = rest + if rows.is_empty() { WELCOME } else { grid.height };
    let height = (end + 62.0).max(view);
    let room = Room::new(vec2(across, height)).show(ui).rect;
    let origin = pos2(room.left() + (across - width) / 2.0, room.top());
    let at = |x: f32, y: f32| origin + vec2(x, y);

    let mut asked = None;
    let brush = Brush::new(ui);
    let c = brush.tokens().color;
    let font = |role, weight| brush.font(role, weight);
    let (body, medium) = (font(TypeRole::Body, Weight::Regular), font(TypeRole::Body, Weight::Medium));

    // the wordmark, and opening a project from a file
    let (first, low) = entrance(ui, &brush, 0);
    let line = title - 58.0;
    if let Some(mark) = mark(&ctx) {
        first.picture(Rect::from_min_size(at(-3.0, line - 3.0), Vec2::splat(34.0)).translate(low), 0.0, mark, Vec2::splat(1.0));
    }
    first.text(at(38.0, line + 14.0) + low, Align2::LEFT_CENTER, "Cutkala", font(TypeRole::Heading, Weight::Semibold), c.text.normal, 200.0);
    let label = tl!("Open Project…");
    let wide = brush.width(label, medium.clone()) + 48.0;
    let place = Rect::from_min_size(at(width - wide, line - 1.0), vec2(wide, 30.0));
    let out = quiet_button(ui, &first, place, low, Card::new(Rect::ZERO, label, format!("home.{OPEN}")), "folder");
    first.text(place.left_center() + low + vec2(34.0, 0.0), Align2::LEFT_CENTER, label, medium.clone(), c.text.normal, wide);
    if out.picked.is_some() {
        asked = Some(Asked::Command(OPEN));
    }
    if !lost.is_empty() && banner(ui, &first, Rect::from_min_size(at(0.0, top - 8.0), vec2(width, BANNER)), low, &lost, &body, &medium) {
        asked = Some(Asked::Command("file.recover"));
    }

    // the greeting
    let (second, low) = entrance(ui, &brush, 1);
    second.text(at(0.0, title) + low, Align2::LEFT_TOP, greeting(app), font(TypeRole::PageTitle, Weight::Semibold), c.text.normal, width);
    let words = if rows.is_empty() { tl!("What will your first film be?") } else { tl!("What are you making today?") };
    second.text(at(0.0, title + 41.0) + low, Align2::LEFT_TOP, words, font(TypeRole::MessageBody, Weight::Regular), c.text.muted, width);

    // new videos, the Reel first and wider
    let fresh = fresh();
    let share = (width - 3.0 * GAP) / 4.32;
    let mut x = 0.0;
    let mut cards = Vec::new();
    for (n, new) in fresh.iter().enumerate() {
        if two {
            let w = (width - GAP) / 2.0;
            let place = pos2((n % 2) as f32 * (w + GAP), (n / 2) as f32 * (FRESH + GAP));
            cards.push(Card::new(Rect::from_min_size(place, vec2(w, FRESH)), new.name, format!("home.{}", new.command)).description(new.detail));
            continue;
        }
        let w = if n == 0 { share * 1.32 } else { share };
        cards.push(Card::new(Rect::from_min_size(pos2(x, 0.0), vec2(w, FRESH)), new.name, format!("home.{}", new.command)).description(new.detail));
        x += w + GAP;
    }
    let row = Rect::from_min_size(at(0.0, news), vec2(width, news_height));
    let out = Board::new(tl!("Start a project"), row.size(), &cards).show_at(ui, row);
    for (n, new) in fresh.iter().enumerate() {
        let (brush, low) = entrance(ui, &brush, 2 + n);
        fresh_card(&brush, cards[n].rect.translate(row.min.to_vec2() + low), new, out.lit[n], n == 0, moves(ui));
    }
    if let Some(n) = out.picked {
        asked = Some(Asked::Command(fresh[n].command));
    }

    // the projects, or how to begin
    let (last, low) = entrance(ui, &brush, 6);
    let area = Rect::from_min_max(at(0.0, rest), at(width, end));
    if rows.is_empty() {
        asked = welcome(app, ui, area, &last, low).or(asked);
    } else {
        let data = app.session.prefs_path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
        let busy = app.background_job_running() || app.playback.playing;
        let posters = pictures::posters(&ctx, &rows, data.as_deref(), &app.session.services, busy);
        let open = if app.project_open() { app.session.path.clone() } else { None };
        if rows.len() >= SEARCH_FROM {
            let place = Rect::from_min_size(at(width - 220.0, rest - 5.0), vec2(220.0, 28.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(place).id_salt("home-search"));
            TextField::search(tl!("Search projects"), Bind::bound(&mut query))
                .placeholder(tl!("Search projects"))
                .sizing(Sizing::FillWidth)
                .automation_key("home.search")
                .show(&mut child);
            ctx.data_mut(|d| d.insert_temp(search_id, query));
        }
        if let Some(action) = recent::show(ui, &rows, &grid, area, &posters, open.as_deref(), (&last, low)) {
            asked = Some(Asked::Recent(action));
        }
    }

    // what the page does with clips, and where to find more
    let (third, low) = entrance(ui, &brush, 7);
    let small = font(TypeRole::Caption, Weight::Regular);
    let line = Rect::from_min_size(at(0.0, height - 38.0), vec2(width, 24.0));
    if !rows.is_empty() {
        let words = if app.touch.on { "" } else { tl!("Drop clips on this page to start a Reel with them.") };
        third.text(line.left_center() + low, Align2::LEFT_CENTER, words, small.clone(), c.text.faint, width * 0.6);
    }
    if app.touch.on {
        let name = tl!("Check this device");
        let place = Rect::from_min_size(line.left_top() - vec2(0.0, 12.0), vec2(third.width(name, small.clone()) + 12.0, 48.0));
        let card = [Card::new(Rect::from_min_size(Pos2::ZERO, place.size()), name, "home.check")];
        if Board::new(name, place.size(), &card).show_at(ui, place).picked.is_some() {
            asked = Some(Asked::Check);
        }
        third.text(line.left_center() + low, Align2::LEFT_CENTER, name, small.clone(), c.text.muted, place.width());
    }
    if let Some(url) = links(ui, &third, line, low, &small) {
        asked = Some(Asked::Link(url));
    }
    asked
}

/// The slim line about work that was not saved; whether it was pressed.
fn banner(ui: &mut Ui, brush: &Brush, rect: Rect, low: Vec2, lost: &[String], body: &FontId, medium: &FontId) -> bool {
    let name = &lost[0];
    let words = if lost.len() > 1 {
        tlf!("“{name}” and {n} more were not saved the last time. Your work is still here.", name, n = lost.len() - 1)
    } else {
        tlf!("“{name}” was not saved the last time. Your work is still here.", name)
    };
    let label = tl!("Recover Unsaved Work");
    let card = [Card::new(Rect::from_min_size(Pos2::ZERO, rect.size()), label, "home.file.recover").description(words.clone())];
    let out = Board::new(label, rect.size(), &card).show_at(ui, rect);
    let (c, lit, rect) = (brush.tokens().color, out.lit[0], rect.translate(low));
    brush.fill(rect, 10.0, c.accent.soft);
    brush.icon(Rect::from_center_size(rect.left_center() + vec2(24.0, 0.0), Vec2::splat(17.0)), "reset", c.accent.text);
    let action = tl!("Recover…");
    let room = brush.width(action, medium.clone()) + 24.0;
    let button = Rect::from_min_size(pos2(rect.right() - room - 9.0, rect.center().y - 14.0), vec2(room, 28.0));
    brush.fill(button, 7.0, mix(c.surface.control, c.state.pressed, lit.hover));
    brush.text(button.center(), Align2::CENTER_CENTER, action, medium.clone(), c.text.normal, room);
    brush.text(rect.left_center() + vec2(44.0, 0.0), Align2::LEFT_CENTER, &words, body.clone(), c.text.normal, button.left() - rect.left() - 60.0);
    if lit.focused {
        brush.ring(rect, 10.0);
    }
    out.picked.is_some()
}

/// The project's links at the page's foot, very quiet; the one pressed.
fn links(ui: &mut Ui, brush: &Brush, line: Rect, low: Vec2, font: &FontId) -> Option<&'static str> {
    let mut x = line.width();
    let mut cards = Vec::new();
    for (id, label, url) in crate::links::ALL.iter().rev() {
        let name = crate::i18n::t(label);
        let w = brush.width(name, font.clone()).ceil();
        x -= w;
        cards.push(Card::new(Rect::from_min_size(pos2(x, 0.0), vec2(w, line.height())), name, format!("home.link.{}", id.trim_start_matches("help."))).tip(*url));
        x -= 18.0;
    }
    cards.reverse();
    let out = Board::new(tl!("Links"), line.size(), &cards).show_at(ui, line);
    let c = brush.tokens().color;
    for (card, lit) in cards.iter().zip(&out.lit) {
        let rect = card.rect.translate(line.min.to_vec2() + low);
        brush.text(rect.center(), Align2::CENTER_CENTER, &card.name, font.clone(), mix(c.text.faint, c.text.normal, lit.hover), f32::INFINITY);
        if lit.focused {
            brush.ring(rect, 4.0);
        }
    }
    out.picked.map(|n| crate::links::ALL[n].2)
}

/// A new video's card: its frame in its real shape, its name and its size.
fn fresh_card(brush: &Brush, rect: Rect, new: &Fresh, lit: Lit, main: bool, lifts: bool) {
    let c = brush.tokens().color;
    let rect = face(brush, rect, 12.0, lit, lifts);
    // a narrow card keeps the room for its words
    let narrow = rect.width() < 240.0;
    let (edge, between) = if narrow { (14.0, 11.0) } else { (22.0, 18.0) };
    let scale = if narrow { 0.7 } else { 1.0 };
    // on a phone, the frame stands above the words
    let stacked = rect.width() < 190.0 && rect.height() > 120.0;
    let middle = if stacked { rect.top() + edge + FRAME.y * scale / 2.0 } else { rect.center().y };
    let area = Rect::from_center_size(pos2(rect.left() + edge + FRAME.x * scale / 2.0, middle), FRAME * scale);
    let (fill, sign) = if main {
        (mix(c.accent.solid, c.accent.hover, lit.hover), ink(c.text.on_accent))
    } else {
        (mix(c.surface.control, c.state.pressed, lit.hover), mix(c.text.muted, c.accent.text, lit.hover))
    };
    let frame = match new.aspect {
        Some(aspect) => {
            let frame = fit(area, aspect);
            // at the start of its room, so that every name keeps the same distance from its frame
            let frame = frame.translate(vec2(area.left() - frame.left(), 0.0));
            brush.fill(frame, 7.0, fill);
            frame
        }
        None => {
            // any shape: an upright frame and a wide one over it
            let upright = Rect::from_min_size(area.left_top() + vec2(0.0, 12.0) * scale, vec2(45.0, 80.0) * scale);
            let wide = Rect::from_min_size(area.left_top() + vec2(18.0, 36.0) * scale, vec2(74.0, 50.0) * scale);
            brush.edge(upright, 7.0, 1.5, mix(c.line.control_edge, c.text.faint, lit.hover));
            brush.fill(wide.expand(3.0), 9.0, mix(c.surface.panel, c.surface.raised, lit.hover * 0.6));
            brush.fill(wide, 7.0, fill);
            wide
        }
    };
    let (centre, arm, line) = (frame.center(), 7.0, Stroke::new(2.0, sign));
    brush.painter.line_segment([centre - vec2(arm, 0.0), centre + vec2(arm, 0.0)], line);
    brush.painter.line_segment([centre - vec2(0.0, arm), centre + vec2(0.0, arm)], line);
    let left = if stacked { rect.left() + edge } else { frame.right() + between };
    let room = rect.right() - left - 8.0;
    let words = if stacked { rect.bottom() - edge - 20.0 } else { rect.center().y };
    let name = brush.font(if main { TypeRole::Heading } else { TypeRole::Title }, Weight::Semibold);
    brush.text(pos2(left, words - 1.0), Align2::LEFT_BOTTOM, new.name, name, c.text.normal, room);
    brush.text(pos2(left, words + 5.0), Align2::LEFT_TOP, new.detail, brush.font(TypeRole::Caption, Weight::Regular), c.text.muted, room);
}

/// While there are no projects: a place to drop clips on, and the demo.
fn welcome(app: &mut FilmcraftApp, ui: &mut Ui, area: Rect, brush: &Brush, low: Vec2) -> Option<Asked> {
    let ctx = ui.ctx().clone();
    let c = brush.tokens().color;
    let from = area.min.to_vec2();
    let demo = !app.session.prefs.general.hide_demo_project;
    let demo_open = app.project_open() && app.session.demo_open();
    let demo_wide = if demo { ((WELCOME - 52.0) * 16.0 / 9.0).min(area.width() * 0.34) } else { 0.0 };
    let well = Rect::from_min_max(area.min, pos2(area.right() - if demo { demo_wide + GAP } else { 0.0 }, area.bottom()));
    let demo_rect = Rect::from_min_size(pos2(area.right() - demo_wide, area.top()), vec2(demo_wide, demo_wide * 9.0 / 16.0 + 52.0));
    let mut cards = vec![
        Card::new(well.translate(-from), tl!("Choose clips for a new Reel"), "home.chooseClips")
            .description(tl!("They become a new Reel, one after the other. Or click to choose them.")),
    ];
    if demo {
        let name = if demo_open { format!("{}, {}", tl!("Demo project"), tl!("This project is open")) } else { tl!("Demo project").to_owned() };
        cards.push(Card::new(demo_rect.translate(-from), name, format!("home.{DEMO}")));
    }
    let out = Board::new(tl!("Begin"), area.size(), &cards).menus().show_at(ui, area);

    let (lit, place) = (out.lit[0], well.translate(low));
    brush.fill(place, 12.0, mix(c.surface.sunken, c.surface.panel, lit.hover));
    dashes(brush, place, mix(c.line.control_edge, c.text.faint, lit.hover));
    let room = well.width() - 32.0;
    let middle = place.center() + vec2(0.0, 6.0);
    brush.icon(Rect::from_center_size(middle - vec2(0.0, 44.0), Vec2::splat(30.0)), "film", mix(c.text.faint, c.accent.text, lit.hover));
    brush.text(middle, Align2::CENTER_CENTER, if app.touch.on { tl!("Choose your clips") } else { tl!("Drop your clips here") }, brush.font(TypeRole::Heading, Weight::Semibold), c.text.normal, room);
    let hint = if app.touch.on { tl!("They become a new Reel") } else { tl!("They become a new Reel, one after the other. Or click to choose them.") };
    brush.text(middle + vec2(0.0, 25.0), Align2::CENTER_CENTER, hint, brush.font(TypeRole::Body, Weight::Regular), c.text.muted, room);
    crate::automation::access_region(ui, "home.recent.empty", well.shrink(20.0), tl!("No recent projects yet"));
    if lit.focused {
        brush.ring(place, 12.0);
    }

    let mut asked = None;
    if demo {
        let rect = face(brush, demo_rect.translate(low), 12.0, out.lit[1], moves(ui));
        let picture = Rect::from_min_size(rect.min, vec2(rect.width(), rect.width() * 9.0 / 16.0)).shrink(6.0);
        brush.fill(picture, 8.0, c.surface.sunken);
        if let Some((texture, size)) = demo_picture(&ctx) {
            brush.picture(picture, 8.0, texture.id(), size);
            crate::automation::access_node(ui, "home.demoPicture", picture, tl!("Demo project"), egui::accesskit::Role::Image);
        }
        let words = rect.left_bottom() + vec2(14.0, -47.0);
        brush.text(words, Align2::LEFT_TOP, tl!("Demo project"), brush.font(TypeRole::Title, Weight::Semibold), c.text.normal, rect.width() - 28.0);
        let (line, color) = if demo_open { (tl!("Open now"), c.accent.text) } else { (tl!("A finished film to look around in"), c.text.muted) };
        brush.text(words + vec2(0.0, 18.0), Align2::LEFT_TOP, line, brush.font(TypeRole::Caption, Weight::Regular), color, rect.width() - 28.0);
        let near = ui.rect_contains_pointer(demo_rect) || out.lit[1].focused || [HIDE_DEMO, CLOSE_DEMO].iter().any(|key| corner_focused(&ctx, key));
        if near {
            if hide_demo_box(ui, picture, demo_open) {
                // The trash can goes with the card: the keyboard's place stays with the cards here.
                focus::request(&ctx, FocusTarget::Id(out.response.id));
                asked = Some(Asked::HideDemo);
            }
            if demo_open && close_box(ui, Corner::Picture(picture, 0), tl!("Demo project"), CLOSE_DEMO) {
                asked = Some(Asked::CloseDemo);
            }
        }
        // Only the open project's card has a menu: Close.
        if out.menu == Some(1) && demo_open {
            let choices = [MenuEntry::new("close", tl!("Close")).full_key("home.cardMenu.close")];
            if Menu::context(tl!("Demo project"), &out.response).pick(ui, &choices).picked == Some("close") {
                asked = Some(Asked::CloseDemo);
            }
        }
    }
    // A press on a corner box is not the card's.
    asked.or_else(|| out.picked.map(|n| if n == 0 { Asked::ChooseClips } else { Asked::Demo }))
}

/// A dashed line round `rect`: something can be dropped there.
fn dashes(brush: &Brush, rect: Rect, color: Color32) {
    let r = 12.0;
    let inner = rect.shrink(0.75);
    let corner = |centre: Pos2, from: f32| {
        (0..=6).map(move |i| {
            let a = (from + i as f32 * 15.0).to_radians();
            centre + vec2(a.cos(), a.sin()) * r
        })
    };
    let path: Vec<Pos2> = corner(inner.min + vec2(r, r), 180.0)
        .chain(corner(pos2(inner.right() - r, inner.top() + r), 270.0))
        .chain(corner(inner.max - vec2(r, r), 0.0))
        .chain(corner(pos2(inner.left() + r, inner.bottom() - r), 90.0))
        .chain(std::iter::once(pos2(inner.left(), inner.top() + r)))
        .collect();
    brush.painter.extend(egui::Shape::dashed_line(&path, Stroke::new(1.25, color), 6.0, 5.0));
}

/// The demo's opening frame, rendered once off the UI thread.
fn demo_picture(ctx: &egui::Context) -> Option<(TextureHandle, Vec2)> {
    type Slot = Arc<Mutex<(bool, Option<(TextureHandle, Vec2)>)>>;
    let slot: Slot = ctx.data_mut(|d| d.get_temp_mut_or_default::<Slot>(egui::Id::unique("cutkala.home.demo")).clone());
    let begun = std::mem::replace(&mut slot.lock().ok()?.0, true);
    if !begun {
        let (shared, ctx) = (slot.clone(), ctx.clone());
        let work = move || {
            let Some(image) = demo_poster::render(600) else { return };
            let size = vec2(image.size[0] as f32, image.size[1] as f32);
            let texture = ctx.load_texture("demo-poster", image, egui::TextureOptions::LINEAR);
            if let Ok(mut held) = shared.lock() {
                held.1 = Some((texture, size));
            }
            ctx.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = std::thread::Builder::new().name("cutkala-demo-poster".into()).spawn(work) {
            log::warn!("the demo's picture could not be made: {e}");
        }
        #[cfg(target_arch = "wasm32")]
        work();
    }
    slot.lock().ok()?.1.clone()
}
