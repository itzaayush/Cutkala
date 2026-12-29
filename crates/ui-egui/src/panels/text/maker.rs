//! The Captions tab's first page: captions made from speech. What they are written in, how careful,
//! what they look like and how many words each has; one button that makes them; and the captions
//! themselves, whose words can be corrected in place. Everything runs `captions.*` commands
//! (`filmcraft_engine::auto_captions`).
//!
//! Automation ids: `text.maker.language`, `.quality`, `.style`, `.words`, `.make`, `.remove`,
//! `text.making` (the notice while it runs; `.cancel`), `text.maker.<clip>.text` and `.goto`.

use craft::behavior::{IconId, keyed};
use craft::theme::Variant;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::choice::Segmented;
use craft::ui::contract::{
    Bind, CollectionEvent, Entry, Gap, LabelScheme, Pad, Politeness, Props as _, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
};
use craft::ui::display::{Progress, Shade, Text};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::list::{LeadColumn, List, ListRow, RowEvent};
use craft::ui::notices::{Notice, NoticeAction, NoticeLayout};
use craft::ui::pickers::Select;
use craft::ui::primitives::{IconSpec, SubmitKey};
use craft::ui::style::{SurfaceKind, TypeRole};
use craft::ui::text::{FieldLook, TextField};
use filmcraft_engine::auto_captions::{self as captions, Choices};
use filmcraft_time::format_time;
use serde_json::{Value, json};

use crate::FilmcraftApp;

/// The languages offered, by code. Whisper knows more; these are the ones it is good at and people
/// here ask for. Their names are English ones, which every interface font can draw.
fn languages() -> Vec<Entry<String>> {
    [
        ("auto", tl!("Automatic")),
        ("en", tl!("English")),
        ("hi", tl!("Hindi")),
        ("hi-Latn", tl!("Hinglish (Hindi in Latin letters)")),
        ("bn", tl!("Bengali")),
        ("gu", tl!("Gujarati")),
        ("kn", tl!("Kannada")),
        ("ml", tl!("Malayalam")),
        ("mr", tl!("Marathi")),
        ("pa", tl!("Punjabi")),
        ("ta", tl!("Tamil")),
        ("te", tl!("Telugu")),
        ("ur", tl!("Urdu")),
        ("ar", tl!("Arabic")),
        ("zh", tl!("Chinese")),
        ("nl", tl!("Dutch")),
        ("fr", tl!("French")),
        ("de", tl!("German")),
        ("id", tl!("Indonesian")),
        ("it", tl!("Italian")),
        ("ja", tl!("Japanese")),
        ("ko", tl!("Korean")),
        ("pt", tl!("Portuguese")),
        ("ru", tl!("Russian")),
        ("es", tl!("Spanish")),
        ("tr", tl!("Turkish")),
    ]
    .map(|(code, name)| Entry::new(code.to_string(), name.to_string()))
    .into()
}

/// A length of time as people say it.
pub(crate) fn about(seconds: f64) -> String {
    if seconds < 90.0 { tlf!("{n} s", n = (seconds.max(1.0)).round()) } else { tlf!("{n} min", n = (seconds / 60.0).ceil()) }
}

fn chosen(app: &mut FilmcraftApp) -> Choices {
    let session = &app.session;
    app.ui.caption_choices.get_or_insert_with(|| filmcraft_engine::text_studio::prefs(session).captions).clone()
}

/// The captions being made: how far, how long still, and Cancel.
fn making(app: &mut FilmcraftApp, ui: &mut egui::Ui, id: u64) {
    use std::sync::atomic::Ordering;
    let Some(job) = app.session.jobs.iter().find(|j| j.id == id) else { return };
    let fraction = job.progress.fraction().clamp(0.0, 1.0);
    let stopping = job.progress.cancel.load(Ordering::Relaxed);
    let listening = app.session.transcribe_jobs.iter().find(|j| j.job == id);
    let status = match (listening.map(|j| j.stage()), job.progress.eta()) {
        (Some(None), _) => tl!("Getting the speech model ready").to_string(),
        (Some(_), Some(left)) => tlf!("Listening: {percent}%, about {time} left", percent = (fraction * 100.0).round(), time = about(left.as_secs_f64())),
        (Some(_), None) => tlf!("Listening: {percent}%", percent = (fraction * 100.0).round()),
        (None, _) => tl!("Building the captions").to_string(),
    };
    let shown = Notice::new(Tone::Neutral, status)
        .layout(NoticeLayout::Inline)
        .title(tl!("Making captions…"))
        .announce(Politeness::Polite)
        .content(Progress::new(fraction).automation_key("text.making.progress"), |_| {})
        .action(NoticeAction::new(if stopping { tl!("Stopping…") } else { tl!("Cancel") }).enabled(!stopping).part("cancel"))
        .automation_key("text.making")
        .show(ui);
    if shown.action == Some(0) {
        super::run(app, ui, vec![("jobs.cancel".into(), json!({"job": id}))]);
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
}

/// The choices. What to run for what was changed.
fn form(app: &mut FilmcraftApp, ui: &mut egui::Ui, choices: &mut Choices, any: bool) -> Vec<(String, Value)> {
    let mut actions = Vec::new();
    let languages = languages();
    let qualities = [Entry::new("best".to_string(), tl!("Best").to_string()), Entry::new("fast".to_string(), tl!("Fast").to_string())];
    let counts: Vec<Entry<usize>> = [(1, tl!("1")), (2, tl!("2")), (3, tl!("3")), (4, tl!("4")), (0, tl!("Whole lines"))]
        .map(|(n, t)| Entry::new(n, t.to_string()))
        .into();
    let hinglish = choices.language == "hi-Latn";
    let mut look = choices.style.clone();
    FieldGroup::new(tl!("Captions from speech")).labels(LabelScheme::Inspector).show(ui, |ui, _| {
        let row = |ui: &mut egui::Ui, label: &str, body: &mut dyn FnMut(&mut egui::Ui)| {
            Field::new(label.to_string()).show(ui, |ui, _| body(ui));
        };
        row(ui, tl!("Language"), &mut |ui| {
            Select::new(tl!("Language"), Bind::bound(&mut choices.language), &languages)
                .sizing(Sizing::FillWidth)
                .automation_key("text.maker.language")
                .show(ui);
        });
        row(ui, tl!("Quality"), &mut |ui| {
            let strip = Segmented::new(tl!("Quality"), Bind::bound(&mut choices.quality), &qualities).enabled(!hinglish);
            crate::inspector::segmented(ui, strip.automation_key("text.maker.quality"));
        });
        row(ui, tl!("Words at a time"), &mut |ui| {
            let strip = Segmented::new(tl!("Words at a time"), Bind::bound(&mut choices.words), &counts);
            crate::inspector::segmented(ui, strip.automation_key("text.maker.words"));
        });
    });
    Text::new(tl!("Look")).shade(Shade::Muted).show(ui);
    if let Some(picked) = crate::panels::text_studio::caption_looks(app, ui, &look) {
        look = picked;
    }
    if look != choices.style {
        choices.style.clone_from(&look);
        // one click changes the captions that are there
        if any {
            actions.push(("captions.look".into(), json!({"style": look, "wait": false})));
        }
    }
    actions
}

/// What it will take, the button that starts it, and where it happens.
fn make_row(app: &mut FilmcraftApp, ui: &mut egui::Ui, choices: &Choices, any: bool) -> Vec<(String, Value)> {
    let mut actions = Vec::new();
    let about = captions::plan_for(&app.session, choices).map(|plan| {
        let mut parts = vec![plan.model.name.to_string()];
        if !plan.ready {
            parts.push(tlf!("{size} to download once", size = crate::panels::settings::mb(plan.model.size())));
        }
        if plan.sound > 0.5 {
            parts.push(tlf!("about {time} for this video", time = about(plan.takes)));
        }
        parts.join(" · ")
    });
    if let Some(about) = about {
        Text::new(about).role(TypeRole::Caption).shade(Shade::Muted).automation_key("text.maker.about").show(ui);
    }
    let mut make = false;
    Row::new().fill_width().show(ui, |ui, _| {
        let label = if any { tl!("Make Again") } else { tl!("Make Captions") };
        let button = Button::new(label).icon(IconSpec::svg(IconId::new("sparkles"))).automation_key("text.maker.make");
        make = if any { button } else { button.variant(Variant::PRIMARY) }.show(ui).clicked();
    });
    Text::new(tl!("Made on this computer. Your sound is never sent anywhere.")).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
    if make {
        let params = json!({"language": choices.language, "quality": choices.quality, "style": choices.style, "words": choices.words, "wait": false});
        actions.push(("captions.make".into(), params));
    }
    actions
}

/// The captions made, in order: a click on the time goes there, the words are corrected in place.
fn list(app: &FilmcraftApp, ui: &mut egui::Ui) -> Vec<(String, Value)> {
    let Some(seq) = app.session.active_sequence() else { return Vec::new() };
    let (rate, df, display) = (seq.settings.frame_rate, seq.settings.drop_frame, seq.settings.display);
    let rows: Vec<_> = captions::titles(&app.session).map(|(it, text)| (it.id, it.range(), text)).collect();
    let places: std::collections::HashMap<_, _> = rows.iter().enumerate().map(|(i, r)| (r.0, i)).collect();
    let playhead = app.session.playhead();
    let current = rows.iter().find(|(_, range, _)| range.contains(playhead)).map(|r| r.0);
    let source = keyed(&rows, |r| r.0);
    let actions = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(String, Value)>::new()));
    let mut shown = None;
    Stack::new().fill().surface(SurfaceKind::Sunken).pad(Pad::Control).show(ui, |ui, _| {
        let list = List::new(tl!("Captions from speech")).select(SelectMode::None).striped(true).current(current);
        shown = Some(list.show_items(ui, &source, &mut |id, cx| {
            let Some((_, range, text)) = places.get(id).and_then(|i| rows.get(*i)) else { return ListRow::new("") };
            let (clip, before) = (id.0, (*text).to_string());
            let field = TextField::new(tl!("Caption words"), Bind::given(before.clone()))
                .lines(1)
                .max_lines(4)
                .submits()
                .submit_key(SubmitKey::Enter)
                .look(FieldLook::Inline)
                .automation_key(format!("text.maker.{clip}.text"));
            let actions = actions.clone();
            ListRow::new(before.clone())
                .state(cx.row.clone())
                .automation_key(format!("text.maker.{clip}.row"))
                .lead_key(format!("text.maker.{clip}.goto"))
                .lead_column(LeadColumn::new("00:00:00:00").time(format_time(range.start, rate, df, display, 48_000)))
                .label_field(field, move |out| {
                    if let Some(text) = out.events.committed().filter(|text| **text != before) {
                        actions.borrow_mut().push(("captions.correct".into(), json!({"clip": clip, "text": text})));
                    }
                })
        }));
    });
    let mut out = actions.take();
    for event in shown.into_iter().flat_map(|s| s.events) {
        if let CollectionEvent::Item(id, RowEvent::LeadClicked { .. }) = event
            && let Some((_, range, _)) = places.get(&id).and_then(|i| rows.get(*i))
        {
            out.push(("playhead.set".into(), json!({"time": range.start.0})));
        }
    }
    out
}

/// The way to subtitles as a track of their own: the one there is, or for files people bring.
fn subtitles(app: &mut FilmcraftApp, ui: &mut egui::Ui, any: bool, actions: &mut Vec<(String, Value)>) {
    let tracks = app.session.active_sequence().is_some_and(|q| !q.caption_tracks.is_empty());
    if tracks || any {
        Row::new().fill_width().show(ui, |ui, _| {
            if any && Button::new(tl!("Remove All")).automation_key("text.maker.remove").show(ui).clicked() {
                actions.push(("captions.clear".into(), json!({})));
            }
            if tracks && Button::new(tl!("Show Subtitle Track")).automation_key("text.captions.showTrack").show(ui).clicked() {
                app.ui.caption_subtitles = Some(true);
            }
        });
    } else {
        Text::new(tl!("Or use subtitles as a separate track:")).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        Row::new().fill_width().show(ui, |ui, _| {
            if Button::new(tl!("Import Subtitle File…")).automation_key("text.captions.import").show(ui).clicked() {
                actions.push(("captions.import".into(), json!({})));
            }
            if Button::new(tl!("New Subtitle Track")).automation_key("text.captions.newTrack").show(ui).clicked() {
                actions.push(("captions.newTrack".into(), json!({})));
            }
        });
    }
}

/// The height of the button that makes captions with the lines around it.
const FOOT: f32 = 98.0;
/// The choices are unfolded although there are captions.
const AGAIN: &str = "captions:again";

pub(super) fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    let mut choices = chosen(app);
    let running = captions::running(&app.session);
    let asking = app.ui.speech_download.as_ref().is_some_and(|d| d.then_command == "captions.make");
    let any = captions::titles(&app.session).next().is_some();
    let mut actions = Vec::new();
    if running.is_none() && !asking && !any {
        // the button stays in sight however low the panel is
        let room = ui.available_rect_before_wrap();
        let foot = room.with_min_y((room.bottom() - FOOT).max(room.top()));
        Stack::new().pad(Pad::Regular).fill().scroll(Scroll::vertical()).show_at(ui, room.with_max_y(foot.top()), |ui, _| {
            Text::new(tl!("Captions from speech")).role(TypeRole::BodyStrong).show(ui);
            Text::new(tl!("Cutkala listens to your video and writes down what is said, word by word.")).shade(Shade::Muted).show(ui);
            actions.extend(form(app, ui, &mut choices, any));
            subtitles(app, ui, any, &mut actions);
        });
        Stack::new().pad(Pad::Regular).fill().show_at(ui, foot, |ui, _| actions.extend(make_row(app, ui, &choices, any)));
        app.ui.caption_choices = Some(choices);
        super::run(app, ui, actions);
        return;
    }
    Stack::new().fill().show(ui, |ui, _| {
        Stack::new().pad(Pad::Regular).fill_width().gap(Gap::Item).show(ui, |ui, _| {
            if let Some(id) = running {
                making(app, ui, id);
            } else if asking {
                crate::panels::speech_model::show(app, ui);
            } else {
                // what was made comes first; how it is made waits behind its title
                let mut open = app.ui.expanded_fx.iter().any(|k| k == AGAIN);
                let group = crate::inspector::Group {
                    title: tl!("Look, Language and Words").to_string(),
                    key: "text.maker.settings".into(),
                    open: &mut open,
                    switch: None,
                    changed: false,
                    reset: None,
                };
                crate::inspector::group(ui, group, |ui| {
                    actions.extend(form(app, ui, &mut choices, any));
                    actions.extend(make_row(app, ui, &choices, any));
                });
                app.ui.expanded_fx.retain(|k| k != AGAIN);
                if open {
                    app.ui.expanded_fx.push(AGAIN.to_owned());
                }
                subtitles(app, ui, any, &mut actions);
            }
        });
        if any {
            actions.extend(list(app, ui));
        }
    });
    app.ui.caption_choices = Some(choices);
    super::run(app, ui, actions);
}
