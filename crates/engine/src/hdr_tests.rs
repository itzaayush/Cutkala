//! `sequence.hdr`, `sequence.hdrAdvice` and exports that follow the timeline.

use filmcraft_color::{Primaries, Transfer};
use filmcraft_media::DemoScene;
use serde_json::{Value, json};

use crate::Session;
use crate::media_test_util::{make_movie, session_with, tmp_dir};

fn advice(s: &mut Session) -> String {
    for _ in 0..400 {
        let r = s.execute("sequence.hdrAdvice", json!({})).unwrap();
        if r["advice"] != "looking" {
            return r["advice"].as_str().unwrap().to_owned();
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("still looking at the clips");
}

fn colour(s: &Session, item: &Value) -> (Transfer, Primaries) {
    let id = filmcraft_project::ItemId(item.as_u64().unwrap());
    let v = s.project.item(id).unwrap().as_media().unwrap().info.video.clone().unwrap();
    (v.color.transfer, v.color.primaries)
}

#[test]
fn an_hdr_timeline_exports_hdr_and_says_when_that_is_pointless() {
    let dir = tmp_dir("hdr-timeline");
    let clip = dir.join("sdr.mov");
    make_movie(&clip, DemoScene::OceanSunset, 320, 180, 12);
    let (mut s, _, seq) = session_with(&[&clip]);
    assert_eq!(advice(&mut s), "noHdrClips");
    let export = |s: &mut Session, name: &str, more: Value| {
        let path = dir.join(name).to_string_lossy().into_owned();
        let mut p = json!({"path": path, "format": "prores", "wait": true});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        s.execute("file.exportMedia", p).unwrap();
        let item = s.execute("file.import", json!({"paths": [path]})).unwrap()["items"][0].clone();
        (colour(s, &item), item)
    };
    let sdr = (Transfer::Bt709, Primaries::Bt709);
    let hlg = (Transfer::Hlg, Primaries::Bt2020);
    assert_eq!(export(&mut s, "standard.mov", json!({})).0, sdr);
    assert_eq!(export(&mut s, "asked.mov", json!({"hdr": "pq"})).0, (Transfer::Pq, Primaries::Bt2020), "HDR from a standard timeline");
    assert_eq!(s.execute("sequence.hdr", json!({"on": true})).unwrap()["hdr"], true);
    let (follows, item) = export(&mut s, "follows.mov", json!({}));
    assert_eq!(follows, hlg);
    assert_eq!(export(&mut s, "sdr.mov", json!({"hdr": "off"})).0, sdr, "standard colour can still be asked for");
    s.execute("sequence.hdr", json!({})).unwrap();
    assert!(!s.project.sequence(seq).unwrap().settings.hdr, "without `on` it changes over");

    // HDR by name only: a standard clip's white is as bright as it gets
    s.execute("file.newSequenceFromClip", json!({"items": [item]})).unwrap();
    assert_eq!(advice(&mut s), "notBright");
    std::fs::remove_dir_all(dir).unwrap();
}
