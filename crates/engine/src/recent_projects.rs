//! The recent projects with their details, as the Home page lists them.
//!
//! | Id | What |
//! |---|---|
//! | `file.recentProjects` | the recent projects, newest first: name, type, folder, size and date modified |
//!
//! The list is `GeneralPrefs::recent_projects` (File ▸ Open Recent); each file's size and date come
//! from the host ([`Services::file_entry`]), so a host that cannot tell leaves them unknown.

use serde::Serialize;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always};
use crate::{Result, Services, Session};

/// One recent project and what the host knows of its file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentProject {
    /// The file's full path, as File ▸ Open Recent keeps it.
    pub path: String,
    /// The file name.
    pub name: String,
    /// The folder the file is in.
    pub folder: String,
    /// The file name's extension, lower case (`fcproj`); empty when it has none.
    pub extension: String,
    /// The file is there: `Some(false)` when the host found nothing at the path, `None` when it
    /// cannot tell.
    pub exists: Option<bool>,
    /// Size in bytes.
    pub size: Option<u64>,
    /// Modification time, in seconds since the Unix epoch.
    pub modified: Option<u64>,
}

/// The recent projects, newest first, each with what `services` can tell of its file.
pub fn recent_projects(paths: &[String], services: &dyn Services) -> Vec<RecentProject> {
    paths
        .iter()
        .map(|path| {
            let p = std::path::Path::new(path);
            let name = p.file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
            let folder = p.parent().map(|f| f.display().to_string()).unwrap_or_default();
            let extension = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let mut project = RecentProject { path: path.clone(), name, folder, extension, ..Default::default() };
            match services.file_entry(path) {
                Some(Ok(entry)) if !entry.is_dir => {
                    project.exists = Some(true);
                    project.size = entry.size;
                    project.modified = entry.modified;
                }
                // a folder where the project was is not the project
                Some(Ok(_)) => project.exists = Some(false),
                Some(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => project.exists = Some(false),
                Some(Err(_)) | None => {}
            }
            project
        })
        .collect()
}

/// A picture of a project, for a list of projects.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectPicture {
    pub width: usize,
    pub height: usize,
    /// RGBA, 8 bits each.
    pub pixels: Vec<u8>,
    /// How long its sequence is.
    pub seconds: f64,
    /// The sequence's own size.
    pub size: (u32, u32),
}

/// A frame of the project at `path`, at most `side` pixels on its longer side: where it was left, or further on where
/// that frame is black. The project is read into a session of its own that writes nothing.
pub fn picture(path: &str, services: std::sync::Arc<dyn Services>, side: u32) -> Option<ProjectPicture> {
    let loaded = crate::project_import::read(&*services, path).ok()?;
    let mut s = Session::new(services);
    let mut project = loaded.project;
    crate::doc_path::absolutize(&mut project, Some(path), crate::doc_path::FindMedia::of(&s));
    s.media.add_stored(&project, Some(path));
    let first = project.sequences().next().map(|item| item.id);
    s.project = std::sync::Arc::new(project);
    s.state.active_sequence = first;
    s.state.open_sequences = first.into_iter().collect();
    if let Some(view) = loaded.view {
        s.restore_project_view(view);
    }
    let sequence = s.active_sequence()?;
    let (settings, length) = (&sequence.settings, sequence.duration());
    let (size, seconds) = ((settings.width, settings.height), length.seconds());
    let scale = (side.max(1) as f32 / settings.width.max(settings.height).max(1) as f32).min(1.0);
    let moment = |share: f64| filmcraft_time::Tick::from_seconds_f64(seconds * share);
    let left = s.playhead();
    let left = if left > filmcraft_time::Tick::ZERO && left < length { left } else { moment(0.2) };
    let mut best: Option<(u64, ProjectPicture)> = None;
    for at in [left, moment(0.4), moment(0.65)] {
        let image = s.render_program_at(scale, at)?;
        let pixels = image.over_black_rgba8();
        let light = pixels.chunks_exact(4).map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum::<u64>() / (pixels.len() as u64 / 4).max(1);
        if best.as_ref().is_none_or(|(most, _)| light > *most) {
            best = Some((light, ProjectPicture { width: image.w, height: image.h, pixels, seconds, size }));
        }
        if light > 40 || seconds <= 0.0 {
            break;
        }
    }
    best.map(|(_, picture)| picture)
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({"projects": recent_projects(&s.prefs.general.recent_projects, &*s.services)}))
}

pub(crate) fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "file.recentProjects",
        label: "Recent Projects",
        menu: &[],
        shortcut: None,
        params: "{}",
        enabled: always,
        run: list,
        journal: false,
        named: crate::commands::NamedKeys::NONE,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_browser::DirEntry;

    /// A host that knows two files: a project and a folder.
    struct Files;
    impl Services for Files {
        fn read_file(&self, path: &str) -> std::io::Result<Vec<u8>> {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, path.to_string()))
        }
        fn write_file(&self, _: &str, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
        fn file_entry(&self, path: &str) -> Option<std::io::Result<DirEntry>> {
            Some(match path {
                "/work/cut.cutkala" => Ok(DirEntry { name: "cut.cutkala".into(), is_dir: false, size: Some(2048), modified: Some(1_700_000_000) }),
                "/work/folder.cutkala" => Ok(DirEntry { name: "folder.cutkala".into(), is_dir: true, size: None, modified: Some(1) }),
                _ => Err(std::io::ErrorKind::NotFound.into()),
            })
        }
    }

    #[test]
    fn recent_projects_carry_what_the_host_knows_of_each_file() {
        let paths = ["/work/cut.cutkala", "/gone/old.CUTKALA", "/work/folder.cutkala"].map(String::from);
        let rows = recent_projects(&paths, &Files);
        assert_eq!(rows.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(), paths, "in the list's order");
        assert_eq!((rows[0].exists, rows[0].size, rows[0].modified), (Some(true), Some(2048), Some(1_700_000_000)));
        assert_eq!((rows[0].name.as_str(), rows[0].folder.as_str()), ("cut.cutkala", "/work"));
        assert_eq!((rows[1].exists, rows[1].size, rows[1].extension.as_str()), (Some(false), None, "cutkala"), "a missing file is marked, its type still read");
        assert_eq!((rows[2].exists, rows[2].modified), (Some(false), None), "a folder at the path is not the project");
    }

    /// A host that cannot look at a file's details (the default).
    struct Blind;
    impl Services for Blind {
        fn read_file(&self, path: &str) -> std::io::Result<Vec<u8>> {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, path.to_string()))
        }
        fn write_file(&self, _: &str, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_saved_project_has_a_picture_of_its_own_shape() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("demo.cutkala").to_string_lossy().into_owned();
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        s.execute("file.saveAs", json!({"path": path})).unwrap();
        let picture = picture(&path, s.services.clone(), 160).expect("the demo renders");
        assert_eq!((picture.width.max(picture.height), picture.pixels.len()), (160, picture.width * picture.height * 4));
        assert!(picture.seconds > 1.0 && picture.pixels.iter().any(|p| *p != picture.pixels[0]));
        assert!(super::picture("/gone.cutkala", s.services.clone(), 160).is_none());
    }

    #[test]
    fn a_host_that_cannot_tell_leaves_the_details_unknown() {
        let rows = recent_projects(&["/work/cut.cutkala".into()], &Blind);
        assert_eq!((rows[0].exists, rows[0].size, rows[0].modified), (None, None, None));
    }
}
