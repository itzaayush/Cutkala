//! Steady and Remove Background in the interface: their submenus in a clip's menu, what is said about them above a
//! clip's effects (how much the picture is enlarged, how far its footage is looked through, the download of what
//! finds people), and the word on the Program monitor while a picture isn't ready.
//!
//! Automation ids: `timeline.clipMenu.steady.<amount>`, `timeline.clipMenu.background.<show>`, `picture.steady`,
//! `picture.background`, `picture.model` (the notices).

use std::sync::atomic::Ordering;

use craft::keymap::CommandRef;
use craft::menu::{Item, Node};
use craft::theme::variant::Tone;
use craft::ui::buttons::Link;
use craft::ui::contract::{Props as _, Show as _};
use craft::ui::display::Progress as Bar;
use craft::ui::notices::{Notice, NoticeAction, NoticeLayout};
use filmcraft_engine::picture::{self, Missing, PERSON_MODEL, Progress};
use filmcraft_project::TrackItem;
use filmcraft_project::picture::{background_of, steady_of};
use serde_json::json;

use crate::FilmcraftApp;

/// The Steady submenu of a clip's menu.
pub(crate) fn steady_node(app: &FilmcraftApp, picked: &[&TrackItem]) -> Node {
    let now = picked.first().and_then(|it| steady_of(it)).map(|s| s.0 as usize);
    let rows = [("off", tl!("Off")), ("light", tl!("Light")), ("normal", tl!("Normal")), ("strong", tl!("Strong")), ("locked", tl!("Locked, as on a tripod"))];
    node(app, picked, tl!("Steady"), "steady", rows.iter().enumerate().map(|(i, (id, label))| (*id, *label, i.checked_sub(1) == now)).collect(), |id| {
        CommandRef::with_params("picture.steady", json!({"amount": id}))
    })
}

/// The Remove Background submenu.
pub(crate) fn background_node(app: &FilmcraftApp, picked: &[&TrackItem]) -> Node {
    let now = picked.first().and_then(|it| background_of(it)).map(|b| b.1 as usize);
    let rows = [("off", tl!("Off")), ("transparent", tl!("Transparent")), ("blur", tl!("Blurred Background")), ("color", tl!("Color"))];
    let rows = rows.iter().enumerate().map(|(i, (id, label))| (*id, *label, i.checked_sub(1) == now)).collect();
    node(app, picked, tl!("Remove Background"), "background", rows, |id| CommandRef::with_params("picture.background", json!({"show": id})))
}

fn node(app: &FilmcraftApp, picked: &[&TrackItem], label: &str, key: &str, rows: Vec<(&str, &str, bool)>, command: impl Fn(&str) -> CommandRef) -> Node {
    let enabled = picked.iter().any(|it| picture::takes(&app.session.project, it));
    let row =
        |(id, label, now): (&str, &str, bool)| Node::from(Item::new(command(id), label.to_string()).radio(now).key(format!("timeline.clipMenu.{key}.{id}")));
    Node::submenu(label.to_string(), rows.into_iter().map(row).collect()).keyed(format!("timeline.clipMenu.{key}")).enabled(enabled)
}

/// What there is to say about `item`'s Steady and Remove Background, above its effects.
pub(crate) fn notices(app: &mut FilmcraftApp, ui: &mut egui::Ui, item: &TrackItem) {
    let steady = picture::steady_state(&app.session, item);
    let background = picture::background_state(&app.session, item);
    let mut stop = None;
    let mut again = false;
    let mut say = |ui: &mut egui::Ui, key: &str, state: &Progress, ready: Option<String>, looking: &str| {
        let notice = match state {
            Progress::Ready => match ready {
                Some(text) => Notice::new(Tone::Neutral, text),
                None => return,
            },
            Progress::Looking(share, _) => Notice::new(Tone::Neutral, tlf!("{what} {percent}%", what = looking, percent = (share * 100.0).round() as i64))
                .content(Bar::new(*share as f32).automation_key(format!("{key}.progress")), |_| {})
                .action(NoticeAction::new(tl!("Stop")).part("stop")),
            Progress::Waiting => Notice::new(Tone::Neutral, tl!("The footage isn't looked through yet.")).action(NoticeAction::new(tl!("Start")).part("start")),
            Progress::Missing(_) => return,
        };
        let shown = notice.layout(NoticeLayout::Inline).automation_key(key.to_string()).show(ui);
        match (state, shown.action) {
            (Progress::Looking(_, job), Some(0)) => stop = Some(*job),
            (Progress::Waiting, Some(0)) => again = true,
            _ => {}
        }
    };
    if let Some((state, zoom)) = &steady {
        let ready = zoom.map(|z| match ((z - 1.0) * 100.0).ceil() as i64 {
            0 => tl!("Steady: the picture keeps its size.").to_string(),
            percent => tlf!("Steady: zoomed in by {percent}% to hide the moving edges.", percent),
        });
        say(ui, "picture.steady", state, ready, tl!("Steady: looking at how the camera moves…"));
    }
    if let Some(state) = &background {
        say(ui, "picture.background", state, None, tl!("Remove Background: finding the person…"));
    }
    if let Some(job) = stop {
        let _ = app.session.execute("jobs.cancel", json!({"job": job}));
    }
    if again {
        picture::look_again(&mut app.session);
    }
    match background {
        Some(Progress::Missing(Missing::Model)) => model_notice(app, ui),
        Some(Progress::Missing(Missing::Maker)) => {
            let text = tl!("This computer can't find that in a picture. Choose Person, or leave the background as it is.");
            Notice::new(Tone::Warn, text).layout(NoticeLayout::Inline).automation_key("picture.model").show(ui);
        }
        _ => {}
    }
    if matches!(steady, Some((Progress::Looking(..), _))) || matches!(background, Some(Progress::Looking(..))) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
}

/// Asks before what finds people is downloaded, and shows how far the download is.
fn model_notice(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let mb = crate::panels::settings::mb;
    let m = &PERSON_MODEL;
    if filmcraft_engine::transcript::downloading(m.id) {
        let job = app.session.jobs.iter().rev().find(|j| j.label.contains(m.name) && !j.progress.finished.load(Ordering::Relaxed));
        let (id, done) = job.map_or((None, 0), |j| (Some(j.id), j.progress.done.load(Ordering::Relaxed)));
        let share = done as f32 / m.size().max(1) as f32;
        let shown = Notice::new(Tone::Neutral, tlf!("Downloading: {done} of {total}", done = mb(done), total = mb(m.size())))
            .layout(NoticeLayout::Inline)
            .content(Bar::new(share.clamp(0.0, 1.0)).automation_key("picture.model.progress"), |_| {})
            .action(NoticeAction::new(tl!("Cancel")).part("cancel"))
            .automation_key("picture.model")
            .show(ui);
        if let (Some(0), Some(id)) = (shown.action, id) {
            let _ = app.session.execute("jobs.cancel", json!({"job": id}));
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        return;
    }
    let opened = std::cell::Cell::new(false);
    let link = Link::new(m.license).url(m.license_url).in_sentence(tl!("Licence: "), "").automation_key("picture.model.license");
    let mut lines = vec![tlf!("Source: {author} ({source})", author = m.author, source = m.source)];
    let failed = picture::download_error(&app.session);
    let (tone, message) = match &failed {
        Some(_) => (Tone::Bad, tl!("The download failed. Check your connection and try again.")),
        None => (Tone::Neutral, tl!("It works on this computer; your videos are not sent anywhere.")),
    };
    lines.extend(failed);
    let shown = Notice::new(tone, message)
        .layout(NoticeLayout::Inline)
        .title(tlf!("Download {model} ({size}) to remove backgrounds", model = m.name, size = mb(m.size())))
        .lines(lines)
        .content(link, |out| opened.set(out.clicked()))
        .action(NoticeAction::new(tl!("Download")).part("download"))
        .automation_key("picture.model")
        .show(ui);
    if opened.get() {
        crate::links::open(app, ui.ctx(), m.license_url);
    }
    if shown.action == Some(0) {
        if let Some(how) = crate::links::model_in_browser(app, ui.ctx(), m) {
            app.status(how);
        } else if let Err(e) = app.session.execute("picture.downloadModel", json!({"wait": false})) {
            app.ui.status = e.to_string();
        }
    }
}

/// Says on the Program monitor that a clip under the playhead is shown as it is for now.
pub(crate) fn overlay(app: &FilmcraftApp, painter: &egui::Painter, picture: egui::Rect) {
    let Some(seq) = app.session.active_sequence() else { return };
    let at = app.session.playhead();
    let shown = seq.video_tracks.iter().filter(|t| t.enabled).filter_map(|t| t.item_at(at)).filter(|i| i.enabled);
    let text = shown.into_iter().find_map(|it| {
        let looking = |p: &Progress| if let Progress::Looking(share, _) = p { Some((share * 100.0).round() as i64) } else { None };
        if let Some(percent) = picture::steady_state(&app.session, it).as_ref().and_then(|s| looking(&s.0)) {
            return Some(tlf!("Getting steady… {percent}%", percent));
        }
        match picture::background_state(&app.session, it)? {
            Progress::Missing(Missing::Model) => Some(tl!("Remove Background needs a download: see Effect Controls").to_string()),
            p => looking(&p).map(|percent| tlf!("Finding the person… {percent}%", percent)),
        }
    });
    let Some(text) = text else { return };
    let text = painter.layout_no_wrap(text, egui::FontId::proportional(12.0), egui::Color32::WHITE);
    let size = text.size() + egui::vec2(16.0, 8.0);
    let at = egui::Rect::from_min_size(egui::pos2(picture.center().x - size.x / 2.0, picture.min.y + 10.0), size);
    painter.rect_filled(at, 6.0, egui::Color32::from_black_alpha(170));
    painter.galley(at.min + egui::vec2(8.0, 4.0), text, egui::Color32::WHITE);
}
