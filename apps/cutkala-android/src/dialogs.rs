//! Answers the app's file dialogs and message boxes with Android's own (`Picker.kt`).
//!
//! They must be windows of their own. While a file dialog is open the app drops the input of its
//! window (`FilmcraftApp::dialog_holds_input`), so nothing drawn inside it could be pressed.

use rfd::android::{self, FileRequest, MessageRequest, Pick, Request};
use rfd::{MessageButtons, MessageDialogResult};

use crate::java;

enum Open {
    Files(FileRequest),
    Message(MessageRequest, Vec<MessageDialogResult>),
}

#[derive(Default)]
pub struct Dialogs {
    open: Option<Open>,
}

/// The endings to offer. Only the first filter counts: a second one is "All files", for systems that
/// let the user switch.
fn endings(r: &FileRequest) -> Vec<String> {
    let first = r.filters.first().map(|(_, e)| e.iter().map(|e| e.trim_start_matches('.').to_lowercase()).collect::<Vec<_>>()).unwrap_or_default();
    if first.iter().any(|e| e == "*") { Vec::new() } else { first }
}

fn ask(r: &FileRequest) -> bool {
    let kind = match r.pick {
        Pick::File => 0,
        Pick::Files => 1,
        Pick::Folder | Pick::Folders => 2,
        Pick::Save => 3,
    };
    let endings = endings(r);
    // Projects and videos have a folder of their own. For clips Android decides: the newest first, or the
    // folder the user was in last. The folder the app asks for is the last clip's, sorted by name.
    let folder = match (r.pick, endings.first().map(String::as_str)) {
        (Pick::Folder | Pick::Folders, _) => r.folder.as_ref().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
        (_, Some("cutkala")) => "/storage/emulated/0/Documents/Cutkala".to_owned(),
        (Pick::Save, _) => "/storage/emulated/0/Movies/Cutkala".to_owned(),
        _ => String::new(),
    };
    if folder.ends_with("/Cutkala")
        && let Err(e) = std::fs::create_dir_all(&folder)
    {
        log::info!("{folder}: {e}");
    }
    java::pick(kind, &folder, r.file_name.as_deref().unwrap_or_default(), &endings.join(","))
}

/// Labels and results of a message box's buttons, the main one first.
fn buttons(b: &MessageButtons) -> Vec<(String, MessageDialogResult)> {
    use MessageDialogResult as R;
    let own = |s: &String| (s.clone(), R::Custom(s.clone()));
    match b {
        MessageButtons::Ok => vec![("OK".into(), R::Ok)],
        MessageButtons::OkCancel => vec![("OK".into(), R::Ok), ("Cancel".into(), R::Cancel)],
        MessageButtons::YesNo => vec![("Yes".into(), R::Yes), ("No".into(), R::No)],
        MessageButtons::YesNoCancel => vec![("Yes".into(), R::Yes), ("No".into(), R::No), ("Cancel".into(), R::Cancel)],
        MessageButtons::OkCustom(a) => vec![own(a)],
        MessageButtons::OkCancelCustom(a, b) => vec![own(a), own(b)],
        MessageButtons::YesNoCancelCustom(a, b, c) => vec![own(a), own(b), own(c)],
    }
}

impl Dialogs {
    /// Show what the app has asked for, and pass on what was answered. A request that is dropped
    /// counts as cancelled.
    pub fn run(&mut self, ctx: &egui::Context) {
        match self.open.take() {
            None => {
                self.open = match android::take_request() {
                    Some(Request::File(f)) => ask(&f).then_some(Open::Files(f)),
                    Some(Request::Message(m)) => {
                        let (labels, results): (Vec<_>, Vec<_>) = buttons(&m.buttons).into_iter().unzip();
                        java::message(&m.title, &m.description, &labels.join("\n")).then_some(Open::Message(m, results))
                    }
                    None => return,
                };
            }
            Some(Open::Files(request)) => match java::take_picked() {
                Some(paths) => request.answer(Some(paths)),
                None => self.open = Some(Open::Files(request)),
            },
            Some(Open::Message(request, results)) => match java::take_answered() {
                Some(button) => {
                    if let Some(result) = usize::try_from(button).ok().and_then(|b| results.into_iter().nth(b)) {
                        request.answer(result);
                    }
                }
                None => self.open = Some(Open::Message(request, results)),
            },
        }
        if self.open.is_none() {
            ctx.request_repaint();
        }
    }
}
