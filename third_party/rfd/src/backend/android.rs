//! Android's file picker belongs to the app's activity: the requests wait here for the app, which
//! opens it, and answers with the files behind the links it gives. Added for Cutkala; not part of upstream rfd.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use super::DialogFutureType;
use crate::message_dialog::{MessageButtons, MessageDialog, MessageDialogResult};
use crate::{oneshot, FileDialog, FileHandle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    File,
    Files,
    Folder,
    Folders,
    Save,
}

/// A file dialog the app has asked for. Dropping it unanswered cancels the dialog.
pub struct FileRequest {
    pub pick: Pick,
    pub title: Option<String>,
    pub folder: Option<PathBuf>,
    pub file_name: Option<String>,
    /// Name and extensions of each filter.
    pub filters: Vec<(String, Vec<String>)>,
    answer: oneshot::Sender<Option<Vec<PathBuf>>>,
}

impl FileRequest {
    /// The paths chosen, or `None` for Cancel.
    pub fn answer(self, paths: Option<Vec<PathBuf>>) {
        let _ = self.answer.send(paths.filter(|p| !p.is_empty()));
    }
}

/// A message box the app has asked for. Dropping it unanswered cancels it.
pub struct MessageRequest {
    pub title: String,
    pub description: String,
    pub buttons: MessageButtons,
    answer: oneshot::Sender<MessageDialogResult>,
}

impl MessageRequest {
    pub fn answer(self, result: MessageDialogResult) {
        let _ = self.answer.send(result);
    }
}

pub enum Request {
    File(FileRequest),
    Message(MessageRequest),
}

static WAITING: Mutex<VecDeque<Request>> = Mutex::new(VecDeque::new());

/// The oldest dialog nobody has shown yet.
pub fn take_request() -> Option<Request> {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner).pop_front()
}

fn ask(request: Request) {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner).push_back(request);
}

fn ask_files(dialog: FileDialog, pick: Pick) -> oneshot::Receiver<Option<Vec<PathBuf>>> {
    let (answer, wait) = oneshot::channel();
    ask(Request::File(FileRequest {
        pick,
        title: dialog.title,
        folder: dialog.starting_directory,
        file_name: dialog.file_name,
        filters: dialog.filters.into_iter().map(|f| (f.name, f.extensions)).collect(),
        answer,
    }));
    wait
}

fn one(dialog: FileDialog, pick: Pick) -> DialogFutureType<Option<FileHandle>> {
    let wait = ask_files(dialog, pick);
    Box::pin(async move { wait.await.ok().flatten()?.into_iter().next().map(FileHandle::from) })
}

fn many(dialog: FileDialog, pick: Pick) -> DialogFutureType<Option<Vec<FileHandle>>> {
    let wait = ask_files(dialog, pick);
    Box::pin(async move { Some(wait.await.ok().flatten()?.into_iter().map(FileHandle::from).collect()) })
}

impl super::AsyncFilePickerDialogImpl for FileDialog {
    fn pick_file_async(self) -> DialogFutureType<Option<FileHandle>> {
        one(self, Pick::File)
    }
    fn pick_files_async(self) -> DialogFutureType<Option<Vec<FileHandle>>> {
        many(self, Pick::Files)
    }
}

impl super::AsyncFolderPickerDialogImpl for FileDialog {
    fn pick_folder_async(self) -> DialogFutureType<Option<FileHandle>> {
        one(self, Pick::Folder)
    }
    fn pick_folders_async(self) -> DialogFutureType<Option<Vec<FileHandle>>> {
        many(self, Pick::Folders)
    }
}

impl super::AsyncFileSaveDialogImpl for FileDialog {
    fn save_file_async(self) -> DialogFutureType<Option<FileHandle>> {
        one(self, Pick::Save)
    }
}

impl super::AsyncMessageDialogImpl for MessageDialog {
    fn show_async(self) -> DialogFutureType<MessageDialogResult> {
        let (answer, wait) = oneshot::channel();
        ask(Request::Message(MessageRequest { title: self.title, description: self.description, buttons: self.buttons, answer }));
        Box::pin(async move { wait.await.unwrap_or(MessageDialogResult::Cancel) })
    }
}

// A dialog that blocks would stop the thread that has to draw it, so these answer Cancel at once.

impl super::FilePickerDialogImpl for FileDialog {
    fn pick_file(self) -> Option<PathBuf> {
        None
    }
    fn pick_files(self) -> Option<Vec<PathBuf>> {
        None
    }
}

impl super::FolderPickerDialogImpl for FileDialog {
    fn pick_folder(self) -> Option<PathBuf> {
        None
    }
    fn pick_folders(self) -> Option<Vec<PathBuf>> {
        None
    }
}

impl super::FileSaveDialogImpl for FileDialog {
    fn save_file(self) -> Option<PathBuf> {
        None
    }
}

impl super::MessageDialogImpl for MessageDialog {
    fn show(self) -> MessageDialogResult {
        log::error!("{}: {}", self.title, self.description);
        MessageDialogResult::Cancel
    }
}