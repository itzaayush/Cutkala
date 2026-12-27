//! What a camera says about itself in its files, and the LUT its clips get: read from messages
//! and MP4 files laid out as DJI's, remembered per camera, on the clips of the timeline.

use std::path::Path;

use filmcraft_media::DemoScene;
use filmcraft_project::{CAMERA_LUT, ClipId, ItemId, ParamValue};
use serde_json::json;

use super::{CAMERA, COLOUR_MODE, CameraInfo, dji_clip, field, read_from};
use crate::Session;
use crate::media_test_util::{make_movie, session_with, tmp_dir};

fn varint(mut v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
    out
}

fn bytes(field: u64, value: &[u8]) -> Vec<u8> {
    [varint(field << 3 | 2), varint(value.len() as u64), value.to_vec()].concat()
}

fn number(field: u64, value: u64) -> Vec<u8> {
    [varint(field << 3), varint(value)].concat()
}

/// The first sample of a DJI metadata track, with what else the camera writes before the fields
/// that matter. `mode` is the message that holds the colour mode, None when there is none.
fn dji_message(layout: &str, model: &str, mode: Option<&[u8]>) -> Vec<u8> {
    let header = [bytes(1, layout.as_bytes()), bytes(2, b"02.01.08"), number(9, 1_234_567), bytes(10, model.as_bytes())].concat();
    // a fixed 64-bit and a fixed 32-bit field are skipped on the way
    let clip = [vec![4 << 3 | 1, 1, 2, 3, 4, 5, 6, 7, 8], bytes(1, &header), vec![8 << 3 | 5, 1, 2, 3, 4]].concat();
    let stream = [bytes(1, &bytes(3, b"video")), bytes(3, &number(1, 3840)), mode.map(<[u8]>::to_vec).unwrap_or_default(), bytes(5, &number(1, 3))].concat();
    [bytes(1, &clip), bytes(2, &stream), bytes(3, &number(1, 1))].concat()
}

fn info(model: &str, colour_mode: Option<&'static str>) -> CameraInfo {
    CameraInfo { maker: Some("DJI".into()), model: Some(model.into()), colour_mode }
}

#[test]
fn a_dji_message_gives_the_model_and_the_colour_mode() {
    let mode = |v: u64| bytes(4, &number(1, v));
    let read = |layout: &str, mode: Option<&[u8]>| dji_clip(&dji_message(layout, "DJI OsmoAction6", mode)).unwrap();
    for (v, name) in [(19, "D-Log M"), (2, "D-Log"), (22, "D-Log2"), (9, "HLG"), (12, "Normal")] {
        assert_eq!(read("dvtm_ac206.proto", Some(&mode(v))), info("OsmoAction6", Some(name)), "{v}");
        assert_eq!(read("dvtm_oq101.proto", Some(&mode(v))).colour_mode, Some(name), "Osmo 360, {v}");
    }
    // normal colour is mode 0, which the message leaves out
    assert_eq!(read("dvtm_ac206.proto", Some(&bytes(4, &[]))).colour_mode, Some("Normal"));
    assert_eq!(read("dvtm_ac206.proto", None).colour_mode, None, "a file that does not say");
    // the Avata 360 keeps something else in field 4, and its colour mode one level deeper
    let deeper = [bytes(2, &mode(19)), bytes(4, &number(1, 2))].concat();
    assert_eq!(read("dvtm_wa530.proto", Some(&deeper)).colour_mode, Some("D-Log M"));
    assert_eq!(read("dvtm_unknown.proto", Some(&mode(19))), info("OsmoAction6", None), "a layout nobody has described is not guessed at");

    let whole = dji_message("dvtm_ac206.proto", "DJI OsmoAction6", Some(&mode(19)));
    for cut in 0..whole.len() {
        let _ = dji_clip(&whole[..cut]);
    }
    assert!(field(&[0xff; 12], &[1]).is_none(), "a number without an end");
}

fn mp4_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    [&u32::try_from(payload.len() + 8).unwrap().to_be_bytes()[..], kind, payload].concat()
}

/// `movie` with a DJI metadata track that holds `message` added to it, and `extra` at the end of
/// its `moov`. The old `moov` stays as free space, so the picture's samples stay where they are.
fn with_track(mut movie: Vec<u8>, message: Option<&[u8]>, extra: &[u8]) -> Vec<u8> {
    let (mut at, mut moov) = (0, None);
    while at < movie.len() {
        let size = u32::from_be_bytes(movie[at..at + 4].try_into().unwrap()) as usize;
        if &movie[at + 4..at + 8] == b"moov" {
            moov = Some(movie[at + 8..at + size].to_vec());
            movie[at + 4..at + 8].copy_from_slice(b"free");
        }
        at += size.max(8);
    }
    let mut moov = moov.expect("a movie has a moov");
    if let Some(message) = message {
        let offset = u32::try_from(movie.len() + 8).unwrap();
        movie.extend(mp4_box(b"mdat", message));
        let be = |v: &[u32]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        let size = u32::try_from(message.len()).unwrap();
        let mut tkhd = be(&[3, 0, 0, 90, 0, 1000]);
        tkhd.resize(84, 0);
        let entry = mp4_box(b"djmd", &[0, 0, 0, 0, 0, 0, 0, 1]);
        let table = [
            mp4_box(b"stsd", &[be(&[0, 1]), entry].concat()),
            mp4_box(b"stts", &be(&[0, 1, 1, 1000])),
            mp4_box(b"stsc", &be(&[0, 1, 1, 1, 1])),
            mp4_box(b"stsz", &be(&[0, 0, 1, size])),
            mp4_box(b"stco", &be(&[0, 1, offset])),
        ]
        .concat();
        let handler = [&be(&[0, 0])[..], b"meta", &[0; 12], b"DJI meta\0"].concat();
        let media = [
            mp4_box(b"mdhd", &be(&[0, 0, 0, 1000, 1000, 0x55c4_0000])),
            mp4_box(b"hdlr", &handler),
            mp4_box(b"minf", &[mp4_box(b"nmhd", &[0; 4]), mp4_box(b"stbl", &table)].concat()),
        ]
        .concat();
        moov.extend(mp4_box(b"trak", &[mp4_box(b"tkhd", &tkhd), mp4_box(b"mdia", &media)].concat()));
    }
    moov.extend(extra);
    movie.extend(mp4_box(b"moov", &moov));
    movie
}

/// A movie recorded in D-Log M by an Osmo Action 6.
fn dlogm_movie(path: &Path) {
    make_movie(path, DemoScene::OceanSunset, 64, 36, 12);
    let message = dji_message("dvtm_ac206.proto", "DJI OsmoAction6", Some(&bytes(4, &number(1, 19))));
    std::fs::write(path, with_track(std::fs::read(path).unwrap(), Some(&message), &[])).unwrap();
}

#[test]
fn a_movie_file_says_which_camera_made_it() {
    let root = tmp_dir("camera-read");
    let path = root.join("a.mov");
    dlogm_movie(&path);
    assert_eq!(read_from(&std::fs::read(&path).unwrap()), Some(info("OsmoAction6", Some("D-Log M"))));

    // a phone: `keys` and `ilst` in the movie's `meta`
    make_movie(&path, DemoScene::OceanSunset, 64, 36, 2);
    let plain = std::fs::read(&path).unwrap();
    assert_eq!(read_from(&plain), None, "a file that says nothing");
    let pairs = [("com.android.manufacturer", "vivo"), ("com.android.model", "V2413")];
    let keys: Vec<u8> = pairs.iter().flat_map(|(k, _)| mp4_box(b"mdta", k.as_bytes())).collect();
    let values: Vec<u8> = (1u32..)
        .zip(pairs)
        .flat_map(|(i, (_, v))| mp4_box(&i.to_be_bytes(), &mp4_box(b"data", &[&[0, 0, 0, 1, 0, 0, 0, 0], v.as_bytes()].concat())))
        .collect();
    let handler = [&[0; 8][..], b"mdta", &[0; 13]].concat();
    let meta = [mp4_box(b"hdlr", &handler), mp4_box(b"keys", &[&[0, 0, 0, 0, 0, 0, 0, 2][..], &keys].concat()), mp4_box(b"ilst", &values)].concat();
    let phone = read_from(&with_track(plain, None, &mp4_box(b"meta", &meta))).unwrap();
    assert_eq!(phone.name().as_deref(), Some("vivo V2413"));
    assert_eq!(phone.colour_mode, None);
    let _ = std::fs::remove_dir_all(&root);
}

/// Color Grading's Input LUT on a clip, None without Color Grading.
fn input_lut(s: &Session, clip: ClipId) -> Option<String> {
    let grade = s.active_sequence()?.find_item(clip)?.1.effects.iter().find(|e| e.effect == "lumetri")?;
    match &grade.param("input_lut")?.value {
        ParamValue::Text(t) => Some(t.clone()),
        _ => None,
    }
}

fn place(s: &mut Session, item: ItemId, seconds: f64) -> ClipId {
    let r = s.execute("timeline.place", json!({"item": item.0, "track": "V1", "seconds": seconds, "audio": false})).unwrap();
    ClipId(r["clips"][0].as_u64().unwrap())
}

#[test]
fn a_camera_is_asked_about_once_and_its_lut_comes_with_its_clips() {
    let root = tmp_dir("camera-lut");
    let (a, b, plain) = (root.join("DJI_0001.mov"), root.join("DJI_0002.mov"), root.join("other.mov"));
    dlogm_movie(&a);
    dlogm_movie(&b);
    make_movie(&plain, DemoScene::Forest, 64, 36, 12);
    let cube = root.join("DJI Osmo Action 6 D-Log M to Rec.709.cube");
    std::fs::write(&cube, "LUT_3D_SIZE 2\n0 0 0\n0 1 0\n1 0 0\n1 1 0\n0 0 1\n0 1 1\n1 0 1\n1 1 1\n").unwrap();

    let (mut s, items, _) = session_with(&[&a, &plain]);
    let meta = &s.project.item(items[0]).unwrap().metadata;
    assert_eq!((meta[CAMERA].as_str(), meta[COLOUR_MODE].as_str()), ("DJI OsmoAction6", "D-Log M"));
    assert!(s.project.item(items[1]).unwrap().metadata.is_empty(), "nothing is said about a file that says nothing");
    let r = s.execute("media.cameraInfo", json!({"item": items[0].0})).unwrap();
    assert_eq!(r, json!({"maker": "DJI", "model": "OsmoAction6", "colourMode": "D-Log M", "lut": null}));
    let asked = std::mem::take(&mut s.state.camera_questions);
    assert_eq!(asked.len(), 1);
    let question = json!({"camera": asked[0].camera, "colourMode": asked[0].colour_mode});

    // a clip that is on the timeline before the answer gets the LUT with it, in one undo step
    let before = place(&mut s, items[0], 10.0);
    assert_eq!(input_lut(&s, before), None);
    let with = |path: &str| {
        let mut p = question.clone();
        p["path"] = json!(path);
        p
    };
    assert!(s.execute("media.setCameraLut", with("/no/such.cube")).is_err());
    let r = s.execute("media.setCameraLut", with(&cube.to_string_lossy())).unwrap();
    let lut = input_lut(&s, before).expect("Color Grading with the LUT");
    assert!(lut.starts_with("lib:"), "{lut}");
    assert!(r["clips"].as_u64().unwrap() >= 1, "{r}");
    let after = place(&mut s, items[0], 20.0);
    assert_eq!(input_lut(&s, after).as_ref(), Some(&lut));
    let other = place(&mut s, items[1], 30.0);
    assert_eq!(input_lut(&s, other), None, "another camera's clip stays as it is");

    // the next import from that camera is not asked about; its clips have the LUT at once
    let r = s.execute("file.import", json!({"paths": [b.to_string_lossy()]})).unwrap();
    assert!(s.state.camera_questions.is_empty());
    let second = ItemId(r["items"][0].as_u64().unwrap());
    assert_eq!(s.project.item(second).unwrap().metadata[CAMERA_LUT], lut);
    let clip = place(&mut s, second, 40.0);
    assert_eq!(input_lut(&s, clip).as_ref(), Some(&lut));
    assert_eq!(s.project.luts.len(), 1, "the LUT is in the project once");
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.project.item(second).is_none(), "the import and what it added is one step");

    // leaving the footage flat takes the LUT off again, and is an answer too; with one camera in
    // the project, nothing has to be selected to say which
    s.execute("media.setCameraLut", json!({"path": ""})).unwrap();
    assert_eq!(input_lut(&s, after).as_deref(), Some(""));
    s.execute("file.import", json!({"paths": [b.to_string_lossy()]})).unwrap();
    assert!(s.state.camera_questions.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}
