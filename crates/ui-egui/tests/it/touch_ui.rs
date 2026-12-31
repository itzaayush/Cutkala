//! Fingers on the real app, at the sizes of the Xiaomi Pad 8 and the vivo X200 Pro in points.
//! `CUTKALA_TOUCH_SHOTS=<folder>` saves pictures of each layout.

use egui::{Pos2, TouchPhase, Vec2, pos2, vec2};
use filmcraft_engine::Session;
use filmcraft_ui_egui::FilmcraftApp;
use filmcraft_ui_egui::dock::PanelKind;
use serde_json::json;

use crate::support::{AppHarness, build, demo_session, harness, step};

const TABLET: Vec2 = vec2(1422.0, 950.0);
const PHONE: Vec2 = vec2(411.0, 880.0);

fn shots() -> Option<std::path::PathBuf> {
    std::env::var_os("CUTKALA_TOUCH_SHOTS").map(Into::into)
}

fn app(session: Session, size: Vec2) -> AppHarness {
    let b = harness().with_size(size).with_max_steps(10_000);
    let b = if shots().is_some() { b.wgpu().with_pixels_per_point(1.5) } else { b };
    let mut h = b.build_eframe(move |cc| {
        filmcraft_ui_egui::framework::install_headless(&cc.egui_ctx);
        let mut app = FilmcraftApp::new(session, &cc.egui_ctx);
        app.touch.on = true;
        if let Some(rs) = cc.wgpu_render_state.clone() {
            app.set_wgpu(rs);
        }
        app
    });
    for _ in 0..8 {
        step(&mut h, |_| {});
    }
    h
}

fn save(h: &mut AppHarness, name: &str) {
    let Some(dir) = shots() else { return };
    for _ in 0..40 {
        step(h, |_| {});
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    h.render().expect("a picture").save(dir.join(format!("{name}.png"))).expect("saved");
}

fn finger(h: &mut AppHarness, id: u64, phase: TouchPhase, pos: Pos2) {
    step(h, |raw| raw.events.push(egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos, force: None }));
}

fn tap(h: &mut AppHarness, at: Pos2) {
    finger(h, 1, TouchPhase::Start, at);
    finger(h, 1, TouchPhase::End, at);
    for _ in 0..3 {
        step(h, |_| {});
    }
}

/// Points of the clips' area: the middle of the first video clip.
fn first_clip(h: &AppHarness) -> (u64, egui::Rect) {
    let app = h.state();
    let seq = app.session.active_sequence().expect("a sequence");
    // the upper tracks may be scrolled half out of view
    let filled = |r: &&craft::timeline::ui::TimelineRow| seq.video_tracks.iter().any(|t| t.id.0 == r.track.0 && !t.items.is_empty());
    let row = app.tl.rows.iter().filter(filled).max_by(|a, b| a.visible.height().total_cmp(&b.visible.height())).expect("a video track");
    let item = &seq.video_tracks.iter().find(|t| t.id.0 == row.track.0).expect("the track").items[0];
    let time = &app.ui.timeline.time;
    let x = |t| time.x_of(t, row.lane_left);
    (item.id.0, egui::Rect::from_x_y_ranges(x(item.start)..=x(item.end()), row.visible.y_range()))
}

#[test]
fn a_tap_selects_a_clip_and_its_edge_can_be_dragged_from_beside_it() {
    let mut h = app(demo_session(), TABLET);
    let (id, rect) = first_clip(&h);
    tap(&mut h, rect.center());
    let selected: Vec<u64> = h.state().session.state.selection.iter().map(|c| c.0).collect();
    assert!(selected.contains(&id), "clip {id} at {rect:?}, selected {selected:?}");
    let end = |h: &AppHarness| h.state().session.active_sequence().unwrap().find_item(filmcraft_project::ClipId(id)).unwrap().1.end();
    let before = end(&h);
    // 18 points inside the edge, which a mouse would take for the clip itself
    let from = pos2(rect.right() - 18.0, rect.center().y);
    finger(&mut h, 1, TouchPhase::Start, from);
    for i in 1..=6 {
        finger(&mut h, 1, TouchPhase::Move, from - vec2(8.0 * i as f32, 0.0));
    }
    finger(&mut h, 1, TouchPhase::End, from - vec2(48.0, 0.0));
    for _ in 0..3 {
        step(&mut h, |_| {});
    }
    assert!(end(&h) < before, "the clip's end moved from {before:?} to {:?}", end(&h));
    h.state_mut().session.execute("edit.undo", json!({})).unwrap();
    assert_eq!(end(&h), before, "one undo step");
}

#[test]
fn a_drag_on_the_clips_moves_the_playhead_and_ends_on_a_frame() {
    let mut h = app(demo_session(), TABLET);
    let revision = h.state().session.undo_mark();
    let (_, rect) = first_clip(&h);
    let from = rect.center();
    finger(&mut h, 1, TouchPhase::Start, from);
    for i in 1..=10 {
        finger(&mut h, 1, TouchPhase::Move, from - vec2(12.3 * i as f32, 0.0));
    }
    finger(&mut h, 1, TouchPhase::End, from - vec2(123.0, 0.0));
    for _ in 0..200 {
        step(&mut h, |_| {});
        if !h.state().touch.moving() {
            break;
        }
    }
    let app = h.state();
    assert!(!app.touch.moving(), "the momentum ends");
    let at = app.session.playhead();
    assert!(at.0 > 0);
    assert_eq!(app.session.active_sequence().unwrap().settings.frame_rate.snap_nearest(at), at);
    assert_eq!(format!("{:?}", app.session.undo_mark()), format!("{revision:?}"), "scrubbing edits nothing");
}

#[test]
fn two_fingers_zoom_the_timeline() {
    let mut h = app(demo_session(), TABLET);
    let before = h.state().ui.timeline.time.points_per_second;
    let (_, rect) = first_clip(&h);
    let c = rect.center();
    finger(&mut h, 1, TouchPhase::Start, c - vec2(40.0, 0.0));
    finger(&mut h, 2, TouchPhase::Start, c + vec2(40.0, 0.0));
    for i in 1..=8 {
        finger(&mut h, 2, TouchPhase::Move, c + vec2(40.0 + 10.0 * i as f32, 0.0));
    }
    finger(&mut h, 2, TouchPhase::End, c + vec2(120.0, 0.0));
    finger(&mut h, 1, TouchPhase::End, c - vec2(40.0, 0.0));
    let after = h.state().ui.timeline.time.points_per_second;
    assert!((after / before - 2.0).abs() < 0.05, "{before} to {after}");
}

#[test]
fn a_pinch_on_the_picture_sizes_the_selected_layer_in_one_undo_step() {
    let mut h = app(demo_session(), TABLET);
    let (id, rect) = first_clip(&h);
    tap(&mut h, rect.center());
    let scale = |h: &AppHarness| {
        let s = h.state().session.active_sequence().unwrap();
        s.find_item(filmcraft_project::ClipId(id)).unwrap().1.effect("motion").unwrap().f64_at("scale", filmcraft_time::Tick::ZERO)
    };
    let before = scale(&h);
    let c = h.state().touch.picture_rect().expect("the picture").center();
    finger(&mut h, 1, TouchPhase::Start, c - vec2(50.0, 0.0));
    finger(&mut h, 2, TouchPhase::Start, c + vec2(50.0, 0.0));
    for i in 1..=5 {
        finger(&mut h, 2, TouchPhase::Move, c + vec2(50.0 + 10.0 * i as f32, 0.0));
    }
    finger(&mut h, 2, TouchPhase::End, c + vec2(100.0, 0.0));
    finger(&mut h, 1, TouchPhase::End, c - vec2(50.0, 0.0));
    assert!((scale(&h) / before - 1.5).abs() < 0.02, "{before} to {}", scale(&h));
    h.state_mut().session.execute("edit.undo", json!({})).unwrap();
    assert_eq!(scale(&h), before);
}

#[test]
fn holding_a_clip_opens_its_menu() {
    let mut h = app(demo_session(), TABLET);
    let (_, rect) = first_clip(&h);
    finger(&mut h, 1, TouchPhase::Start, rect.center());
    for _ in 0..60 {
        step(&mut h, |_| {});
    }
    finger(&mut h, 1, TouchPhase::End, rect.center());
    for _ in 0..4 {
        step(&mut h, |_| {});
    }
    assert!(egui::Popup::is_any_open(&h.ctx) || h.state().tl.menus.is_open(), "a menu is open");
}

#[test]
fn a_narrow_window_gets_the_phones_layout_and_its_tools_open_in_a_sheet() {
    let mut h = app(demo_session(), PHONE);
    save(&mut h, "phone");
    for panel in [PanelKind::Luts, PanelKind::LumetriColor, PanelKind::TextStudio, PanelKind::Properties, PanelKind::EssentialSound, PanelKind::Project, PanelKind::Effects] {
        h.state_mut().show_panel(panel);
        for _ in 0..6 {
            step(&mut h, |_| {});
        }
        assert_eq!(h.state().touch.sheet, Some(panel));
        assert!(h.state().ui_error.is_none(), "{panel:?}: {:?}", h.state().ui_error);
        save(&mut h, &format!("phone-{panel:?}"));
    }
    // the close button is in the sheet's upper right corner, below the picture
    let sheet = h.state().touch.sheet_rect().expect("the sheet");
    assert!(sheet.top() > 880.0 * 0.45, "the picture stays in view: {sheet:?}");
    tap(&mut h, sheet.right_top() + vec2(-24.0, 24.0));
    assert_eq!(h.state().touch.sheet, None);
}

#[test]
fn the_pages_fit_a_phone_and_a_tablet() {
    use filmcraft_ui_egui::state::Mode;
    for (name, size) in [("phone", PHONE), ("phone-side", vec2(880.0, 390.0)), ("tablet", TABLET)] {
        let mut h = app(demo_session(), size);
        for mode in [Mode::Edit, Mode::Home, Mode::Export] {
            h.state_mut().ui.mode = mode;
            for _ in 0..10 {
                step(&mut h, |_| {});
            }
            assert!(h.state().ui_error.is_none(), "{name} {mode:?}: {:?}", h.state().ui_error);
            save(&mut h, &format!("{name}-page-{mode:?}"));
        }
    }
}

/// A frame that took long, as while a clip is opened, does not make a resting finger of a quick one:
/// the page moves, and nothing is picked up or pressed.
#[test]
fn a_slow_frame_does_not_turn_a_swipe_into_a_hold() {
    use filmcraft_ui_egui::state::Mode;
    let mut h = app(demo_session(), PHONE);
    h.state_mut().ui.mode = Mode::Home;
    for _ in 0..10 {
        step(&mut h, |_| {});
    }
    let revision = h.state().session.revision;
    let card = pos2(110.0, 320.0);
    finger(&mut h, 1, TouchPhase::Start, card);
    // the rest of the swipe arrives together, a second and a half later
    let late = h.ctx.input(|i| i.time) + 1.5;
    step(&mut h, |raw| {
        raw.time = Some(late);
        for (phase, y) in [(TouchPhase::Move, 300.0), (TouchPhase::Move, 260.0), (TouchPhase::Move, 210.0), (TouchPhase::End, 210.0)] {
            raw.events.push(egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos: pos2(110.0, y), force: None });
        }
    });
    let moved = h.ctx.input(|i| i.smooth_scroll_delta.y);
    step(&mut h, |raw| raw.time = None);
    for _ in 0..6 {
        step(&mut h, |_| {});
    }
    assert!(moved < -50.0, "the page follows the finger: {moved}");
    assert_eq!((h.state().ui.mode, h.state().session.revision), (Mode::Home, revision), "nothing was pressed");
}

/// The start page is taller than a phone. A finger that moves on one of its cards moves the page and
/// presses nothing; a tap on the same card presses it.
#[test]
fn one_finger_moves_a_page_and_a_tap_presses() {
    use filmcraft_ui_egui::state::Mode;
    let mut h = app(demo_session(), PHONE);
    h.state_mut().ui.mode = Mode::Home;
    for _ in 0..10 {
        step(&mut h, |_| {});
    }
    let revision = h.state().session.revision;
    // on the card for a new Reel
    let card = pos2(110.0, 320.0);
    finger(&mut h, 1, TouchPhase::Start, card);
    let mut moved = 0.0;
    for y in [300.0, 270.0, 240.0, 210.0] {
        finger(&mut h, 1, TouchPhase::Move, pos2(110.0, y));
        moved += h.ctx.input(|i| i.smooth_scroll_delta.y);
    }
    finger(&mut h, 1, TouchPhase::End, pos2(110.0, 210.0));
    for _ in 0..6 {
        step(&mut h, |_| {});
    }
    assert!(moved < -50.0, "the page follows the finger: {moved}");
    assert_eq!((h.state().ui.mode, h.state().session.revision), (Mode::Home, revision), "nothing was pressed");
    assert!(h.ctx.input(|i| i.pointer.latest_pos()).is_none(), "the pointer leaves with the finger");
    save(&mut h, "phone-page-Home-scrolled");

    let mut h = app(demo_session(), PHONE);
    h.state_mut().ui.mode = Mode::Home;
    for _ in 0..10 {
        step(&mut h, |_| {});
    }
    tap(&mut h, card);
    for _ in 0..6 {
        step(&mut h, |_| {});
    }
    assert_eq!(h.state().ui.mode, Mode::Edit, "a tap starts the Reel");
}

/// A mouse on a computer without a touch screen is left alone.
#[test]
fn without_touch_the_layout_stays_the_computers() {
    let mut h = app(demo_session(), PHONE);
    h.state_mut().touch.on = false;
    for _ in 0..3 {
        step(&mut h, |_| {});
    }
    h.state_mut().show_panel(PanelKind::Luts);
    assert_eq!(h.state().touch.sheet, None);
    let _ = build;
}