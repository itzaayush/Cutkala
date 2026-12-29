use super::*;
use filmcraft_color::Lut3d;

fn cube(f: impl Fn([f32; 3]) -> [f32; 3]) -> String {
    Lut::from_cube(Lut3d::from_fn(5, f)).to_cube()
}

fn session(dir: &Path) -> Session {
    let mut s = Session { prefs_path: Some(dir.join("preferences.json")), ..Session::default() };
    s.execute("file.openDemoProject", json!({})).unwrap();
    let clip = s.active_sequence().unwrap().video_tracks[0].item_at(s.playhead()).unwrap().id;
    s.state.selection = vec![clip];
    s
}

fn ids(s: &mut Session) -> Vec<String> {
    let list = s.execute("lutLibrary.list", json!({})).unwrap();
    list["luts"].as_array().unwrap().iter().map(|l| l["id"].as_str().unwrap().to_string()).collect()
}

#[test]
fn files_and_archives_import_and_bad_ones_are_skipped_with_their_reason() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    std::fs::write(at("Warm.cube"), cube(|c| [c[0], c[1], c[2] * 0.5])).unwrap();
    std::fs::write(at("bad.cube"), "LUT_3D_SIZE 2\n0 0 0\nred green blue\n").unwrap();
    let mut zip = craft_zip::Writer::new();
    for (name, text) in [
        ("Pack/Cold.cube", cube(|c| [c[0] * 0.5, c[1], c[2]])),
        // another table under a name that is taken
        ("Pack/Warm.cube", cube(|c| [c[0], c[1] * 0.9, c[2]])),
        ("aa/bb/escaped.cube", cube(|c| [c[1], c[0], c[2]])),
        ("Pack/broken.cube", "LUT_3D_SIZE 99999\n".to_string()),
        ("__MACOSX/Pack/._Cold.cube", "x".to_string()),
        ("Pack/readme.txt", "x".to_string()),
    ] {
        zip.add(name, text.as_bytes(), craft_zip::Compression::Deflated).unwrap();
    }
    // the writer refuses a path that leads out of the archive, so it is put into the bytes
    let mut bytes = zip.finish().unwrap();
    while let Some(at) = bytes.windows(6).position(|w| w == b"aa/bb/") {
        bytes[at..at + 6].copy_from_slice(b"../../");
    }
    std::fs::write(at("pack.zip"), bytes).unwrap();
    std::fs::write(at("not.zip"), "no archive").unwrap();

    let paths = [at("bad.cube"), at("Warm.cube"), at("pack.zip"), at("not.zip"), at("gone.cube")];
    let done = s.execute("lutLibrary.import", json!({"paths": paths})).unwrap();
    assert_eq!(done["added"], json!(["Warm.cube", "Cold.cube", "Warm (2).cube"]));
    let skipped: Vec<(&str, &str)> = done["skipped"].as_array().unwrap().iter().map(|e| (e["file"].as_str().unwrap(), e["reason"].as_str().unwrap())).collect();
    let files: Vec<&str> = skipped.iter().map(|e| e.0).collect();
    assert_eq!(files, ["bad.cube", "pack.zip ▸ escaped.cube", "pack.zip ▸ broken.cube", "not.zip", "gone.cube"]);
    assert!(skipped[0].1.starts_with("line 3"), "the reason has its line: {skipped:?}");
    assert!(!dir.path().parent().unwrap().join("escaped.cube").exists() && !dir.path().join("escaped.cube").exists());

    // the same table again is known, whatever its file is called
    std::fs::copy(at("Warm.cube"), at("copy.cube")).unwrap();
    let again = s.execute("lutLibrary.import", json!({"paths": [at("copy.cube")]})).unwrap();
    assert_eq!((&again["added"], &again["known"]), (&json!([]), &json!(["Warm.cube"])));

    s.execute("lutLibrary.setFavourite", json!({"id": "Warm.cube"})).unwrap();
    assert_eq!(ids(&mut s), ["Warm.cube", "Cold.cube", "Warm (2).cube"], "favourites first");
    // only the library's own files can be removed
    assert!(s.execute("lutLibrary.remove", json!({"id": "../preferences.json"})).is_err());
    s.execute("lutLibrary.remove", json!({"id": "Warm.cube"})).unwrap();
    assert_eq!(ids(&mut s), ["Cold.cube", "Warm (2).cube"]);
    assert!(favourites(&folder(&s).unwrap()).is_empty());
}

#[test]
fn a_library_lut_applies_in_one_step_and_leaves_with_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let library = folder(&s).unwrap();
    for (name, k) in [("A", 0.5), ("B", 0.7)] {
        let path = dir.path().join(format!("{name}.cube"));
        std::fs::write(&path, cube(|c| c.map(|v| v * k))).unwrap();
        assert_eq!(import(&library, &[path.to_string_lossy().into_owned()]).added.len(), 1);
    }
    let clip = s.state.selection[0];
    let look = |s: &Session, param: &str| {
        let q = s.active_sequence().unwrap();
        let grade = q.find_item(clip).unwrap().1.effects.iter().find(|e| e.effect == "lumetri").cloned();
        grade.map(|e| {
            filmcraft_render::luts::label(
                Some(&s.project),
                match &e.param(param).unwrap().value {
                    ParamValue::Text(t) => t,
                    v => panic!("{v:?}"),
                },
            )
        })
    };
    let undo = s.history.undo.len();
    s.execute("lutLibrary.apply", json!({"id": "A.cube"})).unwrap();
    assert_eq!((look(&s, "look_lut").as_deref(), s.history.undo.len()), (Some("A"), undo + 1));
    s.execute("lutLibrary.apply", json!({"id": "B.cube"})).unwrap();
    assert_eq!(s.project.luts.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["B"], "A is used by nothing");
    s.execute("lutLibrary.apply", json!({"id": "B.cube", "as": "input"})).unwrap();
    s.execute("lutLibrary.apply", json!({"id": ""})).unwrap();
    assert_eq!((look(&s, "look_lut").as_deref(), look(&s, "input_lut").as_deref()), (Some("None"), Some("B")));
    assert_eq!(s.project.luts.len(), 1, "the input LUT still uses it");
    for _ in 0..4 {
        s.execute("edit.undo", json!({})).unwrap();
    }
    assert_eq!((look(&s, "look_lut"), s.project.luts.len()), (None, 0));
}

/// The gallery's picture of a LUT is the clip as the program shows it with that LUT.
#[test]
fn a_preview_shows_the_clip_as_the_program_does() {
    use filmcraft_render::look_preview::LookBase;
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let clip = s.state.selection[0];
    let mean = |px: &[u8]| {
        let sum = px.as_chunks::<4>().0.iter().fold([0.0f64; 3], |m, p| [0, 1, 2].map(|i| m[i] + f64::from(p[i])));
        sum.map(|v| v / (px.len() / 4) as f64)
    };
    let lut = Lut::from_cube(Lut3d::from_fn(17, |c| [c[2], c[1] * 0.5, c[0]]));
    let path = dir.path().join("swap.cube");
    std::fs::write(&path, lut.to_cube()).unwrap();
    // an input LUT is part of the base; what comes after the look is not
    s.execute("lumetri.setInputLut", json!({"lut": "builtin:look-monochrome"})).unwrap();
    s.execute("lumetri.setSection", json!({"section": "vignette", "on": false})).unwrap();
    let base =
        LookBase::of(&s.project, s.state.active_sequence.unwrap(), clip, s.playhead(), 160, &s.media.provider(s.project.clone(), s.services.clone())).unwrap();
    let (w, h, px) = base.with_look(Some(lut.into()));
    assert!((120..=240).contains(&w.max(h)), "{w}x{h}");
    s.execute("lumetri.setLook", json!({"path": path.to_string_lossy()})).unwrap();
    // only this clip, where nothing covers it
    let seq = s.state.active_sequence.unwrap();
    s.edit("Alone", |project, _| {
        let q = project.sequence_mut(seq).unwrap();
        q.all_tracks_mut().flat_map(|t| &mut t.items).filter(|c| c.id != clip).for_each(|c| c.enabled = false);
        Ok(())
    })
    .unwrap();
    let program = s.render_program(0.125).unwrap().over_black_rgba8();
    let (a, b) = (mean(&px), mean(&program));
    assert!((0..3).all(|i| (a[i] - b[i]).abs() < 4.0) && a[1] < a[0], "{a:?} {b:?}");
}

#[test]
fn a_lut_is_counted_on_every_clip_that_uses_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    std::fs::write(at("Warm.cube"), cube(|c| [c[0], c[1], c[2] * 0.5])).unwrap();
    std::fs::write(at("Cold.cube"), cube(|c| [c[0] * 0.5, c[1], c[2]])).unwrap();
    s.execute("lutLibrary.import", json!({"paths": [at("Warm.cube"), at("Cold.cube")]})).unwrap();
    let entries = list(&folder(&s).unwrap());
    let uses = |s: &Session| entries.iter().map(|e| (e.name.as_str(), clips_using(&s.project, e))).collect::<Vec<_>>();
    assert_eq!(uses(&s), [("Cold", 0), ("Warm", 0)]);
    let clips: Vec<u64> = s.active_sequence().unwrap().video_tracks[0].items.iter().take(2).map(|i| i.id.0).collect();
    s.execute("lutLibrary.apply", json!({"id": "Warm.cube", "clip": clips[0]})).unwrap();
    s.execute("lutLibrary.apply", json!({"id": "Warm.cube", "clip": clips[1], "as": "input"})).unwrap();
    assert_eq!(uses(&s), [("Cold", 0), ("Warm", 2)]);
}
