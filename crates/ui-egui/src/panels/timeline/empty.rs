//! The Timeline's empty state: shown while no sequence is open. It offers the demo project and
//! takes project items and files to make the first sequence.

use craft::theme::Variant;
use craft::ui::buttons::Button;
use craft::ui::contract::{Props as _, Show as _};
use craft::ui::display::{Shade, Text};
use craft::ui::runtime::drag::{DropZone, OsFiles, zone_target};
use egui::Ui;
use serde_json::json;

use super::drops::{self, EmptyDrop};
use crate::FilmcraftApp;
use crate::drag::DragPayload;

/// Shows the empty-state body and registers its drop zones, one per payload type.
pub(crate) fn show(app: &mut FilmcraftApp, ui: &mut Ui) {
    let room = ui.available_rect_before_wrap();
    let has_sequence = app.session.project.items.values().any(|i| matches!(i.kind, filmcraft_project::ItemKind::Sequence(_)));
    let mut open_demo = false;
    {
        let demo = Button::new(tl!("Open Demo Project")).variant(Variant::PRIMARY).automation_key("timeline.openDemo");
        let mut notice = crate::panels::empty_state(tl!("Drop media here to create sequence.")).content(demo, |out| open_demo = out.clicks > 0);
        if has_sequence {
            notice = notice.content(Text::new(tl!("Double-click a sequence in the Project panel to open it here.")).shade(Shade::Muted), |_| {});
        }
        notice.show(ui);
    }
    // As File ▸ New ▸ Demo Project, which asks about unsaved changes first.
    if open_demo && let Err(e) = crate::menus::invoke(app, ui.ctx(), "file.openDemoProject", json!({})) {
        app.ui.status = e;
    }
    // the zones are named every pass the body shows, so a drop released over it always has a target
    let owner = ui.scope_id().with("timeline-empty-drops");
    let zone = || DropZone::new(ui.layer_id(), room);
    let target = drops::empty_rule(room, app.session.prefs.timeline.drop_import_to_timeline);
    let items: Option<EmptyDrop> = zone_target::<DragPayload, _>(ui, owner.with("items"), zone(), &target);
    let files: Option<EmptyDrop> = zone_target::<OsFiles, _>(ui, owner.with("files"), zone(), &target);
    if let Some(drop) = items.or(files) {
        drops::empty_apply(app, ui.ctx(), drop);
    }
}

/// What belongs in a sequence without clips, in the middle of its `lanes`, and the way to get it.
pub(super) fn hint(app: &mut FilmcraftApp, ui: &mut Ui, lanes: egui::Rect) {
    use craft::ui::runtime::env::Env;
    use egui::{Align2, FontId, Rect, vec2};

    let env = Env::of(ui);
    let c = &env.tokens.tokens().color;
    let centre = lanes.center();
    ui.painter().text(centre - vec2(0.0, 18.0), Align2::CENTER_CENTER, tl!("Drop a clip here"), FontId::proportional(13.0), crate::look::color(c.text.muted));
    let mut button = Button::new(tl!("Import")).automation_key("timeline.import");
    let size = button.measure_in(ui, craft::behavior::Proposal::Ideal);
    if button.show_at(ui, Rect::from_center_size(centre + vec2(0.0, 14.0), size)).clicks > 0
        && let Err(e) = crate::menus::invoke(app, ui.ctx(), "file.import", json!({}))
    {
        app.ui.status = e;
    }
}
