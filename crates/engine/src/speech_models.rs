//! FilmCraft's speech-model folder: what is on disk for a craft-asr catalogue model, removing it,
//! the licences the download notice discloses, and the download job's fetch with byte progress and
//! Cancel.
//!
//! The catalogue is craft-asr's ([`craft_asr::transcribe::models`]) and
//! [`filmcraft_speech::catalogue`]. The model folder is
//! FilmCraft's: `<data dir>/models/<id>/`, as [`crate::transcript::models_dir`] names it.

use std::path::Path;

pub use craft_asr::transcribe::models::ModelInfo;
use craft_asr::transcribe::models::model_dir;
use serde::Serialize;

/// Whether this build can bring a model in: over the network, or on Android from what the browser
/// downloaded.
pub const CAN_FETCH: bool = cfg!(any(feature = "speech-download", target_os = "android"));

/// One licence the download notice and `transcript.models` disclose for a model.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct LicenceLabel {
    /// What it covers: `"weights"` or `"files"`.
    pub covers: &'static str,
    /// The licence as the publisher names it.
    pub name: &'static str,
    /// Who states it.
    pub stated_by: &'static str,
    /// The terms.
    pub url: &'static str,
}

/// OpenAI states MIT for the Whisper code and weights; the safetensors files in OpenAI's Hugging
/// Face repositories, which the catalogue downloads, are labelled Apache-2.0. craft-asr's
/// [`ModelInfo::license`] says both in one line; the notice shows each with its terms.
static WHISPER_LICENCES: &[LicenceLabel] = &[
    LicenceLabel { covers: "weights", name: "MIT", stated_by: "OpenAI", url: "https://github.com/openai/whisper/blob/main/LICENSE" },
    LicenceLabel { covers: "files", name: "Apache-2.0", stated_by: "Hugging Face", url: "https://www.apache.org/licenses/LICENSE-2.0" },
];

/// The same weights in the smaller form the whisper.cpp project publishes them in.
static SMALL_FILES_LICENCES: &[LicenceLabel] = &[
    LicenceLabel { covers: "weights", name: "MIT", stated_by: "OpenAI", url: "https://github.com/openai/whisper/blob/main/LICENSE" },
    LicenceLabel { covers: "files", name: "MIT", stated_by: "whisper.cpp", url: "https://github.com/ggml-org/whisper.cpp/blob/master/LICENSE" },
];

static HINGLISH_LICENCES: &[LicenceLabel] =
    &[LicenceLabel { covers: "weights", name: "Apache-2.0", stated_by: "Oriserve", url: "https://www.apache.org/licenses/LICENSE-2.0" }];

/// The licences to disclose for catalogue model `m`: one of OpenAI's Whisper checkpoints, from
/// OpenAI's own repositories or in whisper.cpp's form, or the Hinglish one made from them.
pub fn licences(m: &ModelInfo) -> &'static [LicenceLabel] {
    match m.author {
        "OpenAI" if filmcraft_speech::catalogue::own(m.id).is_some() => SMALL_FILES_LICENCES,
        "OpenAI" => WHISPER_LICENCES,
        filmcraft_speech::catalogue::APEX_AUTHOR => HINGLISH_LICENCES,
        _ => &[],
    }
}

/// Where how fast each model listens on this computer is kept.
const PACE: &str = "pace.json";

fn paces() -> std::collections::BTreeMap<String, f64> {
    let file = crate::transcript::models_dir().map(|d| d.join(PACE));
    file.and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Seconds that `model` needs for a second of sound: as measured here, else a guess.
pub fn pace(model: &str) -> f64 {
    use filmcraft_speech::catalogue::FAST;
    static KNOWN: std::sync::Mutex<Option<std::collections::BTreeMap<String, f64>>> = std::sync::Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if known.is_none() || STALE.swap(false, std::sync::atomic::Ordering::Relaxed) {
        *known = Some(paces());
    }
    let guess = match (cfg!(target_os = "macos"), model == FAST) {
        (true, true) => 0.05,
        (true, false) => 0.12,
        (false, true) => 0.25,
        (false, false) => 0.8,
    };
    known.as_ref().and_then(|k| k.get(model)).copied().filter(|p| p.is_finite() && *p > 0.0).unwrap_or(guess)
}

static STALE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Remember that `model` took `seconds` for `sound` seconds of sound. A short piece says little.
pub(crate) fn keep_pace(model: &str, sound: f64, seconds: f64) {
    if sound < 10.0 || filmcraft_speech::catalogue::find(model).is_none() {
        return;
    }
    let Some(dir) = crate::transcript::models_dir() else { return };
    let mut all = paces();
    let now = seconds / sound;
    let kept = all.entry(model.to_string()).or_insert(now);
    *kept = (*kept + now) / 2.0;
    if let Ok(bytes) = serde_json::to_vec_pretty(&all)
        && std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(PACE), bytes)).is_ok()
    {
        STALE.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The hidden file craft-asr takes its install lock on, and the provenance sidecar it writes.
const LOCK: &str = ".craft-asr-install.lock";

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['/', '\\'])
        && !matches!(name, "." | "..")
        && Path::new(name).components().count() == 1
        && Path::new(name).file_name().is_some_and(|part| part == name)
}

/// A temporary file a download of `name` writes: `.<name>.<pid>.<n>.part`, as craft-asr names
/// them (one a stopped or crashed download can leave behind).
fn is_part_of(file: &str, name: &str) -> bool {
    file.strip_prefix('.').and_then(|f| f.strip_prefix(name)).and_then(|f| f.strip_prefix('.')).is_some_and(|f| f.ends_with(".part"))
}

/// The paths in `m`'s folder that are the model's own: its files, temporary files of their
/// downloads, craft-asr's provenance sidecar and its install lock. Nothing else in the folder.
fn own_paths(dir: &Path, m: &ModelInfo) -> std::io::Result<Vec<std::path::PathBuf>> {
    let names: Vec<&str> = m.files.iter().map(|f| f.name).filter(|n| valid_name(n)).collect();
    let mut out: Vec<std::path::PathBuf> = names.iter().map(|n| dir.join(n)).collect();
    out.push(dir.join(craft_asr::SIDECAR));
    out.push(dir.join(LOCK));
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries {
                let file = entry?.file_name();
                let file = file.to_string_lossy();
                if names.iter().any(|n| is_part_of(&file, n)) {
                    out.push(dir.join(&*file));
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    Ok(out)
}

/// `m`'s bytes on disk (files of the right size, not checksummed) and whether every file is there.
/// A symbolic link is not counted as downloaded, as [`remove`] sees it.
pub fn present(models_dir: &Path, m: &ModelInfo) -> (u64, bool) {
    let d = model_dir(models_dir, m);
    let sizes: Vec<Option<u64>> = m
        .files
        .iter()
        .map(|f| std::fs::symlink_metadata(d.join(f.name)).ok().filter(|md| md.is_file() && md.len() == f.size && valid_name(f.name)).map(|md| md.len()))
        .collect();
    (sizes.iter().flatten().sum(), sizes.iter().all(Option::is_some))
}

/// What [`remove`] would delete: the bytes of `m`'s own files on disk (any size, unchecked), and
/// whether there is anything at all, symbolic links included.
pub fn leftovers(models_dir: &Path, m: &ModelInfo) -> (u64, bool) {
    let d = model_dir(models_dir, m);
    let (mut bytes, mut any) = (0, false);
    for path in own_paths(&d, m).unwrap_or_default() {
        match std::fs::symlink_metadata(&path) {
            Ok(md) if md.is_file() => {
                bytes += md.len();
                any = true;
            }
            Ok(md) if md.file_type().is_symlink() => any = true,
            _ => {}
        }
    }
    (bytes, any)
}

/// Delete `m`'s own files (see [`leftovers`]), then its folder when nothing else is in it. Never
/// the folder as a whole; a symbolic link in a file's place is removed, never the file it points
/// to. Returns the bytes freed.
pub fn remove(models_dir: &Path, m: &ModelInfo) -> std::io::Result<u64> {
    let d = model_dir(models_dir, m);
    let mut freed = 0;
    for path in own_paths(&d, m)? {
        match std::fs::symlink_metadata(&path) {
            Ok(md) if md.is_file() => {
                std::fs::remove_file(&path)?;
                freed += md.len();
            }
            // the link goes; what it points to stays, so nothing is freed here
            Ok(md) if md.file_type().is_symlink() => std::fs::remove_file(&path)?,
            // a folder by that name is not ours to delete
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            // unreadable (no permission): say so rather than report the files removed
            Err(e) => return Err(e),
        }
    }
    // only succeeds when empty: anything the person put there stays
    let _ = std::fs::remove_dir(&d);
    Ok(freed)
}

/// Where Android's browsers put what they download.
#[cfg(target_os = "android")]
const DOWNLOADS: &str = "/storage/emulated/0/Download";

/// A file of the right size in `folder`, whatever the browser called it. Its checksum comes later.
#[cfg(any(target_os = "android", test))]
fn arrived_in(folder: &Path, size: u64) -> Vec<std::path::PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|e| e.path()).filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == size)).collect()
}

/// What the browser still has to download before [`fetch`] can bring `m` in. Always empty where the
/// app has the network itself: on Android it has no permission for it.
pub fn for_the_browser(m: &ModelInfo) -> Vec<&'static str> {
    #[cfg(target_os = "android")]
    if let Some(dir) = crate::transcript::models_dir().map(|d| model_dir(&d, m)) {
        let here = |f: &craft_asr::transcribe::models::ModelFile| std::fs::metadata(dir.join(f.name)).is_ok_and(|md| md.len() == f.size);
        return m.files.iter().filter(|f| !here(f) && arrived_in(Path::new(DOWNLOADS), f.size).is_empty()).map(|f| f.url).collect();
    }
    let _ = m;
    Vec::new()
}

/// Bring `m` in from the browser's downloads, each file once its SHA-256 is right.
#[cfg(target_os = "android")]
pub(crate) fn fetch(models_dir: &Path, m: &ModelInfo, prog: &filmcraft_export::Progress) -> std::result::Result<(), String> {
    use std::sync::atomic::Ordering;
    let dir = model_dir(models_dir, m);
    prog.total.store(m.size(), Ordering::Relaxed);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut done = 0;
    for file in m.files {
        bring(&dir.join(file.name), Path::new(DOWNLOADS), file.size, file.sha256)
            .map_err(|e| format!("{}: {e}. Download it in the browser again.", file.name))?;
        done += file.size;
        prog.done.store(done, Ordering::Relaxed);
        if prog.cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
    }
    Ok(())
}

/// Copy the file with this size and checksum from `folder` to `to`, unless it is there.
#[cfg(any(target_os = "android", test))]
fn bring(to: &Path, folder: &Path, size: u64, sum: &str) -> std::result::Result<(), String> {
    let right = |p: &Path| craft_asr::manifest::sha256_file(p).is_ok_and(|(n, s)| n == size && s.eq_ignore_ascii_case(sum));
    if right(to) {
        return Ok(());
    }
    let found = arrived_in(folder, size);
    let Some(from) = found.iter().find(|p| right(p)) else {
        return Err(if found.is_empty() { "it is not in the Download folder" } else { "it arrived damaged" }.into());
    };
    let part = to.with_extension("part");
    std::fs::copy(from, &part).and_then(|_| std::fs::rename(&part, to)).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })
}

/// Download catalogue model `m` into its folder, reporting bytes to `prog` as they arrive and stopping
/// when `prog.cancel` is set. The download job is the consent: the notice (or the agent) showed the
/// size, source and licences first.
///
/// A file arrives in a hidden file beside the model, which stays when the download stops, so the next
/// one continues there. It becomes the model's file once its size and SHA-256 are right. (craft-asr's
/// own download starts anew every time, and takes no file over 1 GB.)
#[cfg(all(feature = "speech-download", not(target_os = "android")))]
pub(crate) fn fetch(models_dir: &Path, m: &ModelInfo, prog: &filmcraft_export::Progress) -> std::result::Result<(), String> {
    use craft_asr::transcribe::SpeechError;
    use std::sync::atomic::Ordering;
    let failed = |e: &dyn std::fmt::Display| match prog.cancel.load(Ordering::Relaxed) {
        true => SpeechError::Cancelled.to_string(),
        false => SpeechError::Download(e.to_string()).to_string(),
    };
    let dir = model_dir(models_dir, m);
    std::fs::create_dir_all(&dir).map_err(|e| failed(&e))?;
    // one download into this folder at a time, also from another window of the app
    let lock = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(dir.join(LOCK)).map_err(|e| failed(&e))?;
    lock.try_lock().map_err(|_| failed(&"another download of this model is running"))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        // the certificates the computer trusts, as its browser does: also behind a company's proxy
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .timeout_connect(Some(std::time::Duration::from_secs(20)))
        .timeout_recv_response(Some(std::time::Duration::from_secs(60)))
        .timeout_per_read(Some(std::time::Duration::from_secs(60)))
        .build()
        .into();
    prog.total.store(m.size(), Ordering::Relaxed);
    let mut before = 0;
    for file in m.files {
        let whole = dir.join(file.name);
        let intact = |path: &Path| {
            std::fs::symlink_metadata(path).is_ok_and(|md| md.is_file() && md.len() == file.size)
                && sha256(path).is_ok_and(|sum| sum.eq_ignore_ascii_case(file.sha256))
        };
        if !intact(&whole) {
            *prog.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = format!("Downloading {}", file.name);
            let kept = dir.join(format!(".{}.kept.part", file.name));
            let mut open = |from: u64| -> std::io::Result<Part> {
                let mut request = agent.get(file.url);
                if from > 0 {
                    request = request.header("Range", format!("bytes={from}-"));
                }
                let response = request.call().map_err(std::io::Error::other)?;
                let partial = response.status().as_u16() == 206;
                Ok(Part { from: if partial { from } else { 0 }, body: Box::new(response.into_body().into_reader()) })
            };
            let mut arrived = |bytes: u64| {
                prog.done.store(before + bytes, Ordering::Relaxed);
                !prog.cancel.load(Ordering::Relaxed)
            };
            continue_file(&kept, file.size, &mut open, &mut arrived).map_err(|e| failed(&format!("{}: {e}", file.name)))?;
            if !intact(&kept) {
                let _ = std::fs::remove_file(&kept);
                return Err(failed(&format!("{} arrived damaged; try again", file.name)));
            }
            std::fs::rename(&kept, &whole).map_err(|e| failed(&e))?;
        }
        before += file.size;
        prog.done.store(before, Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(feature = "speech-download")]
fn sha256(path: &Path) -> std::io::Result<String> {
    craft_asr::manifest::sha256_file(path).map(|(_, sum)| sum)
}

/// The rest of a file as a server sends it, from byte `from` on.
#[cfg(any(feature = "speech-download", test))]
struct Part {
    from: u64,
    body: Box<dyn std::io::Read>,
}

/// Bring `kept` to `size` bytes with what `open` gives after those it has. A connection that breaks is
/// opened again a few times. `arrived` hears how many bytes there are and says whether to go on.
#[cfg(any(feature = "speech-download", test))]
fn continue_file(kept: &Path, size: u64, open: &mut dyn FnMut(u64) -> std::io::Result<Part>, arrived: &mut dyn FnMut(u64) -> bool) -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};
    let stopped = || std::io::Error::other("stopped");
    if std::fs::symlink_metadata(kept).is_ok_and(|m| !m.is_file() || m.len() > size) {
        std::fs::remove_file(kept)?;
    }
    let mut keep = std::fs::OpenOptions::new().create(true).append(true).open(kept)?;
    let mut have = keep.metadata()?.len();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut failures = 0;
    while have < size {
        if !arrived(have) {
            return Err(stopped());
        }
        let before = have;
        let broken = match open(have) {
            Err(e) => Some(e),
            Ok(mut part) => {
                // a server that sends everything again: pass over what is here
                let mut skip = have.saturating_sub(part.from);
                loop {
                    match part.body.read(&mut buffer) {
                        Ok(0) => break None,
                        Ok(n) => {
                            let old = skip.min(n as u64);
                            skip -= old;
                            let new = &buffer[old as usize..n];
                            if have + new.len() as u64 > size {
                                return Err(std::io::Error::other("the file is larger than it should be"));
                            }
                            keep.write_all(new)?;
                            have += new.len() as u64;
                            if !arrived(have) {
                                return Err(stopped());
                            }
                        }
                        Err(e) => break Some(e),
                    }
                }
            }
        };
        if have < size {
            failures = if have > before { 1 } else { failures + 1 };
            if failures > 3 {
                return Err(broken.unwrap_or_else(|| std::io::Error::other("the download ended early")));
            }
            std::thread::sleep(std::time::Duration::from_millis(if cfg!(test) { 1 } else { 1500 }));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_asr::transcribe::models::ModelFile;

    static FILES: &[ModelFile] = &[ModelFile { name: "tiny.bin", url: "https://example.invalid/tiny.bin", sha256: "", size: 3 }];

    fn model(id: &'static str) -> ModelInfo {
        ModelInfo {
            id,
            name: "test",
            multilingual: false,
            description: "",
            license: "",
            license_url: "",
            author: "",
            source: "",
            repo: "",
            revision: "",
            files: FILES,
        }
    }

    /// A download that was stopped goes on where it ended, and one that breaks is taken up again.
    #[test]
    fn a_model_comes_in_from_the_browsers_downloads_only_when_it_is_whole() {
        let dir = std::env::temp_dir().join(format!("cutkala-bring-{}", std::process::id()));
        let (downloads, to) = (dir.join("Download"), dir.join("tiny.bin"));
        std::fs::create_dir_all(&downloads).unwrap();
        // SHA-256 of "abc"
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(bring(&to, &downloads, 3, sum).unwrap_err().contains("not in the Download folder"));
        std::fs::write(downloads.join("tiny.bin"), "abd").unwrap();
        assert!(bring(&to, &downloads, 3, sum).unwrap_err().contains("damaged"));
        assert!(!to.exists());
        // the browser gave the second try another name
        std::fs::write(downloads.join("tiny (1).bin"), "abc").unwrap();
        bring(&to, &downloads, 3, sum).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"abc");
        std::fs::remove_dir_all(&downloads).unwrap();
        bring(&to, &downloads, 3, sum).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_stopped_download_continues() {
        let root = tempfile::tempdir().unwrap();
        let kept = root.path().join(".model.bin.kept.part");
        let whole: Vec<u8> = (0..1_000_000u32).map(|i| (i % 251) as u8).collect();
        let asked = std::cell::RefCell::new(Vec::new());
        // each connection brings 300 000 bytes and then breaks
        let mut open = |from: u64| {
            asked.borrow_mut().push(from);
            let end = whole.len().min(from as usize + 300_000);
            Ok(Part { from, body: Box::new(std::io::Cursor::new(whole[from as usize..end].to_vec())) })
        };
        let size = whole.len() as u64;
        assert!(continue_file(&kept, size, &mut open, &mut |have| have < 500_000).is_err());
        let had = std::fs::metadata(&kept).unwrap().len();
        assert!(had >= 500_000 && had < size);
        asked.borrow_mut().clear();
        continue_file(&kept, size, &mut open, &mut |_| true).unwrap();
        assert!(std::fs::read(&kept).unwrap() == whole, "the whole file, in order");
        assert_eq!(asked.borrow()[0], had, "only the rest was asked for");

        // a server that always sends everything
        std::fs::write(&kept, &whole[..1234]).unwrap();
        let mut open = |_| Ok(Part { from: 0, body: Box::new(std::io::Cursor::new(whole.clone())) });
        continue_file(&kept, size, &mut open, &mut |_| true).unwrap();
        assert!(std::fs::read(&kept).unwrap() == whole);
        assert!(continue_file(&root.path().join("small"), 10, &mut open, &mut |_| true).is_err(), "more than there should be");
        // one that is not there
        let mut gone = |_| Err(std::io::Error::other("404"));
        assert!(continue_file(&root.path().join("gone"), 10, &mut gone, &mut |_| true).is_err());
    }

    #[test]
    fn remove_deletes_only_the_models_own_files() {
        let model = model("remove-test");
        let root = tempfile::tempdir().unwrap();
        let directory = model_dir(root.path(), &model);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("tiny.bin"), b"abc").unwrap();
        std::fs::write(directory.join(".tiny.bin.123.0.part"), b"ab").unwrap();
        std::fs::write(directory.join(craft_asr::SIDECAR), b"{}").unwrap();
        std::fs::write(directory.join(LOCK), b"").unwrap();
        std::fs::write(directory.join("notes.txt"), b"mine").unwrap();
        std::fs::write(directory.join(".other.bin.1.0.part"), b"theirs").unwrap();
        assert_eq!(present(root.path(), &model), (3, true));
        assert_eq!(remove(root.path(), &model).unwrap(), 7);
        assert_eq!(present(root.path(), &model), (0, false));
        assert!(directory.join("notes.txt").exists(), "a file the person added stays, and so does its folder");
        assert!(directory.join(".other.bin.1.0.part").exists(), "a temporary file of another name is not this model's");
        std::fs::remove_file(directory.join("notes.txt")).unwrap();
        std::fs::remove_file(directory.join(".other.bin.1.0.part")).unwrap();
        assert_eq!(remove(root.path(), &model).unwrap(), 0);
        assert!(!directory.exists(), "an empty folder goes");
    }

    /// A download stopped part way leaves only a temporary file: nothing counts as downloaded, but
    /// there is something to remove, and Remove takes it.
    #[test]
    fn a_partial_download_is_left_over_until_removed() {
        let model = model("partial-test");
        let root = tempfile::tempdir().unwrap();
        let directory = model_dir(root.path(), &model);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(".tiny.bin.99.3.part"), b"ab").unwrap();
        assert_eq!(present(root.path(), &model), (0, false));
        let (bytes, any) = leftovers(root.path(), &model);
        assert!(any && bytes > 0, "the partial file is there to remove");
        assert_eq!(remove(root.path(), &model).unwrap(), bytes, "Remove frees what was left over");
        assert_eq!(leftovers(root.path(), &model), (0, false));
    }

    /// A model folder that can't be read: Remove reports it instead of claiming the files went.
    #[cfg(unix)]
    #[test]
    fn remove_reports_a_folder_it_cannot_read() {
        use std::os::unix::fs::PermissionsExt;
        let model = model("locked-test");
        let root = tempfile::tempdir().unwrap();
        let directory = model_dir(root.path(), &model);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("tiny.bin"), b"abc").unwrap();
        // a file of the person's own keeps the folder, so its permissions can be restored even
        // when root removes the model file anyway
        std::fs::write(directory.join("keep.txt"), b"mine").unwrap();
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o000)).unwrap();
        // root reads it anyway: then there is no failure to see
        let readable = std::fs::symlink_metadata(directory.join("tiny.bin")).is_ok();
        let r = remove(root.path(), &model);
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o755)).unwrap();
        if !readable {
            assert!(r.is_err(), "an unreadable folder is an error, not a success: {r:?}");
            assert!(directory.join("tiny.bin").exists(), "and the file is still there");
        }
    }

    /// A model file kept elsewhere through a symbolic link: Remove takes the link, never the file
    /// it points to, and a link does not count as downloaded.
    #[cfg(unix)]
    #[test]
    fn remove_takes_a_link_but_not_its_target() {
        let model = model("link-test");
        let root = tempfile::tempdir().unwrap();
        let elsewhere = root.path().join("elsewhere.bin");
        std::fs::write(&elsewhere, b"abc").unwrap();
        let directory = model_dir(root.path(), &model);
        std::fs::create_dir_all(&directory).unwrap();
        std::os::unix::fs::symlink(&elsewhere, directory.join("tiny.bin")).unwrap();
        assert!(!present(root.path(), &model).1);
        assert_eq!(remove(root.path(), &model).unwrap(), 0);
        assert!(std::fs::symlink_metadata(directory.join("tiny.bin")).is_err(), "the link went");
        assert!(elsewhere.exists(), "its target stayed");
    }
}
