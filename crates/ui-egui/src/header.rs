//! The header bar: Home and Import / Edit / Export as one switch at the start, the menus after it (on macOS the native
//! menu bar has them), the project's name with a dot that says whether it is saved in the middle, and the workspace with
//! the quick actions at the end.

use std::cell::RefCell;

use craft::behavior::{IconId, MotionKind};
use craft::menu::MenuBarUi;
use craft::theme::TypeRole;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{BodyCx, PopupKind, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::patterns::dock::{SwitcherActions, SwitcherKind, WorkspaceSwitcher};
use craft::ui::pickers::SelectLook;
use craft::ui::runtime::commands::CommandRef;
use craft::ui::runtime::env::with_env;
use craft::ui::shell::TitleBar;
use craft::ui::style::GlyphRole;
use egui::{Align2, Rect, pos2, vec2};

use crate::FilmcraftApp;
use crate::kit::{Board, Brush, Card, Weight, glide, mix};
use crate::state::Mode;

/// The pages of the switch, in order.
const MODES: [Mode; 4] = [Mode::Home, Mode::Import, Mode::Edit, Mode::Export];

/// The workspace commands of the switcher's list, after the workspaces themselves. The ids are the
/// automation keys' tails as well (`header.workspaces.<action>`).
const WORKSPACE_ACTIONS: [&str; 4] = ["reset", "saveChanges", "saveAs", "edit"];

/// The mode a tab names, as its automation key's tail.
fn mode_key(mode: Mode) -> &'static str {
    match mode {
        Mode::Home => "home",
        Mode::Import => "import",
        Mode::Edit => "edit",
        Mode::Export => "export",
    }
}

/// The switch's height, the marker's inset in it, and the room beside a page's name.
const SWITCH: f32 = 30.0;
const INSET: f32 = 3.0;
const NAME_PAD: f32 = 13.0;

/// The switch between the pages. A marker slides to the shown one. With no project open only Home can be picked, as each
/// other page is an open project's.
fn mode_switch(app: &mut FilmcraftApp, ui: &mut egui::Ui, project_open: bool) {
    let brush = Brush::new(ui);
    let font = brush.font(TypeRole::Label, Weight::Medium);
    let label = |mode| match mode {
        Mode::Home => tl!("Home"),
        Mode::Import => tl!("Import"),
        Mode::Edit => tl!("Edit"),
        Mode::Export => tl!("Export"),
    };
    let mut x = INSET;
    let cards: Vec<Card> = MODES
        .iter()
        .map(|mode| {
            let name = label(*mode);
            let width = if *mode == Mode::Home { 34.0 } else { (brush.width(name, font.clone()) + 2.0 * NAME_PAD).ceil() };
            let rect = Rect::from_min_size(pos2(x, INSET), vec2(width, SWITCH - 2.0 * INSET));
            x += width;
            let enabled = project_open || *mode == Mode::Home;
            let key = if *mode == Mode::Home { "header.home".to_owned() } else { format!("header.mode.{}", mode_key(*mode)) };
            let card = Card::new(rect, name, key).selected(app.ui.mode == *mode).enabled(enabled);
            match (*mode, enabled) {
                (Mode::Home, _) => card.tip(name),
                (_, true) => card,
                (_, false) => card.tip(needs_project(name)),
            }
        })
        .collect();
    let out = Board::new(tl!("Mode"), vec2(x + INSET, SWITCH), &cards).tabs().show(ui);
    let track = out.response.rect;
    let t = brush.tokens().clone();
    // let into the bar, with the marker standing in it
    brush.fill(track, SWITCH / 2.0, t.color.surface.background);
    let shown = MODES.iter().position(|mode| *mode == app.ui.mode).unwrap_or_default();
    let place = |at: usize| cards[at].rect.translate(track.min.to_vec2());
    let marker = glide(ui, out.response.id.with("marker"), cards[shown].rect, 180.0, MotionKind::Travel).translate(track.min.to_vec2());
    brush.fill(marker, marker.height() / 2.0, t.color.surface.raised);
    for (at, mode) in MODES.iter().enumerate() {
        let (rect, lit) = (place(at), out.lit[at]);
        let ink = if !cards[at].enabled {
            crate::kit::ink(t.color.text.disabled)
        } else {
            let on = if at == shown { 1.0 } else { lit.hover * 0.7 };
            mix(t.color.text.muted, t.color.text.normal, glide(ui, out.response.id.with(("ink", at)), on, 140.0, MotionKind::Fade))
        };
        if *mode == Mode::Home {
            brush.icon(Rect::from_center_size(rect.center(), vec2(15.0, 15.0)), "home", ink);
        } else {
            brush.text(rect.center(), Align2::CENTER_CENTER, &cards[at].name, font.clone(), ink, f32::INFINITY);
        }
        if lit.focused {
            brush.ring(rect.shrink(1.0), rect.height() / 2.0);
        }
    }
    if let Some(at) = out.picked {
        match MODES[at] {
            Mode::Home => app.ui.mode = Mode::Home,
            // a finger gets the system's picker instead of the page made for a mouse
            Mode::Import if app.touch.on => {
                if let Err(e) = crate::menus::invoke(app, ui.ctx(), "file.import", serde_json::json!({})) {
                    app.status(e);
                }
            }
            // `set_mode` stops the transports before Export, which only previews
            mode => app.set_mode(mode),
        }
    }
}

/// The project's name in the room between the menus and the end, on the window's middle where that fits, with a dot:
/// saffron while there are changes to save. A click saves them.
fn project_name(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let room = ui.available_rect_before_wrap();
    let room = Rect::from_x_y_ranges(room.x_range().shrink(12.0), ui.max_rect().y_range());
    let brush = Brush::new(ui);
    let whole = app.document_title();
    let edited = app.project_open() && app.session.is_dirty();
    let name = if app.holds.title_override.is_none() && app.project_open() { app.session.project.name.clone() } else { whole.clone() };
    let font = brush.font(TypeRole::Label, Weight::Medium);
    let dot = if app.project_open() { 14.0 } else { 0.0 };
    let width = (brush.width(&name, font.clone()) + dot + 20.0).min(room.width());
    if width < 60.0 {
        return;
    }
    let middle = ui.ctx().content_rect().center().x.clamp(room.left() + width / 2.0, room.right() - width / 2.0);
    let rect = Rect::from_center_size(pos2(middle, room.center().y), vec2(width, 26.0));
    let tip = match (app.project_open(), edited) {
        (false, _) => None,
        (true, true) => Some(tl!("There are changes to save. Click to save.")),
        (true, false) => Some(tl!("Everything is saved")),
    };
    let mut card = Card::new(Rect::from_min_size(egui::Pos2::ZERO, rect.size()), whole, "header.project").enabled(edited);
    if let Some(tip) = tip {
        card = card.tip(tip);
    }
    let out = Board::new(tl!("Project"), rect.size(), std::slice::from_ref(&card)).show_at(ui, rect);
    let t = brush.tokens().clone();
    if out.lit[0].hover > 0.0 {
        brush.faded(out.lit[0].hover).fill(rect, 7.0, t.color.state.hover);
    }
    let ink = if app.project_open() { t.color.text.normal } else { t.color.text.muted };
    let text = brush.text(rect.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, &name, font, ink, width - 20.0 - dot);
    if app.project_open() {
        let at = text.right_center() + vec2(9.0, 0.5);
        let on = glide(ui, out.response.id.with("edited"), f32::from(u8::from(edited)), 160.0, MotionKind::Fade);
        brush.painter.circle_filled(at, 2.5 + on * 0.5, mix(t.color.line.control_edge, t.color.accent.solid, on));
    }
    if out.lit[0].focused {
        brush.ring(rect, 7.0);
    }
    if out.picked.is_some()
        && let Err(e) = crate::menus::invoke(app, ui.ctx(), "file.save", serde_json::json!({}))
    {
        app.status(e);
    }
}

/// Draws the header in the title slot. A move band and the window's caption buttons are the title bar's, which also
/// keeps the room of the macOS window buttons at the start.
///
/// With no project open (the start page) the bar keeps every control, Progress only while a job runs: switching
/// workspaces, Appearance Mode and Full screen work, and what acts on a project shows disabled with a tooltip that says
/// to open or create one.
pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, _cx: &mut BodyCx<'_>) {
    let title = app.document_title();
    let project_open = app.project_open();
    let show_menu_bar = app.ui.show_menu_bar;
    // The start and the end of the bar run one after the other inside one bar pass, never nested,
    // and both edit the app.
    let app = RefCell::new(app);
    let bar = TitleBar::new()
        .popups_below()
        .label(title)
        .trailing(|ui, _| {
            let mut guard = app.borrow_mut();
            let app: &mut FilmcraftApp = &mut guard;
            let ctx = ui.ctx().clone();
            let rows: Vec<CommandRef> = WORKSPACE_ACTIONS.iter().map(|action| CommandRef::new(format!("window.workspace.{action}"))).collect();
            // The workspace lays out the editor's panels; picked on Home, it is the layout the editor opens in.
            let switched = WorkspaceSwitcher::new(&app.workspaces)
                .kind(SwitcherKind::Select)
                .look(SelectLook::Quiet)
                // The header's list shows Reset, Save Changes, Save as New and Edit under the names.
                .actions(SwitcherActions::Inline)
                .commands(rows)
                .automation_keys("header.workspaceName", "header.workspaces")
                .show(ui)
                .switched;
            if let Some(name) = switched {
                app.set_workspace(&name);
            }
            ui.multiply_opacity(MENU_OPACITY);
            quick_actions(app, ui, project_open);
            // Appearance Mode: click for the next one (Auto, Light, Dark); the icon shows the current one.
            // The mode the theme selection shows, which a theme picked from any surface sets, not the saved preference.
            let (icon, mode) = match app.theme.shown().mode {
                Some(craft::theme::ModeChoice::System) => ("monitor", tl!("Sync with system")),
                Some(craft::theme::ModeChoice::Light) => ("sun", tl!("Light")),
                _ => ("moon", tl!("Dark")),
            };
            let tip = format!("{}: {mode}", tl!("Appearance Mode"));
            let appearance = quiet(icon, tip.clone(), tip, "header.appearance").show(ui);
            let _ =
                craft::ui::menu::Menu::context(tl!("Appearance Mode"), &appearance).show(ui, |ui, _| crate::panels::settings::appearance_context_menu(app, ui));
            if clicked(&appearance) {
                crate::panels::settings::cycle_appearance(app, &ctx);
            }
            // on Android the app always fills the screen
            if !cfg!(target_os = "android") {
                let full = quiet("maximize_2", tl!("Full screen").into(), tl!("Full screen").into(), "header.fullscreen").show(ui);
                if clicked(&full) {
                    let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
                }
            }
        })
        .show(ui, |ui, _| {
            let mut guard = app.borrow_mut();
            let app: &mut FilmcraftApp = &mut guard;
            mode_switch(app, ui, project_open);
            if show_menu_bar {
                // quieter than what is worked with: the menus come forward as they open
                with_env(
                    ui,
                    |_| {},
                    |ui| {
                        ui.multiply_opacity(MENU_OPACITY);
                        MenuBarUi::new(&app.menu_bar).show(ui);
                    },
                );
            }
            project_name(app, ui);
        });
    // The bar only reports its Close button. The close goes the way of File ▸ Exit, so unsaved changes ask first (#5683).
    if bar.output.close_requested {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// How strongly the menus' names and the icons at the end show.
const MENU_OPACITY: f32 = 0.74;

/// A quiet icon at the end of the bar.
fn quiet(icon: &'static str, label: String, tip: String, key: &'static str) -> IconButton<'static> {
    IconButton::new(IconId::new(icon)).label(label).tooltip(tip).glyphs(GlyphRole::Tool).automation_key(key)
}

/// The tooltip of a control that acts on a project while none is open.
fn needs_project(name: &str) -> String {
    tlf!("{name}: open or create a project first", name = name)
}

/// The quick actions: Quick Export, Progress, Search and Volume. With no project open, Quick Export, Search and Volume
/// show disabled and say why, and Progress shows only while a job runs.
fn quick_actions(app: &mut FilmcraftApp, ui: &mut egui::Ui, project_open: bool) {
    let tip = |name: &str| if project_open { name.to_string() } else { needs_project(name) };
    // The button shows the on look while its popover is open.
    let quick_open = app.ui.export.quick_open && project_open;
    let quick = quiet("export", tl!("Quick Export").into(), tip(tl!("Quick Export")), "header.quickExport")
        .enabled(project_open)
        .popup(PopupKind::Dialog)
        .expanded(quick_open)
        .selected(quick_open)
        .show(ui);
    if project_open {
        crate::panels::export_mode::quick_export(app, ui, &quick);
    }
    if project_open || app.background_job_running() {
        progress_button(app, ui);
    }
    let search = quiet("search", tl!("Search").into(), tip(tl!("Search")), "header.search").enabled(project_open).show(ui);
    if project_open && clicked(&search) {
        // The Effects panel is the editor's: from Home or another page, the editor shows it.
        app.set_mode(Mode::Edit);
        app.show_panel(crate::dock::PanelKind::Effects);
    }
    let volume = quiet("volume", tl!("Volume").into(), tip(tl!("Volume")), "header.volume").enabled(project_open).show(ui);
    if project_open && clicked(&volume) {
        app.set_mode(Mode::Edit);
        app.show_panel(crate::dock::PanelKind::AudioTrackMixer);
    }
}

/// Progress: the Export page, where the queue's jobs show.
fn progress_button(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let progress = quiet("bell", tl!("Progress").into(), tl!("Progress").into(), "header.notifications").show(ui);
    if clicked(&progress) {
        app.set_mode(Mode::Export);
    }
}
