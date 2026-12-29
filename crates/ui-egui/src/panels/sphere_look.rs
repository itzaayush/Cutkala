//! Looking around in a 360° clip on the Program monitor's picture: dragging it turns the view, with the
//! point under the pointer staying under it, the wheel or a pinch zooms, and Shift with the wheel or the
//! ring in the picture's corner rolls. While the 360 panel waits for someone to follow, a click or a box
//! names them instead.
//!
//! It works on the first selected clip with a view ([`filmcraft_project::sphere`]) under the playhead,
//! with the Selection tool. Titles over the picture and the boxes of Motion, Transform and Corner Pin
//! keep their presses. Everything goes through `sphere.setView`, one drag or one turn of the wheel being
//! one undo step.

use craft::behavior::kurbo::Point;
use craft::behavior::{CancelReason, Cursor, CursorIcon, Wheel, WheelUnit};
use craft::ui::canvas::{CanvasTool, NavigationOptions, ToolAction, ToolClaims, ToolContext, ToolPath, ToolPointer, WheelScheme, canvas_space};
use craft::ui::contract::BodyCx;
use craft::ui::primitives::{Draw, PaintShape, StrokeWidth};
use craft::ui::style::DataColor;
use egui::{Color32, Pos2, Rect, pos2, vec2};
use filmcraft_engine::UndoMark;
use filmcraft_geom::{Affine, Vec2};
use filmcraft_project::{ClipId, sphere};
use filmcraft_sphere::View;
use filmcraft_time::Tick;
use serde_json::json;

use crate::FilmcraftApp;
use crate::panels::{graphics, transform_handles};
use crate::state::Tool;

/// The roll ring's radius and its middle's distance from the picture's corner, in points.
const RING: f32 = 20.0;
const RING_INSET: f32 = 34.0;
/// How much one line of the wheel zooms, and rolls in degrees.
const ZOOM_STEP: f64 = 1.1;
const ROLL_STEP: f64 = 2.0;
/// Points of a trackpad that count as one line.
const LINE: f32 = 40.0;
/// A wheel that rests this long, in seconds, begins another undo step.
const WHEEL_REST: f64 = 0.7;

/// The clip that is looked around in, as it is in this pass.
#[derive(Clone, Copy)]
struct Scene {
    clip: ClipId,
    view: View,
    /// The view's picture in pixels, and from it to the canvas's document units and back.
    size: (f64, f64),
    to_doc: Affine,
    from_doc: Affine,
    playing: bool,
}

impl Scene {
    fn of(app: &FilmcraftApp) -> Option<Scene> {
        if app.ui.tool != Tool::Selection || app.mask_pen.is_some() || app.ui.gfx_edit.is_some() || transform_handles::has_box(app) {
            return None;
        }
        let (seq, now) = (app.session.active_sequence()?, app.session.playhead());
        let shown = |c: &ClipId| {
            let (_, it) = seq.find_item(*c)?;
            Some((it, sphere::reframe_of(it)?)).filter(|(it, _)| it.enabled && it.range().contains(now))
        };
        let (clip, (it, reframe)) = app.session.state.selection.iter().find_map(|c| Some((*c, shown(c)?)))?;
        let (size, t) = ((seq.settings.width, seq.settings.height), it.effect_time_at(now));
        let par = crate::panels::monitor_view::pixel_aspect(app, crate::panels::monitor::Which::Program);
        let to_doc = Affine::scale(par, 1.0).then_apply(&filmcraft_render::motion_matrix(seq, it, size, None, t));
        let from_doc = to_doc.inverse()?;
        Some(Scene { clip, view: sphere::view_at(reframe, t), size: (f64::from(size.0), f64::from(size.1)), to_doc, from_doc, playing: app.playback.playing })
    }

    /// A document point in the picture's pixels, right of and above its middle.
    fn from_middle(&self, at: Point) -> [f64; 2] {
        let p = self.from_doc.apply(Vec2::new(at.x, at.y));
        [p.x - self.size.0 * 0.5, self.size.1 * 0.5 - p.y]
    }

    /// The same as shares of the picture, from its top left.
    fn share(&self, at: Point) -> [f64; 2] {
        let p = self.from_doc.apply(Vec2::new(at.x, at.y));
        [p.x / self.size.0, p.y / self.size.1]
    }

    fn covers(&self, at: Point) -> bool {
        self.share(at).iter().all(|v| (0.0..=1.0).contains(v))
    }

    /// The middle of the roll ring on screen, in the lower right corner of the picture as far as it shows.
    fn ring(&self, cx: &ToolContext<'_>) -> Option<Pos2> {
        let space = cx.space()?;
        let corners = [(0.0, 0.0), (self.size.0, 0.0), self.size, (0.0, self.size.1)];
        let on_screen = corners.map(|(x, y)| {
            let p = self.to_doc.apply(Vec2::new(x, y));
            space.view.to_screen(Point::new(p.x, p.y))
        });
        let shown = Rect::from_points(&on_screen).intersect(cx.rect);
        (shown.width().min(shown.height()) > RING_INSET * 4.0).then(|| shown.max - vec2(RING_INSET, RING_INSET))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Picture,
    /// The pointer's last angle around the ring, in degrees, and how far it went round.
    Ring(f64, f64),
    Subject,
}

struct Press {
    scene: Scene,
    at: Point,
    now: Point,
    part: Part,
    clicks: u32,
    dragged: bool,
}

/// What the tool asks the app to do.
enum Act {
    /// A drag begins to change the view.
    Begin,
    View(ClipId, View),
    /// The drag ended; `false` takes it back.
    End(bool),
    /// One turn of the wheel; whether another undo step begins.
    Turn(ClipId, View, bool),
    Click(Point),
    /// Follow what is at a share of the picture, this wide.
    Follow(ClipId, [f64; 2], Option<f64>),
}

#[derive(Default)]
pub(crate) struct LookTool {
    scene: Option<Scene>,
    press: Option<Press>,
    acts: Vec<Act>,
    /// The clip the wheel turned last, and when.
    wheel: Option<(ClipId, f64)>,
    /// A click names someone to follow.
    pub(crate) picking: bool,
    /// Every change of the view sets a keyframe.
    pub(crate) every_change: bool,
    /// Where a running drag began, and the moment whose view it changes.
    drag: Option<(UndoMark, Tick)>,
}

impl LookTool {
    fn turn_wheel(&mut self, wheel: &Wheel, time: f64) {
        let Some(scene) = self.scene.filter(|_| self.press.is_none()) else { return };
        let lines = if wheel.unit == WheelUnit::Line && wheel.lines != egui::Vec2::ZERO { wheel.lines } else { wheel.scroll / LINE };
        let view = if wheel.mods.shift {
            // a held Shift turns the wheel sideways on some systems
            View { roll: scene.view.roll - f64::from(lines.x + lines.y) * ROLL_STEP, ..scene.view }
        } else {
            scene.view.zoomed(ZOOM_STEP.powf(f64::from(lines.y)) * f64::from(wheel.zoom) * f64::from(wheel.touch_zoom))
        };
        if view == scene.view {
            return;
        }
        let goes_on = self.wheel.is_some_and(|(clip, last)| clip == scene.clip && time - last < WHEEL_REST);
        self.wheel = Some((scene.clip, time));
        self.scene = Some(Scene { view, ..scene });
        self.acts.push(Act::Turn(scene.clip, view, !goes_on));
    }
}

fn angle_around(middle: Pos2, at: Pos2) -> f64 {
    f64::from((at - middle).angle()).to_degrees()
}

impl CanvasTool for LookTool {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let (Some(space), Some(scene)) = (cx.space(), self.scene) else { return ToolAction::Ignored };
        let at = space.view.to_doc(pointer.pos);
        let ring = scene.ring(cx).filter(|m| !self.picking && !scene.playing && m.distance(pointer.pos) <= RING + 6.0);
        let part = match ring {
            Some(middle) => Part::Ring(angle_around(middle, pointer.pos), 0.0),
            None if self.picking => Part::Subject,
            None => Part::Picture,
        };
        self.press = Some(Press { scene, at, now: at, part, clicks: pointer.clicks, dragged: false });
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some(space) = cx.space() else { return };
        let Some(press) = self.press.as_mut() else { return };
        press.now = space.view.to_doc(pointer.pos);
        let scene = press.scene;
        let began = !std::mem::replace(&mut press.dragged, true);
        let view = match &mut press.part {
            Part::Subject => return,
            // beside the picture there is nothing to hold
            Part::Picture if !scene.covers(press.at) => return,
            Part::Picture => scene.view.dragged(scene.from_middle(press.at), scene.from_middle(press.now), scene.size.0, scene.size.1),
            Part::Ring(last, by) => {
                let Some(middle) = scene.ring(cx) else { return };
                let now = angle_around(middle, pointer.pos);
                *by += (now - *last + 180.0).rem_euclid(360.0) - 180.0;
                *last = now;
                // the picture turns with the hand, so the camera turns against it
                let roll = scene.view.roll - *by;
                View { roll: if roll.abs() < 1.5 { 0.0 } else { roll }, ..scene.view }
            }
        };
        if began {
            self.acts.push(Act::Begin);
        }
        self.acts.push(Act::View(scene.clip, view));
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        let Some(press) = self.press.take() else { return };
        let scene = press.scene;
        match press.part {
            Part::Subject => {
                let (a, b) = (scene.share(press.at), scene.share(press.now));
                let middle = if press.dragged { [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5] } else { a };
                if scene.covers(press.at) {
                    let size = press.dragged.then(|| (a[0] - b[0]).abs().max(0.02));
                    self.acts.push(Act::Follow(scene.clip, middle.map(|v| v.clamp(0.0, 1.0)), size));
                }
            }
            _ if press.dragged => self.acts.push(Act::End(true)),
            Part::Ring(..) if press.clicks == 2 => self.acts.push(Act::Turn(scene.clip, View { roll: 0.0, ..scene.view }, true)),
            Part::Ring(..) => {}
            Part::Picture => self.acts.push(Act::Click(press.at)),
        }
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {
        if self.press.take().is_some_and(|p| p.dragged && p.part != Part::Subject) {
            self.acts.push(Act::End(false));
        }
    }

    fn wheel(&mut self, wheel: &Wheel, _: Pos2, cx: &mut ToolContext<'_>) -> bool {
        self.turn_wheel(wheel, cx.time);
        true
    }

    fn claims(&self) -> ToolClaims {
        ToolClaims::NONE.modified_wheel()
    }

    fn autoscrolls(&self) -> bool {
        false
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let (Some(space), Some(style), Some(scene)) = (cx.space(), cx.style(), self.scene) else { return };
        let colors = &style.tokens.color.overlay;
        let (line, halo) = (style.color(colors.stroke), style.color(colors.halo));
        if let Some(press) = self.press.as_ref().filter(|p| p.dragged && p.part == Part::Subject) {
            let shape = PaintShape::Rect(Rect::from_two_pos(space.view.to_screen(press.at), space.view.to_screen(press.now)), egui::CornerRadius::ZERO);
            draw.stroke(&shape, StrokeWidth::Thick, halo);
            draw.stroke(&shape, StrokeWidth::Thin, line);
            return;
        }
        let Some(middle) = scene.ring(cx).filter(|_| !self.picking && !scene.playing) else { return };
        // where the horizon went: a full circle with a level line that leans as the picture does
        let turned = -scene.view.roll.to_radians() as f32;
        let along = vec2(turned.cos(), turned.sin());
        let up = vec2(along.y, -along.x);
        let marks = [vec![middle - along * RING * 0.55, middle + along * RING * 0.55], vec![middle + up * (RING - 7.0), middle + up * RING]];
        // the same on every picture, as the safe zones are
        draw.data_fill(&PaintShape::Circle(middle, RING + 5.0), DataColor::new(Color32::from_black_alpha(120)));
        let white = DataColor::new(Color32::WHITE);
        draw.stroke(&PaintShape::Circle(middle, RING), StrokeWidth::Thin, white);
        for mark in marks {
            draw.stroke_path(mark, StrokeWidth::Thick, white);
        }
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        let icon = match (&self.press, self.scene) {
            _ if self.picking => CursorIcon::Crosshair,
            (Some(_), _) => CursorIcon::Grabbing,
            (None, Some(scene)) if cx.space().zip(cx.pointer).is_some_and(|(space, p)| scene.covers(space.view.to_doc(p.pos))) => CursorIcon::Grab,
            _ => CursorIcon::Default,
        };
        Cursor::System(icon)
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("sphere.setView")
    }
}

/// Whether a selected 360° clip is under the playhead with the picture free to look around in.
pub(crate) fn can_look(app: &FilmcraftApp) -> bool {
    Scene::of(app).is_some()
}

/// While a 360° clip is looked around in, the wheel is its zoom and not the monitor's.
pub(crate) fn navigation(app: &FilmcraftApp, options: &mut NavigationOptions) {
    if can_look(app) {
        options.wheel = WheelScheme::Scroll;
        options.pinch_zooms = false;
        options.touch_gestures = false;
    }
}

/// Takes the plain wheel and the pinch over the picture. Runs in the canvas's body, before [`tool`]'s.
pub(crate) fn take_wheel(app: &mut FilmcraftApp, ui: &egui::Ui, body: &BodyCx<'_>) {
    let Some(space) = canvas_space(&body.env) else { return };
    let Some(wheel) = space.wheel() else { return };
    app.look.scene = Scene::of(app);
    if app.look.scene.is_some() && space.claim_wheel(ui.ctx(), wheel.scroll) {
        app.look.turn_wheel(&wheel, ui.input(|i| i.time));
    }
}

/// The tool that looks around, while it is the one a press on the picture is for.
pub(crate) fn tool<'a>(app: &'a mut FilmcraftApp, ctx: &egui::Context, to_doc: impl Fn(Pos2) -> Point) -> Option<&'a mut LookTool> {
    let scene = Scene::of(app);
    if app.look.press.is_none() {
        scene?;
        let (at, held, pressed) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down(), i.pointer.primary_pressed()));
        let over_title = || at.map(&to_doc).is_some_and(|p| graphics::layer_at(app, pos2(p.x as f32, p.y as f32)));
        // a press that began on a title stays with it
        if (held && !pressed) || over_title() {
            return None;
        }
    }
    app.look.scene = scene.or(app.look.scene);
    Some(&mut app.look)
}

/// Carries out what the tool asked for in this pass.
pub(crate) fn finish(app: &mut FilmcraftApp) {
    for act in std::mem::take(&mut app.look.acts) {
        match act {
            Act::Begin => {
                // a keyframe belongs to one moment
                if app.playback.playing && (app.look.every_change || has_keyframes(app)) {
                    app.stop();
                }
                app.look.drag = Some((app.session.undo_mark(), app.session.playhead()));
                app.session.history.merge_key = None;
            }
            Act::View(clip, view) => {
                let at = app.look.drag.as_ref().map(|d| d.1);
                set_view(app, clip, &view, at, false);
            }
            Act::End(keep) => {
                if let Some((mark, _)) = app.look.drag.take().filter(|_| !keep) {
                    app.session.revert_to(mark);
                }
            }
            Act::Turn(clip, view, begin) => set_view(app, clip, &view, None, begin),
            Act::Click(at) => {
                graphics::deselect_on_monitor(app);
                let par = crate::panels::monitor_view::pixel_aspect(app, crate::panels::monitor::Which::Program);
                transform_handles::select_video_at(app, Vec2::new(at.x / par, at.y));
            }
            Act::Follow(clip, at, size) => {
                app.look.picking = false;
                let mut params = json!({"clip": clip.0, "at": at});
                if let Some(size) = size {
                    params["size"] = json!(size);
                }
                app.stop();
                if let Err(e) = app.session.execute("sphere.follow", params) {
                    app.ui.status = e.to_string();
                }
            }
        }
    }
}

fn has_keyframes(app: &FilmcraftApp) -> bool {
    let Some(clip) = app.look.scene.map(|s| s.clip) else { return false };
    let item = app.session.active_sequence().and_then(|q| q.find_item(clip));
    item.and_then(|(_, it)| sphere::reframe_of(it)).and_then(|e| e.param("pan")).is_some_and(|p| p.is_animated())
}

fn set_view(app: &mut FilmcraftApp, clip: ClipId, view: &View, at: Option<Tick>, begin: bool) {
    let mut params = json!({
        "clip": clip.0, "pan": view.pan, "tilt": view.tilt, "roll": view.roll, "fov": view.fov, "curve": view.curve * 100.0,
        "keyframe": app.look.every_change, "interp": "bezier", "merge": "look", "begin": begin,
    });
    if let Some(at) = at {
        params["time"] = json!(at.0);
    }
    if let Err(e) = app.session.execute("sphere.setView", params) {
        app.ui.status = e.to_string();
    }
}
