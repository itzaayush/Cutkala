//! Cutkala's own file browser and message box, for systems without file dialogs that give paths
//! (Android). Big rows for fingers, newest files first, and shortcuts to the places clips come from.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use egui::{Align, Align2, Button, Context, Layout, RichText, ScrollArea, Sense, TextEdit, Ui, vec2};

/// The least height of anything a finger presses, in points (48 dp).
pub const ROW: f32 = 48.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    File,
    Files,
    Folder,
    Folders,
    Save,
}

/// What a dialog was asked for.
#[derive(Clone, Debug)]
pub struct Ask {
    pub pick: Pick,
    pub title: String,
    pub folder: Option<PathBuf>,
    pub file_name: String,
    /// The endings to show, without the dot and in lower case. Empty, or with a `*`: every file.
    pub endings: Vec<String>,
}

/// A shortcut at the side: the camera folder, a USB drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
struct Entry {
    name: String,
    path: PathBuf,
    folder: bool,
    size: u64,
    changed: Option<SystemTime>,
}

pub struct FileBrowser {
    ask: Ask,
    places: Vec<Place>,
    folder: PathBuf,
    entries: Vec<Entry>,
    /// Why the folder could not be read.
    trouble: Option<String>,
    chosen: Vec<PathBuf>,
    name: String,
    /// The name of an existing file the user is about to write over.
    replace: Option<PathBuf>,
}

/// Whether a file name has one of the endings.
fn fits(name: &str, endings: &[String]) -> bool {
    endings.is_empty()
        || endings.iter().any(|e| {
            e == "*" || name.len() > e.len() && name.is_char_boundary(name.len() - e.len()) && name[name.len() - e.len()..].eq_ignore_ascii_case(e) && name[..name.len() - e.len()].ends_with('.')
        })
}

fn size_text(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

impl FileBrowser {
    pub fn new(ask: Ask, places: Vec<Place>) -> Self {
        let start = ask.folder.clone().filter(|f| f.is_dir()).or_else(|| places.iter().map(|p| p.path.clone()).find(|p| p.is_dir()));
        let mut b = Self {
            folder: start.unwrap_or_else(|| PathBuf::from("/")),
            name: ask.file_name.clone(),
            ask,
            places,
            entries: Vec::new(),
            trouble: None,
            chosen: Vec::new(),
            replace: None,
        };
        b.read();
        b
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The names in view, in the order shown.
    pub fn names(&self) -> Vec<&str> {
        self.entries.iter().map(|e| e.name.as_str()).collect()
    }

    pub fn open(&mut self, folder: &Path) {
        self.folder = folder.to_path_buf();
        self.replace = None;
        self.read();
    }

    /// Read the folder: folders first by name, then files, the newest first.
    fn read(&mut self) {
        self.entries.clear();
        self.trouble = None;
        let list = match std::fs::read_dir(&self.folder) {
            Ok(l) => l,
            Err(e) => {
                self.trouble = Some(match e.kind() {
                    std::io::ErrorKind::PermissionDenied => "Cutkala may not look in this folder.".into(),
                    std::io::ErrorKind::NotFound => "This folder is gone. Was a drive unplugged?".into(),
                    _ => format!("This folder can't be read: {e}"),
                });
                return;
            }
        };
        let folders_only = matches!(self.ask.pick, Pick::Folder | Pick::Folders);
        for item in list.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let Ok(meta) = std::fs::metadata(item.path()) else { continue };
            if name.starts_with('.') || !meta.is_dir() && (folders_only || !fits(&name, &self.ask.endings)) {
                continue;
            }
            self.entries.push(Entry { name, path: item.path(), folder: meta.is_dir(), size: meta.len(), changed: meta.modified().ok() });
        }
        self.entries.sort_by(|a, b| match (a.folder, b.folder) {
            (true, true) => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            (false, false) => b.changed.cmp(&a.changed).then_with(|| a.name.cmp(&b.name)),
            _ => b.folder.cmp(&a.folder),
        });
    }

    fn press(&mut self, i: usize) -> Option<Vec<PathBuf>> {
        let e = self.entries.get(i)?.clone();
        if e.folder {
            self.open(&e.path);
            return None;
        }
        match self.ask.pick {
            Pick::File => return Some(vec![e.path]),
            Pick::Files => match self.chosen.iter().position(|c| *c == e.path) {
                Some(at) => {
                    self.chosen.remove(at);
                }
                None => self.chosen.push(e.path),
            },
            Pick::Save => self.name = e.name,
            Pick::Folder | Pick::Folders => {}
        }
        None
    }

    /// The file a Save writes: the typed name, with the asked ending when it has none of them.
    fn target(&self) -> Option<PathBuf> {
        let name = self.name.trim();
        if name.is_empty() || name.contains(['/', '\\', '\0']) || name == "." || name == ".." {
            return None;
        }
        let ending = self.ask.endings.first().filter(|e| *e != "*" && !fits(name, &self.ask.endings));
        Some(self.folder.join(ending.map_or_else(|| name.to_owned(), |e| format!("{name}.{e}"))))
    }

    fn confirm(&mut self) -> Option<Vec<PathBuf>> {
        match self.ask.pick {
            Pick::Folder | Pick::Folders => Some(vec![self.folder.clone()]),
            Pick::Files => (!self.chosen.is_empty()).then(|| self.chosen.clone()),
            Pick::File => None,
            Pick::Save => {
                let target = self.target()?;
                if target.exists() && self.replace.as_ref() != Some(&target) {
                    self.replace = Some(target);
                    return None;
                }
                Some(vec![target])
            }
        }
    }

    /// Draw it over everything. `Some(None)` is Cancel.
    pub fn show(&mut self, ctx: &Context) -> Option<Option<Vec<PathBuf>>> {
        let mut answer = None;
        let room = ctx.content_rect().shrink(8.0);
        let size = vec2(room.width().min(980.0), room.height().min(860.0));
        egui::Modal::new(egui::Id::new("cutkala-file-browser")).show(ctx, |ui| {
            ui.set_min_size(size - vec2(24.0, 24.0));
            ui.set_max_size(size - vec2(24.0, 24.0));
            self.top(ui, &mut answer);
            self.shortcuts(ui);
            ui.separator();
            let bottom = if self.ask.pick == Pick::Save || self.replace.is_some() { ROW * 2.0 + 20.0 } else { ROW + 12.0 };
            let height = (ui.available_height() - bottom).max(ROW * 2.0);
            self.list(ui, height, &mut answer);
            self.bottom(ui, &mut answer);
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::BrowserBack)) {
            return Some(None);
        }
        answer
    }

    fn top(&mut self, ui: &mut Ui, answer: &mut Option<Option<Vec<PathBuf>>>) {
        ui.horizontal(|ui| {
            ui.set_min_height(ROW);
            let up = self.folder.parent().map(Path::to_path_buf);
            if ui.add_enabled(up.is_some(), Button::new("Up").min_size(vec2(64.0, ROW))).clicked()
                && let Some(up) = up
            {
                self.open(&up);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(Button::new("Cancel").min_size(vec2(88.0, ROW))).clicked() {
                    *answer = Some(None);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&self.ask.title).strong().size(16.0));
                        ui.add(egui::Label::new(RichText::new(self.folder.to_string_lossy()).weak()).truncate());
                    });
                });
            });
        });
    }

    fn shortcuts(&mut self, ui: &mut Ui) {
        let mut go = None;
        ScrollArea::horizontal().id_salt("places").show(ui, |ui| {
            ui.horizontal(|ui| {
                for p in &self.places {
                    if ui.add(Button::selectable(self.folder == p.path, &p.name).min_size(vec2(72.0, ROW))).clicked() {
                        go = Some(p.path.clone());
                    }
                }
            });
        });
        if let Some(p) = go {
            self.open(&p);
        }
    }

    fn list(&mut self, ui: &mut Ui, height: f32, answer: &mut Option<Option<Vec<PathBuf>>>) {
        let mut pressed = None;
        ScrollArea::vertical().id_salt("files").max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show_rows(ui, ROW, self.entries.len().max(1), |ui, rows| {
            if self.entries.is_empty() {
                ui.label(self.trouble.as_deref().unwrap_or("Nothing here that fits."));
                return;
            }
            for i in rows {
                let Some(e) = self.entries.get(i) else { continue };
                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &e.name));
                let chosen = self.chosen.contains(&e.path) || self.ask.pick == Pick::Save && self.name == e.name;
                let look = ui.style().interact_selectable(&response, chosen);
                if chosen || response.hovered() {
                    ui.painter().rect_filled(rect, 6.0, look.weak_bg_fill);
                }
                let mid = rect.center().y;
                let detail = if e.folder { "›".to_owned() } else { size_text(e.size) };
                let right = ui.painter().text(egui::pos2(rect.right() - 12.0, mid), Align2::RIGHT_CENTER, detail, egui::FontId::proportional(13.0), ui.visuals().weak_text_color());
                let left = rect.left() + 12.0;
                let font = egui::FontId::proportional(15.0);
                let mut job = egui::text::LayoutJob::simple_singleline(e.name.clone(), font, look.text_color());
                job.wrap = egui::text::TextWrapping::truncate_at_width((right.left() - left - 12.0).max(24.0));
                let galley = ui.painter().layout_job(job);
                ui.painter().galley(egui::pos2(left, mid - galley.size().y / 2.0), galley, look.text_color());
                if response.clicked() {
                    pressed = Some(i);
                }
            }
        });
        if let Some(paths) = pressed.and_then(|i| self.press(i)) {
            *answer = Some(Some(paths));
        }
    }

    fn bottom(&mut self, ui: &mut Ui, answer: &mut Option<Option<Vec<PathBuf>>>) {
        ui.add_space(6.0);
        if let Some(target) = &self.replace {
            let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            ui.label(RichText::new(format!("“{name}” is already there. Press Replace to write over it.")).color(ui.visuals().warn_fg_color));
        }
        let (label, ready) = match self.ask.pick {
            Pick::File => return,
            Pick::Files if self.chosen.is_empty() => ("Open".to_owned(), false),
            Pick::Files => (format!("Open {}", self.chosen.len()), true),
            Pick::Folder | Pick::Folders => ("Use this folder".to_owned(), self.trouble.is_none()),
            Pick::Save if self.replace.is_some() => ("Replace".to_owned(), true),
            Pick::Save => ("Save".to_owned(), self.target().is_some()),
        };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add_enabled(ready, Button::new(RichText::new(label).strong()).min_size(vec2(128.0, ROW))).clicked()
                && let Some(paths) = self.confirm()
            {
                *answer = Some(Some(paths));
            }
            if self.ask.pick == Pick::Save {
                let field = TextEdit::singleline(&mut self.name).hint_text("Name").vertical_align(Align::Center);
                if ui.add_sized(vec2(ui.available_width(), ROW), field).changed() {
                    self.replace = None;
                }
            }
        });
    }
}

/// A message with up to three buttons. Returns the index of the one pressed.
pub fn message_box(ctx: &Context, title: &str, text: &str, buttons: &[&str]) -> Option<usize> {
    let mut pressed = None;
    egui::Modal::new(egui::Id::new("cutkala-message")).show(ctx, |ui| {
        ui.set_max_width((ctx.content_rect().width() - 48.0).min(460.0));
        ui.label(RichText::new(title).strong().size(17.0));
        ui.add_space(6.0);
        ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.5).show(ui, |ui| ui.label(text));
        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for (i, b) in buttons.iter().enumerate() {
                if ui.add(Button::new(*b).min_size(vec2(88.0, ROW))).clicked() {
                    pressed = Some(i);
                }
            }
        });
    });
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn ask(pick: Pick, endings: &[&str]) -> Ask {
        Ask { pick, title: "Test".into(), folder: None, file_name: String::new(), endings: endings.iter().map(|e| (*e).to_owned()).collect() }
    }

    fn camera() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (i, name) in ["old.mp4", "new.MP4", "note.txt", ".hidden.mp4"].iter().enumerate() {
            let f = std::fs::File::create(dir.path().join(name)).unwrap();
            f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 * (i as u64 + 1))).unwrap();
        }
        std::fs::create_dir(dir.path().join("Zoo")).unwrap();
        std::fs::create_dir(dir.path().join("album")).unwrap();
        dir
    }

    fn browser(dir: &Path, pick: Pick, endings: &[&str]) -> FileBrowser {
        FileBrowser::new(ask(pick, endings), vec![Place { name: "Camera".into(), path: dir.into() }])
    }

    #[test]
    fn folders_come_first_and_then_the_newest_clip_that_fits() {
        let dir = camera();
        assert_eq!(browser(dir.path(), Pick::Files, &["mp4", "mov"]).names(), ["album", "Zoo", "new.MP4", "old.mp4"]);
        assert_eq!(browser(dir.path(), Pick::Files, &["*"]).names(), ["album", "Zoo", "note.txt", "new.MP4", "old.mp4"]);
        assert_eq!(browser(dir.path(), Pick::Folder, &[]).names(), ["album", "Zoo"]);
    }

    #[test]
    fn several_clips_are_chosen_in_the_order_pressed() {
        let dir = camera();
        let mut b = browser(dir.path(), Pick::Files, &["mp4"]);
        assert!(b.confirm().is_none(), "nothing chosen yet");
        for i in [3, 2, 3] {
            assert!(b.press(i).is_none());
        }
        assert_eq!(b.confirm(), Some(vec![dir.path().join("new.MP4")]));
    }

    #[test]
    fn saving_adds_the_ending_and_asks_before_it_writes_over_a_file() {
        let dir = camera();
        let mut b = browser(dir.path(), Pick::Save, &["mp4"]);
        b.name = "trip".into();
        assert_eq!(b.confirm(), Some(vec![dir.path().join("trip.mp4")]));
        b.name = "old.mp4".into();
        assert_eq!(b.confirm(), None);
        assert_eq!(b.confirm(), Some(vec![dir.path().join("old.mp4")]));
        for bad in ["", "  ", "..", "a/b"] {
            b.name = bad.into();
            assert_eq!(b.confirm(), None, "{bad:?}");
        }
    }

    #[test]
    fn a_folder_that_went_away_says_so() {
        let dir = camera();
        let mut b = browser(dir.path(), Pick::Files, &[]);
        b.open(&dir.path().join("unplugged"));
        assert!(b.names().is_empty() && b.trouble.as_deref().is_some_and(|t| t.contains("gone")));
    }

    #[test]
    fn endings_count_only_after_a_dot() {
        let mp4 = ["mp4".to_owned()];
        assert!(fits("a.mp4", &mp4) && fits("a.MP4", &mp4) && !fits("mp4", &mp4) && !fits("amp4", &mp4) && !fits("é4", &mp4));
    }
}