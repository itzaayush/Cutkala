//! The Import page: places to look in at the left, and the clips of the one chosen as large pictures that play under the
//! pointer. It is the Media Browser's folder, selection and commands (`mediaBrowser.*`) on a page of its own; starting or
//! opening a project is the start page's (`panels::home`).

use craft::theme::TypeRole;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, Entry as MenuEntry, Gap, Pad, Props as _, RowAlign, Scroll, Show as _, ShowContainer as _, Sizing};
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::menu::Menu;
use craft::ui::runtime::env::Env;
use craft::ui::style::{SurfaceKind, Variant};
use craft::ui::tile_grid::ThumbnailSlider;
use egui::{Align2, Rect, Ui, Vec2, pos2, vec2};
use filmcraft_engine::media_browser as mb;
use serde_json::json;

use super::media_browser::{self as browser, entries};
use crate::FilmcraftApp;
use crate::kit::{Board, Brush, Card, Room, Weight, mix};
use craft::behavior::IconId;

/// The width of the places, and a place's height.
const PLACES: f32 = 236.0;
const LINE: f32 = 32.0;
const HEAD: f32 = 34.0;

/// What a line at the left does.
#[derive(Clone, PartialEq)]
enum Goes {
    /// Shows this folder.
    To(String),
    /// Runs this command, and the editor shows what it added.
    Run(&'static str),
}

struct Place {
    name: String,
    icon: &'static str,
    key: String,
    goes: Goes,
}

struct Group {
    name: &'static str,
    places: Vec<Place>,
}

/// The computer's own folders, drives and memory cards.
#[derive(Clone, Default)]
struct Drives {
    folders: Vec<(String, String)>,
    volumes: Vec<mb::Volume>,
}

/// How long a look at the drives holds, in seconds: a card may come or go.
const DRIVES_HOLD: f64 = 15.0;

/// The drives as they were last seen. A drive of a network that is away takes seconds to say so, so a thread asks.
fn drives(app: &FilmcraftApp, ui: &Ui) -> Drives {
    #[derive(Clone, Default)]
    struct Seen {
        found: std::sync::Arc<std::sync::Mutex<Option<Drives>>>,
        asked: Option<f64>,
    }
    let id = egui::Id::unique("cutkala.import.places");
    let ctx = ui.ctx();
    let now = ctx.input(|i| i.time);
    let mut seen = ctx.data(|d| d.get_temp::<Seen>(id)).unwrap_or_default();
    let known = seen.found.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // one asks at a time: the first look holds as long as it takes
    let waiting = seen.asked.is_some() && std::sync::Arc::strong_count(&seen.found) > 2;
    if !waiting && seen.asked.is_none_or(|at| now - at > DRIVES_HOLD) {
        seen.asked = Some(now);
        let (services, found, ctx) = (app.session.services.clone(), seen.found.clone(), ctx.clone());
        let first = known.is_none();
        let look = move || {
            let tell = |drives: Drives| {
                *found.lock().unwrap_or_else(|e| e.into_inner()) = Some(drives);
                ctx.request_repaint();
            };
            let folders = own_folders(&*services);
            if first {
                tell(Drives { folders: folders.clone(), volumes: Vec::new() });
            }
            let volumes = services.volumes();
            tell(Drives { folders, volumes });
        };
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(look);
        #[cfg(target_arch = "wasm32")]
        look();
    }
    ctx.data_mut(|d| d.insert_temp(id, seen));
    known.unwrap_or_default()
}

/// The folders where clips usually are, with their names.
fn own_folders(services: &dyn filmcraft_engine::Services) -> Vec<(String, String)> {
    let mut folders = Vec::new();
    if let Some(home) = services.home_dir() {
        for name in ["Movies", "Videos", "Downloads", "Desktop", "Pictures"] {
            let path = mb::join(&home, name);
            if services.file_entry(&path).and_then(Result::ok).is_some_and(|entry| entry.is_dir) {
                folders.push((name.to_owned(), path));
            }
        }
        folders.push((tl!("Home folder").to_owned(), home));
    }
    folders
}

fn groups(app: &FilmcraftApp, ui: &Ui) -> Vec<Group> {
    let Drives { folders, volumes } = drives(app, ui);
    let prefs = &app.session.prefs.media_browser;
    let folder = |icon, kind: &str, n: usize, name: String, path: String| Place { name, icon, key: format!("import.{kind}.{n}"), goes: Goes::To(path) };
    let listed = |icon: &'static str, kind: &'static str, paths: &[String]| {
        paths.iter().take(5).enumerate().map(|(n, path)| folder(icon, kind, n, mb::base_name(path), path.clone())).collect::<Vec<_>>()
    };
    let icon_of = |name: &str| match name {
        "Movies" | "Videos" => "film",
        "Downloads" => "arrow_line_down",
        "Desktop" => "monitor",
        "Pictures" => "image",
        _ => "home",
    };
    let run = |name: &str, icon, command: &'static str| Place { name: name.to_owned(), icon, key: format!("import.{command}"), goes: Goes::Run(command) };
    [
        Group {
            name: tl!("Places"),
            places: folders
                .into_iter()
                .enumerate()
                .map(|(n, (name, path))| {
                    let icon = icon_of(&name);
                    folder(icon, "place", n, crate::i18n::t(&name).to_owned(), path)
                })
                .collect(),
        },
        Group {
            name: tl!("Drives and Cards"),
            places: volumes.into_iter().enumerate().map(|(n, v)| folder("drive", "drive", n, if v.name.is_empty() { v.path.clone() } else { v.name }, v.path)).collect(),
        },
        Group { name: tl!("Favorites"), places: listed("star", "favorite", &prefs.favorites) },
        Group { name: tl!("Recent"), places: listed("folder", "recent", &prefs.recent) },
        Group {
            name: tl!("Samples"),
            places: vec![run(tl!("Demo footage"), "sparkles", "file.importDemoFootage"), run(tl!("Bars and Tone"), "grid", "file.newBarsAndTone")],
        },
    ]
    .into_iter()
    .filter(|group| !group.places.is_empty())
    .collect()
}

/// Shows the page.
pub fn show(app: &mut FilmcraftApp, ui: &mut Ui) {
    let gap = Env::of(ui).tokens.tokens().size.pane.gap;
    let room = ui.available_rect_before_wrap();
    let room = Rect::from_min_max(room.min + vec2(gap, 0.0), room.max - vec2(gap, if app.status_bar_shown { 0.0 } else { gap }));
    let left = Rect::from_min_size(room.min, vec2(PLACES, room.height()));
    let right = Rect::from_min_max(pos2(left.right() + gap, room.top()), room.max);
    let mut goes = None;
    for (rect, side) in [(left, "places"), (right, "clips")] {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("import", side)));
        child.shrink_clip_rect(rect);
        if side == "places" {
            Stack::new().label(tl!("Places")).surface(SurfaceKind::Panel).pad(Pad::Regular).gap(Gap::Section).fill().scroll(Scroll::vertical()).show(&mut child, |ui, _| {
                if let Some(to) = places(app, ui) {
                    goes = Some(to);
                }
            });
        } else {
            Stack::new().label(tl!("Clips")).surface(SurfaceKind::Panel).pad(Pad::Regular).fill().show(&mut child, |ui, _| clips(app, ui));
        }
        crate::look::round_card(ui, rect);
    }
    let ctx = ui.ctx().clone();
    match goes {
        Some(Goes::To(path)) => {
            browser::exec(app, &ctx, "mediaBrowser.navigate", json!({"path": path}));
            browser::refresh(&ctx);
        }
        Some(Goes::Run(command)) => {
            if let Err(e) = crate::menus::invoke(app, &ctx, command, json!({})) {
                app.status(e);
            }
            app.ui.mode = crate::state::Mode::Edit;
        }
        None => {}
    }
}

/// The places at the left; the one chosen.
fn places(app: &FilmcraftApp, ui: &mut Ui) -> Option<Goes> {
    Text::new(tl!("Import")).role(TypeRole::Heading).show(ui);
    let mut goes = None;
    let choose = Button::new(tl!("Choose Files…"))
        .icon(craft::ui::primitives::IconSpec::svg(IconId::new("folder")))
        .sizing(Sizing::FillWidth)
        .automation_key("import.file.import")
        .show(ui);
    if choose.clicked() {
        goes = Some(Goes::Run("file.import"));
    }
    let groups = groups(app, ui);
    let here = mb::current_dir(&app.session);
    // the first time, the page begins where clips are, not in the whole home folder
    let untouched = app.session.browser.dir.is_empty() && app.session.prefs.media_browser.last_dir.is_empty();
    if untouched && let Some(Place { goes: to, .. }) = groups.first().and_then(|group| group.places.first()).filter(|place| place.key == "import.place.0") {
        goes = goes.or_else(|| Some(to.clone()));
    }
    let height: f32 = groups.iter().map(|group| HEAD + group.places.len() as f32 * LINE).sum();
    let room = Room::new(vec2(120.0, height)).sizing(Sizing::FillWidth).show(ui).rect;
    let mut cards = Vec::new();
    let mut heads = Vec::new();
    let mut y = 0.0;
    // the folder shown is lit once, where it is listed first
    let mut lit_here = false;
    for group in &groups {
        heads.push((y, group.name));
        y += HEAD;
        for place in &group.places {
            let is_here = !lit_here && matches!(&place.goes, Goes::To(path) if *path == here);
            lit_here |= is_here;
            let rect = Rect::from_min_size(pos2(0.0, y), vec2(room.width(), LINE - 2.0));
            let card = Card::new(rect, place.name.clone(), place.key.clone()).selected(is_here);
            cards.push(if let Goes::To(path) = &place.goes { card.tip(path.clone()) } else { card });
            y += LINE;
        }
    }
    let out = Board::new(tl!("Places"), room.size(), &cards).show_at(ui, room);
    let brush = Brush::new(ui);
    let c = brush.tokens().color;
    let small = brush.font(TypeRole::Caption, Weight::Medium);
    for (y, name) in heads {
        brush.text(room.min + vec2(8.0, y + HEAD - 8.0), Align2::LEFT_BOTTOM, name, small.clone(), c.text.faint, room.width() - 16.0);
    }
    let font = brush.font(TypeRole::Body, Weight::Regular);
    for ((card, place), lit) in cards.iter().zip(groups.iter().flat_map(|group| &group.places)).zip(&out.lit) {
        let rect = card.rect.translate(room.min.to_vec2());
        if card.selected {
            brush.fill(rect, 7.0, c.state.selected);
        } else if lit.hover > 0.0 {
            brush.faded(lit.hover).fill(rect, 7.0, c.state.hover);
        }
        let ink = if card.selected { crate::kit::ink(c.text.normal) } else { mix(c.text.muted, c.text.normal, lit.hover) };
        brush.icon(Rect::from_center_size(rect.left_center() + vec2(17.0, 0.0), Vec2::splat(15.0)), place.icon, if card.selected { crate::kit::ink(c.accent.text) } else { ink });
        brush.text(rect.left_center() + vec2(34.0, 0.0), Align2::LEFT_CENTER, &card.name, font.clone(), ink, rect.width() - 42.0);
        if lit.focused {
            brush.ring(rect.shrink(1.0), 7.0);
        }
    }
    out.picked.and_then(|at| groups.iter().flat_map(|group| &group.places).nth(at)).map(|place| place.goes.clone()).or(goes)
}

/// A folder's card among the clips, and the room between two.
const FOLDER: Vec2 = vec2(212.0, 38.0);
const FOLDER_GAP: f32 = 8.0;

/// The folders of the folder shown: a click goes into one, its menu brings the whole of it in.
fn folder_cards(app: &mut FilmcraftApp, ui: &mut Ui, folders: &[mb::Entry], columns: usize) {
    let height = folders.len().div_ceil(columns) as f32 * (FOLDER.y + FOLDER_GAP);
    let room = Room::new(vec2(120.0, height)).sizing(Sizing::FillWidth).show(ui).rect;
    let wide = (room.width() - FOLDER_GAP * (columns - 1) as f32) / columns as f32;
    let cards: Vec<Card> = folders
        .iter()
        .enumerate()
        .map(|(n, folder)| {
            let at = pos2((n % columns) as f32 * (wide + FOLDER_GAP), (n / columns) as f32 * (FOLDER.y + FOLDER_GAP));
            Card::new(Rect::from_min_size(at, vec2(wide, FOLDER.y)), folder.name.clone(), format!("import.folder.{n}"))
        })
        .collect();
    let out = Board::new(tl!("Folders"), room.size(), &cards).menus().show_at(ui, room);
    let brush = Brush::new(ui);
    let c = brush.tokens().color;
    let font = brush.font(TypeRole::Body, Weight::Regular);
    for (card, lit) in cards.iter().zip(&out.lit) {
        let rect = card.rect.translate(room.min.to_vec2());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        brush.fill(rect, 8.0, mix(c.surface.control, c.state.pressed, lit.hover));
        brush.icon(Rect::from_center_size(rect.left_center() + vec2(20.0, 0.0), Vec2::splat(16.0)), "folder", mix(c.text.muted, c.accent.text, lit.hover));
        brush.text(rect.left_center() + vec2(38.0, 0.0), Align2::LEFT_CENTER, &card.name, font.clone(), c.text.normal, rect.width() - 48.0);
        if lit.focused {
            brush.ring(rect, 8.0);
        }
    }
    let ctx = ui.ctx().clone();
    let mut open = out.picked;
    if let Some(n) = out.menu.filter(|n| *n < folders.len()) {
        let choices = [
            MenuEntry::new("open", tl!("Open")).full_key("import.folderMenu.open"),
            MenuEntry::new("import", tl!("Import Folder")).full_key("import.folderMenu.import"),
        ];
        match Menu::context(tl!("Folders"), &out.response).pick(ui, &choices).picked {
            Some("open") => open = Some(n),
            Some("import") => {
                browser::exec(app, &ctx, "mediaBrowser.import", json!({"paths": [folders[n].path], "imageSequence": false}));
                app.ui.mode = crate::state::Mode::Edit;
            }
            _ => {}
        }
    }
    if let Some(n) = open {
        browser::exec(app, &ctx, "mediaBrowser.navigate", json!({"path": folders[n].path}));
        browser::refresh(&ctx);
    }
}

/// The quick filters: the engine's kinds of file.
const KINDS: [(&str, &str); 4] = [("all", "All"), ("video", "Video"), ("image", "Photos"), ("audio", "Sound")];

/// The clips of the folder shown, over what is chosen and Import.
fn clips(app: &mut FilmcraftApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let dir = mb::current_dir(&app.session);
    let prefs = app.session.prefs.media_browser.clone();
    Row::new().fill_width().show(ui, |ui, _| {
        let up = IconButton::new(IconId::new("arrow_up")).label(tl!("Up One Level")).enabled(mb::parent(&dir).is_some()).automation_key("import.up").show(ui);
        if up.clicks > 0 {
            browser::exec(app, &ctx, "mediaBrowser.navigate", json!({"up": true}));
            browser::refresh(&ctx);
        }
        let name = mb::base_name(&dir);
        Text::new(if name.is_empty() { dir.clone() } else { name }).role(TypeRole::Heading).show(ui);
        Text::new(dir.clone()).shade(Shade::Faint).elide(Elide::Start).sizing(Sizing::FillWidth).automation_key("import.path").show(ui);
        let kinds: Vec<MenuEntry<String>> =
            KINDS.iter().map(|(kind, name)| MenuEntry::new((*kind).to_owned(), crate::i18n::t(name).to_owned()).full_key(format!("import.kind.{kind}"))).collect();
        let shown = Segmented::new(tl!("Kinds of file"), Bind::given(prefs.file_types.clone()), &kinds).show(ui);
        if let Some(kind) = shown.value() {
            browser::exec(app, &ctx, "mediaBrowser.settings", json!({"fileTypes": kind}));
        }
    });
    let listed = browser::listing(app, &ctx, &dir, &prefs.file_types);
    let selected = app.session.browser.selection.len();
    let mut import = false;
    let app_cell = std::cell::RefCell::new(&mut *app);
    Stack::new()
        .fill()
        .footer(|ui, _| {
            let app = &mut **app_cell.borrow_mut();
            Row::new().fill_width().align(RowAlign::Start).gap(Gap::Item).show(ui, |ui, _| {
                let count = listed.as_ref().map_or(0, |entries| entries.iter().filter(|e| !e.is_dir).count());
                let words = if selected > 0 { tlf!("{sel} of {total} chosen", sel = selected, total = count) } else if count == 0 { tl!("No clips").to_owned() } else if count == 1 { tl!("1 file").to_owned() } else { tlf!("{total} files", total = count) };
                Text::new(words).shade(Shade::Muted).sizing(Sizing::FillWidth).automation_key("import.count").show(ui);
                let zoom = f64::from(app.ui.media_browser.page_zoom);
                let slider = ThumbnailSlider::new(tl!("Thumbnail size"), Bind::given(zoom), browser::zoom_steps()).automation_key("import.thumbnailSize").show(ui);
                for event in &slider.events {
                    use craft::behavior::EditEvent;
                    if let EditEvent::Update { value: after, .. } | EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } = event {
                        app.ui.media_browser.page_zoom = *after as f32;
                    }
                }
                let label = match selected {
                    0 | 1 => tl!("Import").to_owned(),
                    n => tlf!("Import {n} Files", n),
                };
                import = Button::new(label).variant(Variant::PRIMARY).enabled(selected > 0).automation_key("import.selected").show(ui).clicked();
            });
        })
        .show(ui, |ui, _| {
            let app = &mut **app_cell.borrow_mut();
            match &listed {
                Ok(entries) if entries.is_empty() => {
                    super::empty_state(tl!("No clips in this folder. Choose another place at the left, or drop files on the window.")).show(ui);
                }
                Ok(entries) => {
                    // the listing has the folders first
                    let (folders, files) = entries.split_at(entries.iter().take_while(|entry| entry.is_dir).count());
                    let room = ui.available_rect_before_wrap();
                    let room = Rect::from_min_max(room.min + vec2(0.0, 8.0), room.max);
                    let columns = (((room.width() + FOLDER_GAP) / (FOLDER.x + FOLDER_GAP)) as usize).max(1);
                    let need = folders.len().div_ceil(columns) as f32 * (FOLDER.y + FOLDER_GAP);
                    let most = if files.is_empty() { room.height() } else { (room.height() * 0.36).max(2.0 * (FOLDER.y + FOLDER_GAP)) };
                    let split = room.top() + need.min(most);
                    if !folders.is_empty() {
                        let place = Rect::from_min_max(room.min, pos2(room.right(), split));
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(place).id_salt("import-folders"));
                        child.shrink_clip_rect(place.expand(3.0));
                        Stack::new().label(tl!("Folders")).fill().scroll(Scroll::vertical()).show(&mut child, |ui, _| folder_cards(app, ui, folders, columns));
                    }
                    if !files.is_empty() {
                        let place = Rect::from_min_max(pos2(room.left(), split + if folders.is_empty() { 0.0 } else { 6.0 }), room.max);
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(place).id_salt("import-files"));
                        child.shrink_clip_rect(place);
                        let zoom = f64::from(app.ui.media_browser.page_zoom);
                        entries::thumbnails(app, &mut child, files, zoom, true);
                    }
                }
                Err(e) => {
                    Text::new(tlf!("Cannot open {dir}: {e}", dir, e)).show(ui);
                }
            }
        });
    if import {
        browser::exec(app, &ctx, "mediaBrowser.import", json!({"imageSequence": false}));
        app.ui.mode = crate::state::Mode::Edit;
    }
}
