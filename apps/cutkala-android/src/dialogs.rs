//! Answers the app's file dialogs and message boxes with Cutkala's own.

use filmcraft_ui_egui::file_browser::{Ask, FileBrowser, Pick, Place, message_box};
use rfd::android::{self, FileRequest, MessageRequest, Request};
use rfd::{MessageButtons, MessageDialogResult};

enum Open {
    Files(Box<FileBrowser>, FileRequest),
    Message(MessageRequest),
}

#[derive(Default)]
pub struct Dialogs {
    open: Option<Open>,
    /// The file dialog opened before Android let the app see files.
    blind: bool,
}

/// The camera folder, DJI's downloads, Cutkala's own folders and the drives that are plugged in.
fn places() -> Vec<Place> {
    let main = "/storage/emulated/0";
    let mut list = vec![
        ("Camera".to_owned(), format!("{main}/DCIM/Camera")),
        ("DJI".to_owned(), format!("{main}/DCIM/DJI Album")),
        ("DJI Mimo".to_owned(), format!("{main}/DJI/dji.mimo")),
        ("Projects".to_owned(), format!("{main}/Documents/Cutkala")),
        ("Exports".to_owned(), format!("{main}/Movies/Cutkala")),
        ("Downloads".to_owned(), format!("{main}/Download")),
        ("Device".to_owned(), main.to_owned()),
    ];
    list.extend(crate::java::drives());
    list.into_iter().map(|(name, path)| Place { name, path: path.into() }).filter(|p| p.path.is_dir()).collect()
}

fn browser(r: &FileRequest) -> FileBrowser {
    let pick = match r.pick {
        android::Pick::File => Pick::File,
        android::Pick::Files => Pick::Files,
        android::Pick::Folder => Pick::Folder,
        android::Pick::Folders => Pick::Folders,
        android::Pick::Save => Pick::Save,
    };
    let places = places();
    // a new project or video goes where any file manager finds it
    let home = |name: &str| places.iter().find(|p| p.name == name).map(|p| p.path.clone());
    let video = r.filters.iter().any(|(_, e)| e.iter().any(|e| matches!(e.as_str(), "mp4" | "mov")));
    let folder = r.folder.clone().filter(|f| f.is_dir()).or_else(|| match pick {
        Pick::Save => home(if video { "Exports" } else { "Projects" }),
        _ => None,
    });
    let endings = r.filters.iter().flat_map(|(_, e)| e.iter().map(|e| e.trim_start_matches('.').to_lowercase())).collect();
    let title = r.title.clone().unwrap_or_else(|| if pick == Pick::Save { "Save" } else { "Open" }.into());
    FileBrowser::new(Ask { pick, title, folder, file_name: r.file_name.clone().unwrap_or_default(), endings }, places)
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
    pub fn show(&mut self, ctx: &egui::Context) {
        if self.open.is_none() {
            self.open = android::take_request().map(|r| match r {
                Request::File(f) => {
                    self.blind = !crate::java::file_access();
                    if self.blind {
                        crate::java::ask_file_access();
                    }
                    Open::Files(Box::new(browser(&f)), f)
                }
                Request::Message(m) => Open::Message(m),
            });
            if self.open.is_some() {
                ctx.request_repaint();
            }
        }
        if self.blind {
            if let Some(Open::Files(b, request)) = &mut self.open
                && crate::java::file_access()
            {
                **b = browser(request);
                self.blind = false;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        match self.open.take() {
            Some(Open::Files(mut b, request)) => match b.show(ctx) {
                Some(paths) => {
                    self.blind = false;
                    request.answer(paths);
                    ctx.request_repaint();
                }
                None => self.open = Some(Open::Files(b, request)),
            },
            Some(Open::Message(m)) => {
                let all = buttons(&m.buttons);
                let labels: Vec<&str> = all.iter().map(|(l, _)| l.as_str()).collect();
                match message_box(ctx, &m.title, &m.description, &labels).and_then(|i| all.get(i)) {
                    Some((_, result)) => {
                        m.answer(result.clone());
                        ctx.request_repaint();
                    }
                    None => self.open = Some(Open::Message(m)),
                }
            }
            None => {}
        }
    }
}