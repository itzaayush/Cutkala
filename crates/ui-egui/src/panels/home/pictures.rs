//! The pictures of the recent projects: a frame of each, made once off the UI thread and kept in the data folder.
//!
//! One picture is made at a time. A file's name holds the project it is of, when that was saved, and what the page
//! writes under it, so nothing but the picture itself is read back.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use egui::{ColorImage, TextureHandle, TextureOptions, Vec2, vec2};
use filmcraft_engine::Services;
use filmcraft_engine::recent_projects::{RecentProject, picture};

/// The longer side of a picture, in pixels.
const SIDE: u32 = 720;
/// Pictures kept in the folder; the oldest go first.
const KEPT: usize = 60;
const FOLDER: &str = "Project Pictures";

/// A project's picture and what is known from it.
#[derive(Clone)]
pub(super) struct Poster {
    /// `None` for a project with nothing to show.
    pub texture: Option<(TextureHandle, Vec2)>,
    pub seconds: f64,
    /// The size of its sequence.
    pub size: (u32, u32),
}

#[derive(Default)]
struct Shelf {
    held: HashMap<String, (Option<u64>, Poster)>,
    /// Projects no picture can be made of, as they were saved.
    without: HashSet<(String, Option<u64>)>,
    busy: bool,
}

/// The pictures of `rows` that are there. A missing one is made in the background, unless `busy`: then something needs
/// the machine more.
pub(super) fn posters(ctx: &egui::Context, rows: &[RecentProject], data: Option<&Path>, services: &Arc<dyn Services>, busy: bool) -> HashMap<String, Poster> {
    let shelf = ctx.data_mut(|d| d.get_temp_mut_or_default::<Arc<Mutex<Shelf>>>(egui::Id::unique("cutkala.home.pictures")).clone());
    let mut held = shelf.lock().unwrap_or_else(PoisonError::into_inner);
    let wanted = rows
        .iter()
        .filter(|row| row.exists == Some(true))
        .find(|row| held.held.get(&row.path).is_none_or(|(at, _)| *at != row.modified) && !held.without.contains(&(row.path.clone(), row.modified)));
    if let Some(row) = wanted
        && !held.busy
        && !busy
        && !cfg!(target_arch = "wasm32")
    {
        let (path, modified) = (row.path.clone(), row.modified);
        let (folder, services, shared, ctx) = (data.map(|d| d.join(FOLDER)), services.clone(), shelf.clone(), ctx.clone());
        let work = move || {
            let made = load(folder.as_deref(), &path, modified).or_else(|| make(folder.as_deref(), &path, modified, services));
            let poster = made.map(|(image, seconds, size)| Poster {
                texture: image.map(|image| {
                    let points = vec2(image.size[0] as f32, image.size[1] as f32);
                    (ctx.load_texture("project-picture", image, TextureOptions::LINEAR), points)
                }),
                seconds,
                size,
            });
            let mut shelf = shared.lock().unwrap_or_else(PoisonError::into_inner);
            shelf.busy = false;
            match poster {
                Some(poster) => drop(shelf.held.insert(path, (modified, poster))),
                None => drop(shelf.without.insert((path, modified))),
            }
            drop(shelf);
            ctx.request_repaint();
        };
        held.busy = std::thread::Builder::new().name("cutkala-project-picture".into()).spawn(work).is_ok();
    }
    let paths: HashSet<&str> = rows.iter().map(|row| row.path.as_str()).collect();
    held.held.retain(|path, _| paths.contains(path.as_str()));
    held.held.iter().map(|(path, (_, poster))| (path.clone(), poster.clone())).collect()
}

type Made = (Option<ColorImage>, f64, (u32, u32));

/// Where the picture of the project at `path` is kept: the name all its pictures begin with.
fn stem(path: &str) -> String {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn files(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder).map(|all| all.flatten().map(|entry| entry.path()).collect()).unwrap_or_default()
}

/// The kept picture of `path` as saved at `modified`: `<project>-<modified>-<milliseconds>-<width>x<height>.png`.
fn load(folder: Option<&Path>, path: &str, modified: Option<u64>) -> Option<Made> {
    let begin = format!("{}-{}-", stem(path), modified?);
    let (file, rest) = files(folder?).into_iter().find_map(|file| {
        let rest = file.file_stem()?.to_str()?.strip_prefix(&begin)?.to_owned();
        Some((file, rest))
    })?;
    let (millis, size) = rest.split_once('-')?;
    let (w, h) = size.split_once('x')?;
    let image = image::load_from_memory_with_format(&std::fs::read(file).ok()?, image::ImageFormat::Png).ok()?.into_rgba8();
    let image = ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], image.as_raw());
    Some((Some(image), millis.parse::<f64>().ok()? / 1000.0, (w.parse().ok()?, h.parse().ok()?)))
}

fn make(folder: Option<&Path>, path: &str, modified: Option<u64>, services: Arc<dyn Services>) -> Option<Made> {
    let made = picture(path, services, SIDE)?;
    let image = ColorImage::from_rgba_unmultiplied([made.width, made.height], &made.pixels);
    if let (Some(folder), Some(modified)) = (folder, modified) {
        let name = format!("{}-{modified}-{}-{}x{}.png", stem(path), (made.seconds * 1000.0).round() as u64, made.size.0, made.size.1);
        if let Err(e) = keep(folder, &stem(path), &name, &made.pixels, (made.width, made.height)) {
            log::warn!("the picture of a project was not kept: {e}");
        }
    }
    Some((Some(image), made.seconds, made.size))
}

/// Writes a picture in the place of the project's earlier ones, and lets the oldest of too many go.
fn keep(folder: &Path, stem: &str, name: &str, pixels: &[u8], (w, h): (usize, usize)) -> Result<(), String> {
    let png = filmcraft_export::encode_png(pixels.to_vec(), w as u32, h as u32).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let mut others: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for file in files(folder) {
        if file.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(stem)) {
            let _ = std::fs::remove_file(file);
        } else if let Ok(at) = file.metadata().and_then(|m| m.modified()) {
            others.push((at, file));
        }
    }
    others.sort();
    let extra = (others.len() + 1).saturating_sub(KEPT);
    for (_, file) in others.into_iter().take(extra) {
        let _ = std::fs::remove_file(file);
    }
    std::fs::write(folder.join(name), png).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_picture_is_read_back_until_the_project_is_saved_again() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join(FOLDER);
        let write = |modified: u64| {
            let name = format!("{}-{modified}-61500-1080x1920.png", stem("/a.cutkala"));
            keep(&folder, &stem("/a.cutkala"), &name, &[200, 10, 10, 255, 0, 0, 0, 255], (1, 2)).unwrap();
        };
        write(5);
        let (image, seconds, size) = load(Some(&folder), "/a.cutkala", Some(5)).expect("kept");
        assert_eq!((image.unwrap().size, seconds, size), ([1, 2], 61.5, (1080, 1920)));
        assert!(load(Some(&folder), "/a.cutkala", Some(6)).is_none(), "saved again since");
        assert!(load(Some(&folder), "/b.cutkala", Some(5)).is_none(), "another project");
        write(6);
        assert_eq!(files(&folder).len(), 1, "one picture to a project");
    }
}
