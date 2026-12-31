//! The two directions between Rust and `MainActivity.kt`. All `unsafe` of this crate is here.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};

use craft::platform::clipboard::{ClipboardBackend, ClipboardError, ClipboardImage, Flavor, TEXT};
use jni::objects::{JObject, JString, JValue};
use jni::strings::JNIString;
use jni::{Env, JavaVM};
use winit::platform::android::activity::AndroidApp;

static CTX: OnceLock<egui::Context> = OnceLock::new();
/// Kept, and the activity with it: the pointer to it is good for as long as this is.
static APP: Mutex<Option<AndroidApp>> = Mutex::new(None);
static INSETS: [AtomicI32; 4] = [const { AtomicI32::new(0) }; 4];
static LEFT: AtomicBool = AtomicBool::new(false);
static PICKED: AtomicBool = AtomicBool::new(false);
/// The button of a message box; the smallest number while there is no answer.
static ANSWERED: AtomicI32 = AtomicI32::new(i32::MIN);
static BACK: AtomicBool = AtomicBool::new(false);
static KEYBOARD: AtomicI32 = AtomicI32::new(0);
static TYPED: Mutex<Vec<Typed>> = Mutex::new(Vec::new());
static MOUSE: Mutex<Vec<(i32, [f32; 4])>> = Mutex::new(Vec::new());

enum Typed {
    Text(char),
    Erase,
    Enter,
    Back,
}

pub fn set_context(ctx: egui::Context) {
    let _ = CTX.set(ctx);
}

/// The activity the calls go to. The ndk-context crate knows only the application, which has none
/// of these methods.
pub fn set_app(app: AndroidApp) {
    *APP.lock().unwrap_or_else(PoisonError::into_inner) = Some(app);
}

fn wake() {
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

// ---- Rust calls Java -----------------------------------------------------------------------------

/// Run `f` with the activity. A Java exception is logged and cleared, never carried on.
fn with<R>(what: &str, f: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> jni::errors::Result<R>) -> Option<R> {
    // a clone, so that calls from several threads do not wait for each other
    let app = APP.lock().unwrap_or_else(PoisonError::into_inner).clone()?;
    // SAFETY: GameActivity's glue registered the process's one Java VM before `android_main`.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let result = vm.attach_current_thread(|env| {
        // SAFETY: the activity's global reference, which `app` keeps for as long as this code runs;
        // the `JObject` made here does not free it.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let r = f(env, &activity);
        if env.exception_check() {
            env.exception_describe();
            env.exception_clear();
        }
        r
    });
    match result {
        Ok(r) => Some(r),
        Err(e) => {
            log::warn!("{what}: {e}");
            None
        }
    }
}

fn call(method: &str) {
    with(method, |env, a| env.call_method(a, JNIString::new(method), jni::jni_sig!("()V"), &[]).map(|_| ()));
}

fn call_text(method: &str, text: &str) {
    with(method, |env, a| {
        let text = env.new_string(text)?;
        env.call_method(a, JNIString::new(method), jni::jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&text)]).map(|_| ())
    });
}

fn ask_text(method: &str) -> String {
    with(method, |env, a| {
        let o = env.call_method(a, JNIString::new(method), jni::jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        if o.is_null() {
            return Ok(String::new());
        }
        // SAFETY: the method's signature says it returns a String.
        let s = unsafe { JString::from_raw(env, o.into_raw()) };
        s.try_to_string(env)
    })
    .unwrap_or_default()
}

fn ask_number(method: &str) -> i32 {
    with(method, |env, a| env.call_method(a, JNIString::new(method), jni::jni_sig!("()I"), &[])?.i()).unwrap_or(0)
}

/// Android's thermal status, 0 (cool) to 6 (shutting down).
pub fn heat() -> i32 {
    ask_number("heat")
}

/// Battery charge in percent.
pub fn battery() -> i32 {
    ask_number("battery")
}

/// The rates the screen can show at.
pub fn screen_rates() -> Vec<f32> {
    ask_text("screenRates").lines().filter_map(|l| l.parse().ok()).collect()
}

/// Ask for a screen rate; 0 leaves it to Android.
pub fn screen_rate(rate: f32) {
    with("screenRate", |env, a| env.call_method(a, JNIString::new("screenRate"), jni::jni_sig!("(F)V"), &[JValue::Float(rate)]).map(|_| ()));
}

/// Hand a file to an app the user chooses.
pub fn share(path: &str) {
    call_text("share", path);
}

/// Open a web page in the browser.
pub fn open_link(url: &str) -> Result<(), String> {
    call_text("openLink", url);
    Ok(())
}

/// Open Android's file picker (`Picker.kt` has the kinds). False: it could not be asked.
pub fn pick(kind: i32, folder: &str, name: &str, endings: &str) -> bool {
    PICKED.store(false, Relaxed);
    with("pick", |env, a| {
        let (folder, name, endings) = (env.new_string(folder)?, env.new_string(name)?, env.new_string(endings)?);
        let args = [JValue::Int(kind), JValue::Object(&folder), JValue::Object(&name), JValue::Object(&endings)];
        env.call_method(a, JNIString::new("pick"), jni::jni_sig!("(ILjava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"), &args).map(|_| ())
    })
    .is_some()
}

/// The picker's answer, once: no paths when nothing was chosen.
pub fn take_picked() -> Option<Vec<std::path::PathBuf>> {
    PICKED.swap(false, Relaxed).then(|| ask_text("takePicked").lines().filter(|l| !l.is_empty()).map(Into::into).collect())
}

/// Show a message box with `buttons`, the main one first. False: it could not be shown.
pub fn message(title: &str, text: &str, buttons: &str) -> bool {
    ANSWERED.store(i32::MIN, Relaxed);
    with("message", |env, a| {
        let (title, text, buttons) = (env.new_string(title)?, env.new_string(text)?, env.new_string(buttons)?);
        let args = [JValue::Object(&title), JValue::Object(&text), JValue::Object(&buttons)];
        env.call_method(a, JNIString::new("message"), jni::jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"), &args).map(|_| ())
    })
    .is_some()
}

/// The number of the button pressed, once; -1 for Android's Back.
pub fn take_answered() -> Option<i32> {
    Some(ANSWERED.swap(i32::MIN, Relaxed)).filter(|b| *b != i32::MIN)
}

/// Model, system, chip and memory, for the log and the check's report.
pub fn device() -> String {
    ask_text("device")
}

pub fn keyboard(show: bool) {
    call(if show { "showKeyboard" } else { "hideKeyboard" });
}

/// The editor has drawn itself: the loading screen goes.
pub fn ready() {
    call("ready");
}

/// A short tick under the finger: something was picked up.
pub fn buzz() {
    call("buzz");
}

pub fn fatal(why: &str) {
    call_text("fatal", why);
}

pub fn export_started(label: &str) {
    call_text("exportStarted", label);
}

pub fn export_progress(percent: i32) {
    with("exportProgress", |env, a| env.call_method(a, JNIString::new("exportProgress"), jni::jni_sig!("(I)V"), &[JValue::Int(percent)]).map(|_| ()));
}

/// Show the file in the Gallery and offer to share it.
pub fn export_done(path: &str) {
    call_text("exportDone", path);
}

/// `why` is empty when it was cancelled.
pub fn export_failed(why: &str) {
    call_text("exportFailed", why);
}

pub struct JavaClipboard;

impl ClipboardBackend for JavaClipboard {
    fn write(&mut self, flavors: &[Flavor]) -> Result<usize, ClipboardError> {
        let text = |f: &Flavor| (f.mime == TEXT).then(|| String::from_utf8_lossy(&f.data).into_owned());
        match flavors.iter().enumerate().find_map(|(i, f)| Some((i, text(f)?))) {
            Some((i, text)) => {
                call_text("setClipboardText", &text);
                Ok(i)
            }
            None if flavors.is_empty() => {
                call_text("setClipboardText", "");
                Ok(0)
            }
            None => Err(ClipboardError::NoFormat),
        }
    }

    fn read(&mut self, mimes: &[&str], limit: u64) -> Result<Option<Flavor>, ClipboardError> {
        if !mimes.contains(&TEXT) {
            return Ok(None);
        }
        let text = ask_text("clipboardText");
        if text.len() as u64 > limit {
            return Err(ClipboardError::TooLarge { limit });
        }
        Ok((!text.is_empty()).then(|| Flavor { mime: TEXT.into(), data: text.into_bytes() }))
    }

    fn read_image(&mut self, _: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
        Ok(None)
    }

    fn read_files(&mut self, _: usize) -> Result<Option<Vec<std::path::PathBuf>>, ClipboardError> {
        Ok(None)
    }

    fn has(&mut self, mimes: &[&str]) -> bool {
        mimes.contains(&TEXT) && with("hasClipboardText", |env, a| env.call_method(a, JNIString::new("hasClipboardText"), jni::jni_sig!("()Z"), &[])?.z()).unwrap_or(false)
    }
}
// ---- Java tells Rust -----------------------------------------------------------------------------

/// Pixels covered at the left, top, right and bottom.
pub fn insets() -> [i32; 4] {
    [0, 1, 2, 3].map(|i| INSETS[i].load(Relaxed))
}

/// Whether the app is leaving the screen. Android waits a moment for [`left_done`]: no frames come
/// after that.
pub fn leaving() -> bool {
    LEFT.load(Relaxed)
}

pub fn left_done() {
    LEFT.store(false, Relaxed);
}

/// Whether Android's back gesture was made since the last call.
pub fn take_back() -> bool {
    BACK.swap(false, Relaxed)
}

/// Pixels of the screen's height the on-screen keyboard covers: 0 when it is closed.
pub fn keyboard_height() -> i32 {
    KEYBOARD.load(Relaxed)
}

/// A project a file manager asked to open.
pub fn take_opened() -> Option<String> {
    static ASKED: AtomicBool = AtomicBool::new(false);
    if ASKED.swap(true, Relaxed) && !OPENED.swap(false, Relaxed) {
        return None;
    }
    Some(ask_text("takeOpened")).filter(|p| !p.is_empty())
}

static OPENED: AtomicBool = AtomicBool::new(false);

/// What was typed on the on-screen keyboard.
pub fn take_typed() -> Vec<egui::Event> {
    let typed = std::mem::take(&mut *TYPED.lock().unwrap_or_else(PoisonError::into_inner));
    let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut out: Vec<egui::Event> = Vec::new();
    for t in typed {
        match t {
            Typed::Text(c) => match out.last_mut() {
                Some(egui::Event::Text(s)) => s.push(c),
                _ => out.push(egui::Event::Text(c.into())),
            },
            Typed::Erase => out.extend([key(egui::Key::Backspace, true), key(egui::Key::Backspace, false)]),
            Typed::Enter => out.extend([key(egui::Key::Enter, true), key(egui::Key::Enter, false)]),
            Typed::Back => {
                BACK.store(true, Relaxed);
                out.extend([key(egui::Key::Escape, true), key(egui::Key::Escape, false)]);
            }
        }
    }
    out
}

fn typed(t: Typed) {
    TYPED.lock().unwrap_or_else(PoisonError::into_inner).push(t);
    wake();
}

/// What the mouse or touchpad did. `scale` is pixels a point.
pub fn take_mouse(scale: f32, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    use egui::{Event, MouseWheelSource, MouseWheelUnit, PointerButton, TouchPhase};
    let wheel = |unit, delta, source| Event::MouseWheel { unit, delta, phase: TouchPhase::Move, source, modifiers };
    let seen = std::mem::take(&mut *MOUSE.lock().unwrap_or_else(PoisonError::into_inner));
    seen.into_iter()
        .filter_map(|(what, [x, y, a, b])| {
            let pos = egui::pos2(x / scale, y / scale);
            Some(match what {
                0 => Event::PointerMoved(pos),
                1 => {
                    let button = [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle].get(a as usize).copied()?;
                    Event::PointerButton { pos, button, pressed: b != 0.0, modifiers }
                }
                2 => wheel(MouseWheelUnit::Line, egui::vec2(a, b), MouseWheelSource::Wheel),
                3 => wheel(MouseWheelUnit::Point, egui::vec2(a, b) / scale, MouseWheelSource::Trackpad),
                4 if a > 0.0 => Event::Zoom(a),
                5 => Event::PointerGone,
                _ => return None,
            })
        })
        .collect()
}

type Raw = *mut std::ffi::c_void;
/// A character, or -1 to erase one, -2 for Enter, -3 for Back.
#[unsafe(no_mangle)]
extern "system" fn Java_io_github_itzaayush_cutkala_MainActivity_nativeTyped(_: Raw, _: Raw, code: i32) {
    match code {
        -1 => typed(Typed::Erase),
        -2 => typed(Typed::Enter),
        -3 => typed(Typed::Back),
        c => {
            if let Some(c) = u32::try_from(c).ok().and_then(char::from_u32) {
                typed(Typed::Text(c));
            }
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_itzaayush_cutkala_MainActivity_nativeInsets(_: Raw, _: Raw, left: i32, top: i32, right: i32, bottom: i32) {
    for (to, v) in INSETS.iter().zip([left, top, right, bottom]) {
        to.store(v.max(0), Relaxed);
    }
    wake();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_itzaayush_cutkala_MainActivity_nativeMouse(_: Raw, _: Raw, what: i32, x: f32, y: f32, a: f32, b: f32) {
    MOUSE.lock().unwrap_or_else(PoisonError::into_inner).push((what, [x, y, a, b]));
    wake();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_itzaayush_cutkala_MainActivity_nativeLeft(_: Raw, _: Raw) {
    LEFT.store(true, Relaxed);
    wake();
    // one more frame, for the sound to stop and the last changes to be kept
    let since = std::time::Instant::now();
    while LEFT.load(Relaxed) && since.elapsed().as_millis() < 400 {
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_itzaayush_cutkala_MainActivity_nativeKeyboard(_: Raw, _: Raw, height: i32) {
    KEYBOARD.store(height.max(0), Relaxed);
    wake();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_itzaayush_cutkala_MainActivity_nativeOpened(_: Raw, _: Raw) {
    OPENED.store(true, Relaxed);
    wake();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_itzaayush_cutkala_MainActivity_nativePicked(_: Raw, _: Raw) {
    PICKED.store(true, Relaxed);
    wake();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_itzaayush_cutkala_MainActivity_nativeAnswered(_: Raw, _: Raw, button: i32) {
    ANSWERED.store(button, Relaxed);
    wake();
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_itzaayush_cutkala_MainActivity_nativeCancelExport(_: Raw, _: Raw) {
    crate::exports::CANCEL.store(true, Relaxed);
}