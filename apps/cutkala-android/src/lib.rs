//! Cutkala on Android: the desktop app's engine and interface in a GameActivity.
//!
//! What the desktop app gets from the system comes from here: files and message boxes from
//! Android's own ([`dialogs`]), the on-screen keyboard, permissions, sharing and the export
//! notification from a small Kotlin class ([`java`]), decoding and encoding from the device's chip
//! (`filmcraft_platform::mediacodec`). On other systems this crate is empty.
#![cfg(target_os = "android")]

#[path = "../../filmcraft/src/audio.rs"]
#[allow(dead_code)]
mod audio;
mod dialogs;
mod exports;
#[path = "../../filmcraft/src/gpu_export.rs"]
mod gpu_export;
mod java;

use std::path::PathBuf;

use chrono::TimeZone;
use craft::platform::logs::{AppLogger, Filter, LogNames};
use eframe::egui_wgpu::WgpuSetup;
use filmcraft_engine::Session;
use filmcraft_engine::autosave::{AutosaveConfig, set_data_dir_override};
use filmcraft_ui_egui::FilmcraftApp;
use serde_json::json;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::android::EventLoopBuilderExtAndroid as _;
use winit::platform::android::activity::AndroidApp;
use winit::window::WindowId;

const VERSION: &str = env!("FILMCRAFT_BUILT_VERSION");

#[unsafe(no_mangle)]
#[allow(unsafe_code)] // the entry point's fixed name, which GameActivity looks for
fn android_main(app: AndroidApp) {
    java::set_app(app.clone());
    let data = app.internal_data_path().unwrap_or_else(|| PathBuf::from("/data/local/tmp/cutkala"));
    let _ = set_data_dir_override(data.clone());
    let logger: &'static AppLogger = Box::leak(Box::new(AppLogger::new(LogNames::new("cutkala"), Filter::parse("warn,cutkala*=info,filmcraft*=info"), true)));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
        if let Err(e) = logger.attach_dir(&data.join("Logs")) {
            log::warn!("no log file: {e}");
        }
    }
    craft::platform::logs::crash::install("cutkala", VERSION, Some(data.join("Logs")));
    log::info!("Cutkala {VERSION} on Android, {}", java::device());
    log::info!("hardware decoding: {:?}", filmcraft_platform::register());
    filmcraft_render::matte::register(filmcraft_gpu::PERSON_FINDER);
    gpu_export::register_gpu_frame_renderer();
    let fonts = craft::font_catalog::app::AppFonts { dirs: vec![data.join("Fonts"), "/system/fonts".into(), "/product/fonts".into()], ..Default::default() };
    filmcraft_ui_egui::framework::start_font_catalog(fonts);

    let mut options = eframe::NativeOptions { renderer: eframe::Renderer::Wgpu, ..Default::default() };
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        let usual = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut d = usual(adapter);
            d.required_features |= filmcraft_gpu::optional_features(adapter);
            d
        });
    }
    let started = std::cell::Cell::new(false);
    let creator = |cc: &eframe::CreationContext| {
        let app = create(cc).map(|a| Box::new(a) as Box<dyn eframe::App>);
        started.set(app.is_ok());
        app
    };
    let ran = EventLoop::<eframe::UserEvent>::with_user_event().with_android_app(app).build().and_then(|events| {
        let inner = eframe::create_native("Cutkala", options, Box::new(creator), &events);
        events.run_app(&mut FromTheFirstWindow { inner, window: false })
    });
    // what ends the loop is in the log
    if ran.is_err() || !started.get() {
        let why = ran.err().map_or_else(|| "This device's graphics could not be started.".to_owned(), |e| e.to_string());
        log::error!("Cutkala could not start: {why}");
        craft::platform::logs::crash::record(&why);
        java::fatal(&why);
    }
}

/// Holds window events back until there is a window. Android can report a change of the screen
/// (it is turned, docked, or bars hide) while the app is opening. winit passes that on as an event
/// of its window at once, and eframe takes an event for a window it does not have as the end.
struct FromTheFirstWindow<'a> {
    inner: eframe::EframeWinitApplication<'a>,
    window: bool,
}

impl ApplicationHandler<eframe::UserEvent> for FromTheFirstWindow<'_> {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        self.window = true;
        self.inner.resumed(events);
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.window {
            self.inner.window_event(events, id, event);
        }
    }

    fn new_events(&mut self, events: &ActiveEventLoop, cause: StartCause) {
        self.inner.new_events(events, cause);
    }

    fn user_event(&mut self, events: &ActiveEventLoop, event: eframe::UserEvent) {
        self.inner.user_event(events, event);
    }

    fn device_event(&mut self, events: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        self.inner.device_event(events, id, event);
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        self.inner.about_to_wait(events);
    }

    fn suspended(&mut self, events: &ActiveEventLoop) {
        self.inner.suspended(events);
    }

    fn exiting(&mut self, events: &ActiveEventLoop) {
        self.inner.exiting(events);
    }

    fn memory_warning(&mut self, events: &ActiveEventLoop) {
        self.inner.memory_warning(events);
    }
}

/// The text field that is typed in, as the last pass left it: its id, and where it is. Only a text
/// field asks for the keyboard: a button or a clip that was pressed has the focus too, and must not.
static FIELD: std::sync::Mutex<Option<(egui::Id, egui::Rect)>> = std::sync::Mutex::new(None);

/// Only [`java::keyboard`] asks for a keyboard. egui's own request would open a second one, whose
/// text winit does not pass on.
struct NoKeyboardOfItsOwn;

impl egui::Plugin for NoKeyboardOfItsOwn {
    fn debug_name(&self) -> &'static str {
        "cutkala-keyboard"
    }

    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        let field = output.platform_output.ime.take().map(|ime| (ime.owner, ime.rect));
        *FIELD.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = field;
    }
}

/// The app, with what Android asks of it between frames.
struct Shell {
    app: FilmcraftApp,
    dialogs: dialogs::Dialogs,
    exports: exports::Exports,
    /// The field that is typed in.
    field: Option<egui::Id>,
    /// Where it was drawn last.
    field_at: Option<egui::Rect>,
    /// How far the keyboard pushes everything up.
    slid: f32,
    /// Frames drawn, up to three.
    frames: u8,
}

fn create(cc: &eframe::CreationContext) -> Result<Shell, Box<dyn std::error::Error + Send + Sync>> {
    java::set_context(cc.egui_ctx.clone());
    let wake = cc.egui_ctx.clone();
    let (files, panels) = craft::dialogs::service::FileService::new(craft::host::Wake::new(move || wake.request_repaint()));
    let services = filmcraft_ui_egui::framework::HostServices {
        files: std::sync::Arc::new(files),
        clipboard: craft::platform::clipboard::Clipboard::new(java::JavaClipboard),
    };
    let frame = craft::window::policy::decide_for_family(
        craft::window::Prefix::new("FILMCRAFT"),
        craft::host::target::Backend::from_env(),
        // no window buttons: Android has its own ways out of an app
        craft::window::policy::TitleBarPref::System,
        craft::window::policy::CaptionFamily::Windows,
    );
    filmcraft_ui_egui::framework::install_with_links(&cc.egui_ctx, filmcraft_ui_egui::os_window::app_id(), services, frame, Some(std::sync::Arc::new(java::open_link))).map_err(|e| format!("the interface could not be installed: {e}"))?;
    let mut session = Session::default();
    if let Some(dir) = filmcraft_engine::autosave::default_data_dir() {
        let mut cfg = AutosaveConfig::new(dir);
        cfg.local_offset = |unix| chrono::Local.timestamp_opt(unix, 0).single().map_or(0, |d| d.offset().local_minus_utc());
        if let Err(e) = session.start_autosave(cfg) {
            log::warn!("auto-save and crash recovery unavailable: {e}");
        }
    }
    session.memory_probe = Some(filmcraft_platform::memory::available_physical_memory);
    let mut app = FilmcraftApp::new(session, &cc.egui_ctx).with_file_panels(panels);
    app.disable_updates();
    app.touch.buzz = Some(Box::new(java::buzz));
    app.touch.host = filmcraft_ui_egui::touch::device::Host {
        about: java::device(),
        heat: Some(Box::new(java::heat)),
        battery: Some(Box::new(java::battery)),
        screen_rates: java::screen_rates(),
        screen_rate: Some(Box::new(java::screen_rate)),
        share: Some(Box::new(java::share)),
    };
    app.show_home_without_project();
    // after the framework's plugins, which fill the request in
    cc.egui_ctx.add_plugin(NoKeyboardOfItsOwn);
    if let Some(rs) = cc.wgpu_render_state.clone() {
        log::info!("graphics: {:?}", rs.adapter.get_info());
        app.set_wgpu(rs);
    }
    app.audio = Some(Box::new(audio::CpalOut::new()));
    let rate = app.session.active_sequence().map(|q| q.settings.sample_rate);
    app.scrub_out = Some(Box::new(audio::CpalScrubOut::new(&app.session.prefs.audio_hardware, rate)));
    #[cfg(feature = "emulator")]
    {
        app = control(app, &cc.egui_ctx);
    }
    Ok(Shell { app, dialogs: dialogs::Dialogs::default(), exports: exports::Exports::default(), field: None, field_at: None, slid: 0.0, frames: 0 })
}

#[cfg(feature = "emulator")]
fn control(app: FilmcraftApp, ctx: &egui::Context) -> FilmcraftApp {
    use craft::automation::{args::ControlOptions, server};
    use craft::ui::runtime::windows::WindowHost;
    // the token is this build's own, given by the workflow that also makes the calls
    let options = ControlOptions { port: Some(7878), token: option_env!("CUTKALA_CONTROL_TOKEN").map(str::to_owned), ..Default::default() };
    match options.given_server_token().map_err(|e| format!("{e:?}")).and_then(|t| server::listen(7878, t, WindowHost::of(ctx)).map_err(|e| e.to_string())) {
        Ok((rx, listening)) => {
            log::info!("control server listening on 127.0.0.1:7878");
            app.with_control(rx).with_control_listener(listening)
        }
        Err(e) => {
            log::error!("no control server: {e}");
            app
        }
    }
}

impl eframe::App for Shell {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // what the cameras, the round corners, the gesture bar and the keyboard cover
        let scale = ctx.pixels_per_point().max(0.1);
        let [left, top, right, bottom] = java::insets().map(|px| px as f32 / scale);
        let side = |v: f32| v.round().clamp(0.0, 4000.0);
        if let Some(screen) = &mut raw.screen_rect {
            let line = screen.bottom() - java::keyboard_height() as f32 / scale;
            self.slid = match self.field_at.filter(|_| line < screen.bottom()) {
                Some(field) => filmcraft_ui_egui::touch::slide_for(field, line, self.slid),
                None => 0.0,
            };
            let free = egui::Rect::from_min_max(screen.min + egui::vec2(side(left), side(top)), screen.max - egui::vec2(side(right), side(bottom)));
            if free.width() > 50.0 && free.height() > 50.0 {
                *screen = free.translate(egui::vec2(0.0, -self.slid));
            }
        }
        raw.safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32::ZERO));
        raw.events.extend(java::take_typed());
        raw.events.extend(java::take_mouse(scale, ctx.input(|i| i.modifiers)));
        self.app.raw_input_hook(ctx, raw);
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Some(path) = java::take_opened() {
            if let Err(e) = self.app.session.execute("file.open", json!({ "path": path })) {
                self.app.status(e.to_string());
            }
        }
        self.app.logic(ctx, frame);
        self.exports.watch(&self.app.session);
        if java::take_back() {
            self.app.touch.sheet = None;
        }
        if java::leaving() {
            if self.app.playback.playing {
                self.app.stop();
            }
            self.app.session.sync_persistence();
            java::left_done();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui, frame);
        let ctx = ui.ctx().clone();
        self.dialogs.run(&ctx);
        let typed = *FIELD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let field = typed.map(|(id, _)| id);
        self.field_at = typed.map(|(_, rect)| rect);
        // the loading screen goes once the editor has drawn itself
        if self.frames < 3 {
            self.frames += 1;
            if self.frames == 3 {
                java::ready();
            }
        }
        // a tap in the field brings a keyboard back that was closed with Back
        let again = field.is_some() && java::keyboard_height() == 0 && ctx.input(|i| i.pointer.any_click());
        if field != self.field || again {
            self.field = field;
            java::keyboard(field.is_some());
        }
    }

    fn on_exit(&mut self) {
        self.app.on_exit();
    }
}