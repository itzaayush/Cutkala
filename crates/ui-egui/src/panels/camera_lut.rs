//! Asks, once per camera, for the LUT its log footage needs (`filmcraft_engine::camera`).

use craft::host::PickRequest;
use craft::ui::contract::LeastWidth;
use craft::ui::dialog::{DialogResult, PromptChoice, StandardPrompt};
use filmcraft_engine::camera::Question;
use serde_json::json;

use super::lumetri::LUT_EXTENSIONS;
use crate::FilmcraftApp;

/// Open a question for each camera an import met without a LUT, and act on the answers.
pub(crate) fn poll(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let key = egui::Id::unique("cutkala.cameraLut");
    let mut open = ctx.data(|data| data.get_temp::<Vec<egui::Id>>(key)).unwrap_or_default();
    if open.is_empty() && app.session.state.camera_questions.is_empty() {
        return;
    }
    for question in std::mem::take(&mut app.session.state.camera_questions) {
        let recorded =
            tlf!("{camera} recorded this in {mode}, which looks flat until it gets a LUT.", camera = question.camera, mode = question.colour_mode);
        let prompt = StandardPrompt::custom(recorded)
            .title(tl!("Camera LUT"))
            .paragraph(tl!("Choose the LUT once, and every clip from this camera comes to the timeline with it. DJI offers it as a free download for each camera."))
            .button(PromptChoice::Proceed, tl!("Choose LUT…"))
            .button(PromptChoice::Alternate, tl!("Leave It Flat"))
            .automation_key("cameraLut")
            .box_width(LeastWidth::Points(446))
            .tag(question)
            .instance(egui::Id::unique(("cutkala.cameraLut", ctx.cumulative_pass_nr(), open.len())));
        open.push(super::dialogs::host(ctx).with(|host| host.open(prompt)));
    }
    let mut answers = Vec::new();
    open.retain(|id| {
        let answer = super::dialogs::host(ctx).with(|host| host.take_by_id::<StandardPrompt>(*id));
        let waiting = answer.is_none();
        answers.extend(answer);
        waiting
    });
    ctx.data_mut(|data| data.insert_temp(key, open));
    for answer in answers {
        // closing the question answers nothing: the next import from the camera asks again
        let DialogResult::Ok(mut answer) = answer else { continue };
        let choice = answer.choice;
        let Some(question) = answer.take_tag::<Question>() else { continue };
        match choice {
            PromptChoice::Proceed => {
                app.pick_ui(PickRequest::open("LUT").filter("LUT", &LUT_EXTENSIONS), move |app, picked| {
                    if let Some(path) = picked.first_path() {
                        set(app, &question, &path.to_string_lossy());
                    }
                });
            }
            PromptChoice::Alternate => set(app, &question, ""),
            _ => {}
        }
    }
}

fn set(app: &mut FilmcraftApp, question: &Question, path: &str) {
    let params = json!({"camera": question.camera, "colourMode": question.colour_mode, "path": path});
    if let Err(e) = app.session.execute("media.setCameraLut", params) {
        app.ui.status = e.to_string();
    }
}
