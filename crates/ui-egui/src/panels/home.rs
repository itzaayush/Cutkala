//! The start page, behind the header's house: a greeting, new videos in their real shapes, the project worked on last
//! with its picture, and the other recent ones ([`page`]). Clips dropped on it become a new Reel; work a crash left
//! unsaved is offered in a slim line on top. With no projects yet it says how to begin, and offers the demo.
//!
//! With a project open, its card says so: a click goes back into it, and the Close box in its picture's corner (shown on
//! hover or focus) or its menu's Close closes it as File ▸ Close Project does. The demo card's trash can hides that card
//! for good; the demo stays in File ▸ New.

mod demo_poster;
mod page;
mod pictures;
mod recent;

use craft::behavior::IconId;
use craft::host::PickRequest;
use craft::theme::{ControlSize, Variant};
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Politeness, Props as _, Scroll, Show as _, ShowContainer as _, announce};
use craft::ui::layout_components::Stack;
use craft::ui::primitives::{IconSpec, paint_icon};
use craft::ui::runtime::env::Env;
use craft::ui::runtime::focus;
use craft::ui::runtime::open::{OpenRequest, request_open};
use craft::ui::style::{DataColor, UiTokens};
use serde_json::json;

use crate::FilmcraftApp;
use recent::RecentAction;

/// What the user asked of the page in a pass.
enum Asked {
    Command(&'static str),
    Demo,
    CloseDemo,
    HideDemo,
    ChooseClips,
    Check,
    Link(&'static str),
    Recent(RecentAction),
}

/// The card that starts the demo project.
const DEMO: &str = "file.openDemoProject";

/// The card that opens a project file through the Open dialog.
const OPEN: &str = "file.open";

/// The Open Project… card's wait: the `document_epoch` at the card's click, and the pass Home last showed it.
const OPEN_WAIT: &str = "filmcraft.home.openProject";

/// After Open Project…, the editor shows the project the dialog opened. Kept from the card's click (holding the
/// `document_epoch` then) until a project opens or Home stops showing. The pick's answer alone doesn't end it: in the
/// browser the picked file is read after the dialog closes, and only then opens.
fn follow_open(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let id = egui::Id::unique(OPEN_WAIT);
    let Some((epoch, seen)) = ctx.data(|d| d.get_temp::<(u64, u64)>(id)) else { return };
    let pass = ctx.cumulative_pass_nr();
    // Home was away for a pass: a project opened since was not this card's.
    if seen + 1 < pass {
        ctx.data_mut(|d| d.remove::<(u64, u64)>(id));
        return;
    }
    if app.session.document_epoch != epoch && app.project_open() {
        app.ui.mode = crate::state::Mode::Edit;
        ctx.data_mut(|d| d.remove::<(u64, u64)>(id));
    } else {
        ctx.data_mut(|d| d.insert_temp(id, (epoch, pass)));
    }
}

/// Opens the Open dialog for the Open Project… card; [`follow_open`] shows the project it opens.
fn open_project(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let epoch = app.session.document_epoch;
    match crate::menus::invoke(app, ctx, OPEN, json!({})) {
        Ok(_) => {
            let pass = ctx.cumulative_pass_nr();
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique(OPEN_WAIT), (epoch, pass)));
        }
        Err(e) => app.status(e),
    }
}

/// Closes the open project as File ▸ Close Project does: the same command, so unsaved changes ask first, and Home
/// shows no project once it closes.
fn close(app: &mut FilmcraftApp, ctx: &egui::Context) {
    if let Err(e) = crate::menus::invoke(app, ctx, "file.closeProject", json!({})) {
        app.status(e);
    }
}

/// The demo card's boxes: Close while the demo is open, and the trash can that hides the card.
const CLOSE_DEMO: &str = "home.close";
const HIDE_DEMO: &str = "home.hideDemoProject";

/// The egui id a corner box stands under, by its automation key.
fn corner_id(key: &str) -> egui::Id {
    egui::Id::unique(("filmcraft.home.corner", key))
}

/// Where a corner box stands.
#[derive(Clone, Copy)]
pub(super) enum Corner {
    /// In the top end corner of a picture, with this many boxes after it.
    Picture(egui::Rect, u8),
}

impl Corner {
    /// The box's square, set in from the edges.
    fn rect(self, tokens: &UiTokens) -> egui::Rect {
        let (side, tight) = (tokens.size.control.md, tokens.space.gap.tight);
        let Self::Picture(picture, after) = self;
        let (corner, gap, after) = (picture.right_top(), tight, f32::from(after));
        egui::Rect::from_min_size(corner + egui::vec2(-gap - side - after * (side + tight), gap), egui::Vec2::splat(side))
    }
}

/// The box that closes the open project `name`, drawn while [`corner_shows`]. Returns whether it was pressed.
pub(super) fn close_box(ui: &mut egui::Ui, corner: Corner, name: &str, key: &str) -> bool {
    corner_box(ui, corner, "close", (tlf!("Close {name}", name), tl!("Close")), key)
}

/// The minus sign in the corner of a recent project's `picture`, which takes the project `name` off the list: not a trash
/// can, as the project's file stays. Returns whether it was pressed.
pub(super) fn remove_box(ui: &mut egui::Ui, picture: egui::Rect, name: &str, key: &str) -> bool {
    let label = tlf!("Remove {name} from Recent Files", name);
    corner_box(ui, Corner::Picture(picture, 0), "minus", (label, tl!("Remove from Recent Files")), key)
}

/// Whether the corner box `key` has keyboard focus.
pub(super) fn corner_focused(ctx: &egui::Context, key: &str) -> bool {
    ctx.data(|d| d.get_temp(corner_id(key))).is_some_and(|id| focus::has(ctx, id))
}

/// The trash can that hides the Demo project card, in the corner of its thumbnail `picture`, before the Close box
/// while the demo is open (`beside_close`). Returns whether it was pressed.
fn hide_demo_box(ui: &mut egui::Ui, picture: egui::Rect, beside_close: bool) -> bool {
    let label = tl!("Hide Demo Project");
    corner_box(ui, Corner::Picture(picture, u8::from(beside_close)), "trash", (label.to_string(), label), HIDE_DEMO)
}

/// A small button over the corner of a picture. At rest it is a quiet grey icon over a see-through face in the panel's
/// colour, so it reads on any picture. Under
/// the pointer (or with focus) its face lifts to a lighter grey (a darker one in a light theme) and its icon takes the
/// text's ink. Not red: it deletes nothing. Returns whether it was pressed.
fn corner_box(ui: &mut egui::Ui, corner: Corner, icon: &'static str, (label, tooltip): (String, &str), key: &str) -> bool {
    let id = corner_id(key);
    let ctx = ui.ctx().clone();
    let env = Env::of(ui);
    let at = corner.rect(&env.tokens);
    // The button gives the box its role, name, focus, key and automation id, drawn fully transparent: the face is
    // painted below, over the picture or the row's text.
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(at).id_salt(id));
    child.set_opacity(0.0);
    let button = IconButton::new(IconId::new(icon))
        .label(label)
        .tooltip(tooltip.to_string())
        .variant(Variant::GHOST)
        .size(ControlSize::Md)
        .automation_key(key)
        .show(&mut child);
    // Read before taking the context's data lock: `has_focus` reads the context too.
    let (focused, button_id) = (button.response.has_focus(), button.response.id);
    ctx.data_mut(|d| d.insert_temp(id, button_id));
    let sx = craft::ui::style::StyleCx::of_env(&ctx, &env);
    let tokens = sx.tokens;
    let color = |rgba| sx.color(rgba).egui();
    let (panel, text) = (color(tokens.color.surface.panel), color(tokens.color.text.normal));
    let rounding = UiTokens::corner(tokens.shape.radius.control);
    let painter = ui.painter();
    let ink = if button.response.hovered() || focused {
        painter.rect_filled(at, rounding, panel.lerp_to_gamma(text, 0.2));
        text
    } else {
        painter.rect_filled(at, rounding, panel.gamma_multiply(0.8));
        color(tokens.color.text.muted)
    };
    let glyph = IconSpec::svg(IconId::new(icon)).data_color(DataColor::new(ink));
    paint_icon(painter, &env.tokens, env.direction, egui::Rect::from_center_size(at.center(), egui::Vec2::splat(tokens.size.icon.sm)), &glyph);
    if focused {
        let ring = egui::Stroke::new(tokens.stroke.focus, color(tokens.color.line.focus));
        painter.rect_stroke(at, rounding, ring, egui::StrokeKind::Inside);
    }
    // A press can put another box or row under the pointer, so the rest of a double-click is not a press of that one.
    let again = ctx.input(|i| {
        let primary = egui::PointerButton::Primary;
        i.pointer.button_double_clicked(primary) || i.pointer.button_triple_clicked(primary)
    });
    craft::ui::contract::clicked(&button) && !again
}

/// Shows the start page.
pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    follow_open(app, &ctx);
    let mut asked = None;
    Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
        // A pass applies only its own input; a measuring pass has none.
        if let Some(what) = page::show(app, ui) {
            asked = Some(what);
        }
    });
    if let Some(asked) = asked {
        act(app, &ctx, asked);
    }
}

/// Does what was asked for.
fn act(app: &mut FilmcraftApp, ctx: &egui::Context, asked: Asked) {
    let command = match asked {
        Asked::Command(OPEN) => return open_project(app, ctx),
        // The open demo's card goes back into it, as it stands.
        Asked::Demo if app.project_open() && app.session.demo_open() => {
            app.ui.mode = crate::state::Mode::Edit;
            return;
        }
        Asked::Command(command) => command,
        Asked::Demo => DEMO,
        Asked::CloseDemo => return close(app, ctx),
        Asked::HideDemo => {
            return match crate::menus::invoke(app, ctx, HIDE_DEMO, json!({})) {
                // Without a preferences file the choice lasts for this session only.
                Ok(reply) if reply.get("saved").and_then(serde_json::Value::as_bool) == Some(false) => {
                    announce(ctx, tl!("Demo project hidden for this session only"), Politeness::Polite)
                }
                Ok(_) => announce(ctx, tl!("Demo project hidden"), Politeness::Polite),
                Err(e) => app.status(e),
            };
        }
        Asked::ChooseClips => return choose_clips(app, ctx),
        Asked::Check => return crate::touch::check::start(app),
        Asked::Link(url) => {
            crate::links::open(app, ctx, url);
            return;
        }
        Asked::Recent(action) => return act_on_recent(app, ctx, action),
    };
    match crate::menus::invoke(app, ctx, command, json!({})) {
        // A prompt answers first; the page stays until a project opens.
        Ok(reply) if reply.get("dialog").is_some() => {}
        Ok(_) => app.ui.mode = crate::state::Mode::Edit,
        Err(e) => app.status(e),
    }
}

/// Asks for clips and starts a Reel with them.
fn choose_clips(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let kinds: Vec<&str> =
        filmcraft_media::VIDEO_EXTENSIONS.iter().chain(filmcraft_media::STILL_EXTENSIONS).chain(filmcraft_media::AUDIO_EXTENSIONS).copied().collect();
    let request = PickRequest::open_many("import").title(tl!("Choose Clips")).filter(tl!("Media"), &kinds).filter(tl!("All files"), &["*"]);
    let ctx = ctx.clone();
    app.pick_ui(request, move |app, picked| {
        let paths = crate::native_dialogs::path_strings(&picked);
        if !paths.is_empty() {
            app.start_reel_with(&ctx, paths);
        }
    });
}

fn act_on_recent(app: &mut FilmcraftApp, ctx: &egui::Context, action: RecentAction) {
    let open_path = if app.project_open() { app.session.path.clone() } else { None };
    match action {
        // The open project's card goes back into it, as it stands, not as its file last saved it.
        RecentAction::Open(path) if open_path.as_deref() == Some(path.as_str()) => app.ui.mode = crate::state::Mode::Edit,
        RecentAction::Close => close(app, ctx),
        RecentAction::Open(path) => {
            if super::save_prompts::ask_before_open(app, ctx, &path, true, Vec::new()).is_none() {
                match crate::menus::invoke(app, ctx, "file.open", json!({"path": path})) {
                    Ok(_) => app.ui.mode = crate::state::Mode::Edit,
                    Err(e) => app.status(e),
                }
            }
        }
        RecentAction::Remove(path) => {
            let name = std::path::Path::new(&path).file_name().map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
            match crate::menus::invoke(app, ctx, "file.removeRecent", json!({"path": path})) {
                Ok(_) => announce(ctx, tlf!("{name} removed from Recent Files", name), Politeness::Polite),
                Err(e) => app.status(e),
            }
        }
        RecentAction::Clear => {
            if let Err(e) = crate::menus::invoke(app, ctx, "file.clearRecent", json!({})) {
                app.status(e);
            }
        }
        RecentAction::Reveal(path) => request_open(ctx, OpenRequest::Reveal(path.into())),
    }
}
