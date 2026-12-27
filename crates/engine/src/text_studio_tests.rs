use super::*;
use filmcraft_project::text_theme::contrast;
use filmcraft_text::fonts::BUNDLED;

const FRAMES: [(u32, u32); 4] = [(1080, 1920), (1080, 1350), (1080, 1080), (1920, 1080)];

fn session(dir: &Path) -> Session {
    let mut s = Session { prefs_path: Some(dir.join("preferences.json")), ..Session::default() };
    s.execute("file.openDemoProject", json!({})).unwrap();
    s.state.selection.clear();
    s
}

fn title(s: &Session, clip: &Value) -> TrackItem {
    s.active_sequence().unwrap().find_item(ClipId(clip.as_u64().unwrap())).unwrap().1.clone()
}

fn param(it: &TrackItem, layer: usize, id: &str) -> ParamValue {
    it.effects[layer_indices(&it.effects)[layer]].param(id).unwrap().value.clone()
}

fn steps(s: &Session) -> usize {
    s.history.undo.len()
}

#[test]
fn every_style_fits_every_frame_in_every_theme_with_bundled_fonts() {
    let themes = builtin_themes();
    let long: Vec<String> = ["Extraordinarily long words nobody would ever put on one line of a title", "Incomprehensibilities"].map(str::to_string).to_vec();
    let families = filmcraft_text::families();
    for face in themes.iter().flat_map(|t| [&t.heading, &t.body]) {
        assert!(families.iter().any(|(f, styles)| *f == face.family && styles.contains(&face.style)), "{face:?}");
    }
    for style in builtin_styles() {
        for (n, theme) in themes.iter().enumerate() {
            for canvas in FRAMES {
                // the long words with a few of the themes only: it is the fonts that differ
                let texts = [None, (n % 7 == 0).then_some(&long[..])];
                for words in texts.into_iter().take(if n % 7 == 0 { 2 } else { 1 }) {
                    let (layers, meta) = build(&style, theme, canvas, words);
                    let safe = safe_area(canvas);
                    let at = format!("{} / {} at {canvas:?} {}", style.id, theme.id, words.is_some());
                    assert!(!layers.is_empty(), "{at}");
                    for b in boxes(&layers, canvas) {
                        let e = &layers[b.index];
                        assert!(b.rect[1] >= safe[1] - 1.0 && b.rect[3] <= safe[3] + 1.0, "{at}: {:?} outside {safe:?}", b.rect);
                        assert!(b.rect[0] >= safe[0] - 1.0 && b.rect[2] <= safe[2] + 1.0, "{at}: {:?} outside {safe:?}", b.rect);
                        if e.effect == TEXT_LAYER {
                            let ParamValue::Text(font) = &e.param("font").unwrap().value else { panic!() };
                            assert!(BUNDLED.iter().any(|f| f.family == font), "{at}: {font}");
                            assert!(text_size(e).2 <= num(e, "box_width") + 1.0, "{at}: a word is broken");
                        }
                    }
                    // the rows don't cover one another
                    let rows: Vec<_> = boxes(&layers, canvas).into_iter().filter(|b| b.line.is_some()).map(|b| b.rect).collect();
                    assert!(rows.windows(2).all(|r| r[1][1] >= r[0][3] - 1.0), "{at}: {rows:?}");
                    let t = GraphicsTemplate { name: style.name.into(), layers, controls: meta.template.unwrap().controls, ..GraphicsTemplate::default() };
                    t.validate().unwrap_or_else(|e| panic!("{at}: {e}"));
                }
            }
        }
    }
}

#[test]
fn a_style_is_added_restyled_and_undone_in_single_steps() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let before = s.project.clone();
    let start = steps(&s);
    let made = s.execute("text.addStyle", json!({"style": "lower-clean"})).unwrap();
    assert_eq!((steps(&s), made["added"].as_bool()), (start + 1, Some(true)));
    let clip = made["clip"].clone();
    let it = title(&s, &clip);
    assert!(it.start == s.playhead() && (it.duration.seconds() - 5.0).abs() < 0.05);
    assert_eq!((s.state.selection.clone(), s.state.graphic_layers.clone()), (vec![it.id], vec![1]), "the name is selected, not the line beside it");
    assert_eq!(made_from(it.graphic.as_deref()), Some(("lower-clean", "clean")));

    // another style while its words are samples shows its own samples
    s.execute("text.addStyle", json!({"style": "title-reveal"})).unwrap();
    assert_eq!(steps(&s), start + 2);
    assert_eq!(words_of(&title(&s, &clip).effects), ["A Slow Morning", "one day in the hills"]);
    // the user's own words stay
    s.execute("graphics.set", json!({"layer": 0, "props": {"text": "My Trip"}})).unwrap();
    s.execute("graphics.set", json!({"layer": 1, "props": {"text": "to Spiti"}})).unwrap();
    s.execute("text.addStyle", json!({"style": "hook-stop", "theme": "sport"})).unwrap();
    let it = title(&s, &clip);
    assert_eq!(words_of(&it.effects), ["My Trip\nto Spiti"]);
    assert!((it.duration.seconds() - 5.0).abs() < 0.05, "a restyled title keeps its time");
    assert_eq!(param(&it, 0, "font"), ParamValue::Text("Anton".into()));

    let another = s.execute("text.addStyle", json!({"style": "cta-follow", "new": true, "text": "Follow me", "at": 1.0})).unwrap();
    let it = title(&s, &another["clip"]);
    assert_eq!((words_of(&it.effects), it.name.as_str()), (vec!["Follow me".to_string()], "Follow me"));
    assert!((it.start.seconds() - 1.0).abs() < 0.05);
    for _ in start..steps(&s) {
        s.execute("edit.undo", json!({})).unwrap();
    }
    assert_eq!(*s.project, *before);
    assert!(s.execute("text.addStyle", json!({"style": "nothing"})).is_err());
}

#[test]
fn the_rows_of_a_title_make_room_when_its_words_grow() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let clip = s.execute("text.addStyle", json!({"style": "title-card"})).unwrap()["clip"].clone();
    let canvas = frame(&s).unwrap();
    let rects = |s: &Session| boxes(&title(s, &clip).effects.iter().filter(|e| graphic::is_layer(e)).cloned().collect::<Vec<_>>(), canvas);
    let before = rects(&s);
    let undo = steps(&s);
    for (i, words) in ["The First Cut and", "The First Cut and everything I learned after it"].iter().enumerate() {
        s.execute("graphics.set", json!({"clip": clip, "layer": 2, "props": {"text": words}, "merge": true, "begin": i == 0})).unwrap();
    }
    assert_eq!(steps(&s), undo + 1);
    let after = rects(&s);
    let height = |b: &LayerBox| b.rect[3] - b.rect[1];
    let grown = height(&after[2]) - height(&before[2]);
    assert!(grown > 20.0, "{grown}");
    assert!((height(&after[0]) - height(&before[0]) - grown).abs() < 1.5, "the card grows with it");
    assert!(after[0].rect[2] - after[0].rect[0] > before[0].rect[2] - before[0].rect[0], "and is wider");
    let middle = |b: &LayerBox| (b.rect[1] + b.rect[3]) / 2.0;
    assert!((middle(&after[0]) - middle(&before[0])).abs() < 1.5, "around the same middle");
    let gap = |b: &[LayerBox]| b[2].rect[1] - b[1].rect[3];
    assert!((gap(&after) - gap(&before)).abs() < 1.5);
    // and back again
    s.execute("graphics.set", json!({"clip": clip, "layer": 2, "props": {"text": "The First Cut"}})).unwrap();
    for (a, b) in rects(&s).iter().zip(&before) {
        assert!(a.rect.iter().zip(b.rect).all(|(x, y)| (x - y).abs() < 1.5), "{a:?} {b:?}");
    }
}

#[test]
fn a_theme_restyles_by_role_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let first = s.execute("text.addStyle", json!({"style": "lower-slab", "text": ["Mia", "Pilot"]})).unwrap()["clip"].clone();
    let plain = s.execute("graphics.newText", json!({"text": "Plain title", "newClip": true, "size": 120})).unwrap()["clip"].clone();
    let undo = steps(&s);
    // the selection is the plain title
    let done = s.execute("text.applyTheme", json!({"theme": "brutal", "scope": "selection"})).unwrap();
    assert_eq!((done["titles"].as_u64(), steps(&s)), (Some(1), undo + 1));
    let brutal = builtin_themes().into_iter().find(|t| t.id == "brutal").unwrap();
    assert_eq!(param(&title(&s, &plain), 0, "font"), ParamValue::Text(brutal.heading.family.clone()));
    assert_eq!(made_from(title(&s, &first).graphic.as_deref()).unwrap().1, "clean");

    s.execute("text.applyTheme", json!({"theme": "Festive", "scope": "sequence"})).unwrap();
    assert_eq!(steps(&s), undo + 2);
    let festive = builtin_themes().into_iter().find(|t| t.id == "festive").unwrap();
    let it = title(&s, &first);
    assert_eq!(param(&it, 0, "background_color"), ParamValue::Color(rgba(festive.accent)));
    assert_eq!(param(&it, 0, "fill_color"), ParamValue::Color(rgba(festive.ink(Ink::OnAccent))));
    assert_eq!(param(&it, 1, "font"), ParamValue::Text(festive.body.family.clone()));
    assert_eq!((words_of(&it.effects), made_from(it.graphic.as_deref())), (vec!["Mia".to_string(), "Pilot".to_string()], Some(("lower-slab", "festive"))));
    assert_eq!(param(&title(&s, &plain), 0, "fill_color"), ParamValue::Color(rgba(festive.ink(Ink::Text))));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(param(&title(&s, &plain), 0, "font"), ParamValue::Text(brutal.heading.family));
    // new titles take the theme last used
    assert_eq!(current_theme(&s).id, "festive");
}

#[test]
fn the_users_themes_styles_and_favourites_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let theme = s.execute("text.saveTheme", json!({"colors": ["#c81e4a"], "theme": "editorial", "name": "Ruby"})).unwrap()["theme"].clone();
    assert_eq!(theme, "my-ruby");
    s.execute("text.addStyle", json!({"style": "title-card", "theme": theme, "text": ["part one", "Rubies"]})).unwrap();
    s.execute("graphics.set", json!({"layer": 2, "props": {"underline": true}})).unwrap();
    let style = s.execute("text.saveStyle", json!({"name": "My Card"})).unwrap()["style"].clone();
    s.execute("text.setFavourite", json!({"style": style, "on": true})).unwrap();
    s.execute("text.applyTheme", json!({"theme": theme, "scope": "none"})).unwrap();
    let file = dir.path().join("ruby-theme.json");
    s.execute("text.exportTheme", json!({"theme": theme, "path": file.to_string_lossy()})).unwrap();

    let mut s = session(dir.path());
    let mine = current_theme(&s);
    assert_eq!((mine.name.as_str(), mine.accent, mine.heading.family.as_str()), ("Ruby", HexColor([0xc8, 0x1e, 0x4a]), "Instrument Serif"));
    assert!(contrast(mine.text, mine.surface) >= 4.5);
    assert!(prefs(&s).favourites.contains("my-my-card"));
    // the saved style takes another theme and keeps what was changed by hand
    let clip = s.execute("text.addStyle", json!({"style": "My Card", "theme": "sport", "text": ["a", "b"]})).unwrap()["clip"].clone();
    let it = title(&s, &clip);
    assert_eq!((words_of(&it.effects), param(&it, 2, "underline")), (vec!["a".to_string(), "b".to_string()], ParamValue::Bool(true)));
    assert_eq!(param(&it, 2, "font"), ParamValue::Text("Anton".into()));

    s.execute("text.renameTheme", json!({"theme": theme, "name": "Garnet"})).unwrap();
    assert_eq!(current_theme(&s).name, "Garnet");
    let copy = s.execute("text.saveTheme", json!({"path": file.to_string_lossy()})).unwrap();
    assert_eq!(copy, json!({"theme": "my-ruby-2", "name": "Ruby"}));
    s.execute("text.deleteTheme", json!({"theme": theme})).unwrap();
    s.execute("text.deleteStyle", json!({"style": style})).unwrap();
    assert_eq!(current_theme(&s).id, DEFAULT_THEME, "a theme that is gone gives way to the first");
    assert!(prefs(&s).favourites.is_empty());
    assert!(s.execute("text.deleteTheme", json!({"theme": "clean"})).is_err());
    assert!(s.execute("text.deleteTheme", json!({"theme": "my-../preferences"})).is_err());
}

#[test]
fn an_animation_is_copied_from_one_title_to_another() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let from = s.execute("text.addStyle", json!({"style": "hook-stop"})).unwrap()["clip"].clone();
    let to = s.execute("graphics.newText", json!({"text": "Plain", "newClip": true})).unwrap()["clip"].clone();
    assert!(s.execute("text.pasteAnimation", json!({})).is_err(), "nothing is copied yet");
    s.execute("text.copyAnimation", json!({"clip": from})).unwrap();
    let undo = steps(&s);
    s.execute("text.pasteAnimation", json!({"clips": [to]})).unwrap();
    assert_eq!(steps(&s), undo + 1);
    let (a, b) = (title(&s, &from), title(&s, &to));
    for id in ["in_move", "in_time", "in_ease", "highlight"] {
        assert_eq!(param(&a, 0, id), param(&b, 0, id), "{id}");
    }
    assert_ne!(param(&b, 0, "caps"), param(&a, 0, "caps"), "only the movement");
}

#[test]
fn captions_become_lit_titles_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    s.execute("captions.newTrack", json!({})).unwrap();
    for (at, words) in [(0.0, "hello there\nmy friend"), (3.0, "this is it")] {
        s.execute("captions.add", json!({"seconds": at, "durationSeconds": 2.0, "text": words})).unwrap();
    }
    s.state.caption_selection.clear();
    let (undo, before) = (steps(&s), s.project.clone());
    let made = s.execute("text.captionsToTitles", json!({"style": "caption-box"})).unwrap();
    assert_eq!((steps(&s), made["clips"].as_array().unwrap().len()), (undo + 1, 2));
    let it = title(&s, &made["clips"][0]);
    assert_eq!((words_of(&it.effects), param(&it, 0, "highlight")), (vec!["hello there my friend".to_string()], ParamValue::Choice(2)));
    assert!(s.active_sequence().unwrap().caption_tracks.iter().all(|t| t.captions.is_empty()));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(*s.project, *before);
}

#[test]
fn a_sample_draws_its_words() {
    let theme = &builtin_themes()[0];
    let (layers, meta) = build(&builtin_styles()[0], theme, (1080, 1920), None);
    let sample = Sample::new(layers, meta, (1080, 1920), 4.0).unwrap();
    let px = sample.draw(2.0, (200, 125), 0.1);
    let lit = px.chunks(4).filter(|p| p[3] > 128).count();
    assert!(px.len() == 200 * 125 * 4 && lit > 300, "{lit}");
    assert!(px.chunks(4).take(200 * 5).all(|p| p[3] < 40), "the words keep off the edge");
    assert_eq!(sample.specs(2.0).len(), 2);
}
