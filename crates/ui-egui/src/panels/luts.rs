//! The LUTs panel: every LUT of the user's library, and the built-in looks, as a small picture of the
//! clip being graded (`filmcraft_engine::lut_library`).
//!
//! One click gives the clip the LUT as its creative look. The pictures are made on a thread of the
//! panel's own, only for the tiles in view and never while the sequence plays: one small frame of the
//! clip as its look receives it (`filmcraft_render::look_preview`), then each LUT on that frame.
//! Automation ids: `luts.search`, `luts.import`, `luts.grid`, `luts.item.<id>` (`luts.item.none` for
//! None), `luts.menu.<action>`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use craft::behavior::{IconId, keyed};
use craft::host::PickRequest;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{ActivateOn, Bind, CollectionEvent, Pad, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::list::ThumbAspect;
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamResult};
use craft::ui::text::TextField;
use craft::ui::tile_grid::{BadgeKind, BadgeSlot, CardText, ColumnRule, GridZoom, Tile, TileBadge, TileGrid, TileStatus};
use egui::{Rect, pos2, vec2};
use filmcraft_color::Lut;
use filmcraft_engine::lut_library::{self as library, Entry, Imported};
use filmcraft_engine::panels::Level;
use filmcraft_project::{ClipId, ParamValue, Project, TrackItem};
use filmcraft_render::look_preview::{LookBase, before_look, preview_table};
use filmcraft_render::luts;
use filmcraft_time::Tick;
use serde_json::json;
use web_time::Instant;

use super::command_forms::{self, Accepted, FormOwner};
use crate::FilmcraftApp;
use crate::scope_worker::{Done, ScopeWorker};

/// The longer side of the pictures, about.
const SIDE: usize = 160;
/// How long the playhead and the clip's corrections rest before the pictures follow them.
const SETTLE: Duration = Duration::from_millis(250);
/// Parsed LUTs and textures kept, beyond which those not in view go.
const KEPT_TABLES: usize = 64;
const KEPT_PICTURES: usize = 300;

/// The panel's state between frames.
#[derive(Default)]
pub struct LutGallery {
    search: String,
    worker: Option<ScopeWorker>,
    /// Tells the jobs still waiting that the sequence plays.
    playing: Arc<AtomicBool>,
    tables: Arc<Mutex<HashMap<u64, Arc<Lut>>>>,
    /// The library as last read, and when its folder had last changed.
    folder: Option<(PathBuf, Option<SystemTime>)>,
    library: Vec<Entry>,
    favourites: BTreeSet<String>,
    /// The base frame waited for, and since when.
    asked: Option<(u64, Instant)>,
    pictures: HashMap<String, (u64, Result<egui::TextureHandle, String>)>,
    imports: u64,
    importing: bool,
}

/// The clip's frame, `None` when it has no picture.
struct Base(Option<LookBase>);
struct Shown(Result<egui::ColorImage, String>);

/// Where a tile's LUT comes from.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Source {
    None,
    File(PathBuf, u64, u128),
    /// A built-in or project LUT.
    Reference(String),
}

struct Item {
    /// What `lutLibrary.apply` takes.
    id: String,
    name: String,
    favourite: bool,
    source: Source,
}

fn hash_of(v: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// The clip to grade: the selected one, else the top one under the playhead.
fn target(app: &FilmcraftApp) -> Option<(ClipId, TrackItem)> {
    super::lumetri::selected(app).or_else(|| {
        let t = app.session.playhead();
        let tracks = &app.session.active_sequence()?.video_tracks;
        tracks.iter().rev().find_map(|track| track.item_at(t).filter(|it| it.enabled)).map(|it| (it.id, it.clone()))
    })
}

/// The tile that stands for the LUT `reference` of a clip: its file in the library, when it has one.
fn tile_of(project: &Project, library: &[Entry], reference: &str) -> String {
    let lut = reference.strip_prefix("lib:").and_then(|id| project.luts.iter().find(|l| l.id == id));
    let same = |e: &&Entry| {
        lut.is_some_and(|l| l.source_path.as_deref().is_some_and(|p| e.path == PathBuf::from(p)) || (l.name == e.name && l.text.len() as u64 == e.bytes))
    };
    library.iter().find(same).map_or_else(|| reference.to_string(), |e| e.id.clone())
}

fn looks() -> impl Iterator<Item = &'static luts::Builtin> {
    luts::builtins().iter().filter(|b| b.id.starts_with("look-"))
}

impl LutGallery {
    /// Read the library again when its folder changed.
    fn refresh(&mut self, app: &FilmcraftApp) {
        let folder = library::folder(&app.session).map(|f| {
            let changed = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
            (f, changed)
        });
        if folder != self.folder {
            self.library = folder.as_ref().map(|(f, _)| library::list(f)).unwrap_or_default();
            self.favourites = folder.as_ref().map(|(f, _)| library::favourites(f)).unwrap_or_default();
            self.folder = folder;
        }
    }

    /// The tiles: None, the favourites, the library, the built-in looks. `used` is a LUT to show even
    /// when it is only in the project.
    fn items(&self, app: &FilmcraftApp, used: &str) -> Vec<Item> {
        let mut items: Vec<Item> = self
            .library
            .iter()
            .map(|e| Item { id: e.id.clone(), name: e.name.clone(), favourite: e.favourite, source: Source::File(e.path.clone(), e.bytes, e.modified) })
            .collect();
        if used.starts_with("lib:") {
            items.push(Item { id: used.into(), name: luts::label(Some(&app.session.project), used), favourite: false, source: Source::Reference(used.into()) });
        }
        items.extend(looks().map(|b| {
            let id = format!("builtin:{}", b.id);
            Item { name: crate::i18n::t(&b.label).to_string(), favourite: self.favourites.contains(&id), source: Source::Reference(id.clone()), id }
        }));
        items.sort_by_key(|i| !i.favourite);
        let filter = self.search.trim();
        items.retain(|i| filter.is_empty() || crate::i18n::matches_query(&i.name, filter));
        items.insert(0, Item { id: String::new(), name: tl!("None").to_string(), favourite: false, source: Source::None });
        items
    }

    /// The clip's frame for the pictures: the newest there is, while a new one is asked for once
    /// the playhead and the corrections have come to rest.
    fn base(&mut self, app: &FilmcraftApp, ctx: &egui::Context, clip: ClipId, it: &TrackItem) -> Option<(u64, Done)> {
        let (seq_id, seq) = (app.session.state.active_sequence?, app.session.active_sequence()?);
        let t = app.session.playhead().clamp(it.start, (it.end() - Tick(1)).max(it.start));
        let grade = format!("{:?} {:?}", before_look(it), seq.settings.color);
        let shows = (it.item, app.item_revision(it.item), it.source_time_at(t), it.effect_time_at(t));
        let key = hash_of((app.session.document_epoch, seq_id, clip, shows, grade));
        let worker = self.worker.get_or_insert_with(ScopeWorker::new);
        let newest = worker.result("base");
        if newest.as_ref().is_some_and(|(k, _)| *k == key) || app.playback.playing {
            return newest;
        }
        let now = Instant::now();
        let since = match self.asked {
            Some((k, since)) if k == key => since,
            _ => self.asked.insert((key, now)).1,
        };
        let rested = now.duration_since(since);
        if newest.is_some() && rested < SETTLE {
            ctx.request_repaint_after(SETTLE - rested);
            return newest;
        }
        let (project, pool, services, playing) = (app.session.project.clone(), app.session.media.clone(), app.session.services.clone(), self.playing.clone());
        worker.submit(ctx, "base", key, move || {
            if playing.load(Ordering::Relaxed) {
                return None;
            }
            let provider = pool.provider(project.clone(), services);
            let base = filmcraft_media::cancel::with_background(true, || LookBase::of(&project, seq_id, clip, t, SIDE, &provider));
            Some(Arc::new(Base(base)) as Done)
        });
        newest
    }

    /// Bring the picture of `item` up to the frame `base`: show it when it is made, else ask for it.
    fn picture(&mut self, app: &FilmcraftApp, ctx: &egui::Context, item: &Item, (base_key, base): &(u64, Done)) {
        let key = hash_of((base_key, &item.source));
        if self.pictures.get(&item.id).is_some_and(|(k, _)| *k == key) {
            return;
        }
        let Some(worker) = &self.worker else { return };
        let slot = format!("lut:{}", item.id);
        if let Some((k, done)) = worker.result(&slot)
            && k == key
            && let Some(Shown(made)) = done.downcast_ref()
        {
            let picture = made.clone().map(|image| ctx.load_texture(&slot, image, egui::TextureOptions::LINEAR));
            self.pictures.insert(item.id.clone(), (key, picture));
            ctx.request_repaint();
            return;
        }
        if app.playback.playing {
            return;
        }
        let (source, base, playing, tables) = (item.source.clone(), base.clone(), self.playing.clone(), self.tables.clone());
        let (project, epoch) = (app.session.project.clone(), app.session.document_epoch);
        worker.submit(ctx, &slot, key, move || {
            if playing.load(Ordering::Relaxed) {
                return None;
            }
            let Some(Base(Some(base))) = base.downcast_ref::<Base>() else { return None };
            let shown = table(&tables, &source, &project, epoch).map(|lut| {
                let (w, h, px) = base.with_look(lut);
                egui::ColorImage::from_rgba_unmultiplied([w, h], &px)
            });
            Some(Arc::new(Shown(shown)) as Done)
        });
    }

    /// How many pictures of the clip are made (tests).
    pub fn pictures(&self) -> usize {
        self.pictures.values().filter(|(_, p)| p.is_ok()).count()
    }

    /// Pieces of background work done so far (tests).
    pub fn jobs(&self) -> u64 {
        self.worker.as_ref().map_or(0, ScopeWorker::ran)
    }

    /// Import `paths` on the panel's thread.
    fn import(&mut self, ctx: &egui::Context, paths: Vec<String>) {
        let Some((folder, _)) = self.folder.clone().filter(|_| !paths.is_empty()) else { return };
        self.imports += 1;
        self.importing = true;
        self.worker.get_or_insert_with(ScopeWorker::new).submit(ctx, "import", self.imports, move || Some(Arc::new(library::import(&folder, &paths)) as Done));
    }

    /// Say what an import did, once it is done.
    fn finish_import(&mut self, app: &mut FilmcraftApp) {
        let Some((key, done)) = self.worker.as_ref().filter(|_| self.importing).and_then(|w| w.result("import")) else {
            // an import that broke down leaves no result
            self.importing &= self.worker.as_ref().is_some_and(|w| w.busy("import"));
            return;
        };
        if key != self.imports {
            return;
        }
        self.importing = false;
        let Some(done) = done.downcast_ref::<Imported>() else { return };
        for (file, reason) in &done.skipped {
            app.session.log.push(Level::Warning, "lutLibrary.import", format!("{file}: {reason}"));
        }
        let mut said = match done.added.len() {
            0 if !done.known.is_empty() => tl!("These LUTs are in the library already.").to_string(),
            0 => tl!("No LUT was imported.").to_string(),
            1 => tl!("1 LUT imported.").to_string(),
            n => tlf!("{n} LUTs imported.", n = n),
        };
        if let Some((file, reason)) = done.skipped.first() {
            said.push(' ');
            said += &match done.skipped.len() {
                1 => tlf!("Skipped {file}: {reason}.", file = file, reason = reason),
                n => tlf!("Skipped {n} files, the first {file}: {reason}. The Events panel lists them all.", n = n, file = file, reason = reason),
            };
        }
        app.ui.status = said;
    }
}

/// The table of a tile's LUT, parsed once.
fn table(tables: &Mutex<HashMap<u64, Arc<Lut>>>, source: &Source, project: &Project, epoch: u64) -> Result<Option<Arc<Lut>>, String> {
    let key = match source {
        Source::None => return Ok(None),
        Source::File(..) => hash_of(source),
        Source::Reference(_) => hash_of((source, epoch)),
    };
    if let Some(lut) = tables.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
        return Ok(Some(lut.clone()));
    }
    let lut = match source {
        Source::File(path, ..) => Arc::new(preview_table(library::read(path)?)),
        // these have a cache of their own
        Source::Reference(id) => return luts::resolve(Some(project), id).map(Some).ok_or_else(|| tl!("This LUT cannot be read").to_string()),
        Source::None => return Ok(None),
    };
    let mut tables = tables.lock().unwrap_or_else(PoisonError::into_inner);
    if tables.len() >= KEPT_TABLES {
        tables.clear();
    }
    tables.insert(key, lut.clone());
    Ok(Some(lut))
}

pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
    let mut gallery = std::mem::take(&mut app.lut_gallery);
    let mut import = false;
    Stack::new().fill().pad(Pad::Regular).show_at(ui, rect, |ui, _| import = body(&mut gallery, app, ui));
    app.lut_gallery = gallery;
    if import {
        let ctx = ui.ctx().clone();
        app.pick_ui(PickRequest::open_many("LUT").filter(tl!("LUT"), &library::IMPORT_EXTENSIONS), move |app, picked| {
            let paths = picked.paths().iter().map(|p| p.to_string_lossy().into_owned()).collect();
            app.lut_gallery.import(&ctx, paths);
        });
    }
}

/// The panel's content; whether Import was pressed.
fn body(gallery: &mut LutGallery, app: &mut FilmcraftApp, ui: &mut egui::Ui) -> bool {
    gallery.playing.store(app.playback.playing, Ordering::Relaxed);
    gallery.finish_import(app);
    gallery.refresh(app);
    let mut import = false;
    Row::new().fill_width().show(ui, |ui, _| {
        TextField::search(tl!("Search LUTs"), Bind::bound(&mut gallery.search))
            .placeholder(tl!("Search LUTs"))
            .sizing(Sizing::FillWidth)
            .automation_key("luts.search")
            .show(ui);
        import = Button::new(if gallery.importing { tl!("Importing…") } else { tl!("Import…") })
            .tooltip(tl!("Add .cube, .3dl or .xmp files, or a .zip of them, to your LUTs"))
            .enabled(gallery.folder.is_some() && !gallery.importing)
            .automation_key("luts.import")
            .show(ui)
            .clicked();
    });

    let clip = target(app);
    let grade = clip.as_ref().and_then(|(_, it)| it.effects.iter().position(|e| e.effect == "lumetri").map(|at| (at, it.effects[at].clone())));
    let text = |id: &str| match grade.as_ref().and_then(|(_, e)| e.param(id)).map(|p| &p.value) {
        Some(ParamValue::Text(t)) => t.clone(),
        // the Look menu's choice, which applies where there is no look LUT
        Some(ParamValue::Choice(n)) if *n > 0 => looks().nth(*n as usize - 1).map(|b| format!("builtin:{}", b.id)).unwrap_or_default(),
        _ => String::new(),
    };
    let tile = |reference: String| tile_of(&app.session.project, &gallery.library, &reference);
    let look = tile(Some(text("look_lut")).filter(|r| !r.is_empty()).unwrap_or_else(|| text("look")));
    let camera = tile(text("input_lut"));

    match (&clip, &grade) {
        (Some((id, it)), Some((at, e))) if !look.is_empty() => {
            let t = super::effect_controls::effect_time_now(it, app.session.playhead());
            super::lumetri::param_slider(ui, app, (e, t), "look_intensity", tl!("Strength"), None, (*id, *at));
        }
        (Some((_, it)), _) => {
            Text::new(tlf!("Click a LUT to use it on “{name}”", name = it.name)).shade(Shade::Muted).elide(Elide::End).show(ui);
        }
        (None, _) => {
            Text::new(tl!("Select a clip to see your LUTs on it")).shade(Shade::Muted).elide(Elide::End).show(ui);
        }
    }

    let ctx = ui.ctx().clone();
    let base = clip.as_ref().and_then(|(id, it)| gallery.base(app, &ctx, *id, it));
    let frame = base.as_ref().and_then(|(_, b)| b.downcast_ref::<Base>()).and_then(|b| b.0.as_ref());
    let upright = frame.is_some_and(|b| b.size().1 > b.size().0);
    let shape = if upright { 4.0 / 5.0 } else { 16.0 / 9.0 };
    let items = gallery.items(app, &look);
    let source = keyed(&items, |i: &Item| i.id.clone());
    let mut visible = Vec::new();
    let pictures = &gallery.pictures;
    let out = TileGrid::new(tl!("LUTs"))
        .automation_key("luts.grid")
        .aspect(shape)
        .zoom(GridZoom::Fixed(1.0))
        .column_rule(ColumnRule::FillRow)
        .card()
        .card_text(CardText::Library)
        .select(SelectMode::None)
        .activate(ActivateOn::Click)
        .current(clip.is_some().then(|| look.clone()))
        .show_items(ui, &source, &mut |_, cx| {
            let item = &items[cx.at];
            visible.push(cx.at);
            let key = if item.id.is_empty() { "none" } else { &item.id };
            let mut tile = Tile::new(item.name.clone()).automation_key(format!("luts.item.{key}")).tooltip(item.name.clone());
            if clip.is_some() && item.id == look {
                tile = tile.badge(TileBadge::new(BadgeSlot::EndTop, BadgeKind::Text(tl!("In use").into()), Tone::Accent, None).keyed("used"));
            } else if !camera.is_empty() && item.id == camera {
                tile = tile.badge(TileBadge::new(
                    BadgeSlot::EndTop,
                    BadgeKind::Text(tl!("Camera").into()),
                    Tone::Neutral,
                    Some(tl!("This clip's camera LUT").into()),
                ));
            }
            if item.favourite {
                let star = BadgeKind::Glyph(IconId::new("star_filled"));
                tile = tile.badge(TileBadge::new(BadgeSlot::StartTop, star, Tone::Neutral, Some(tl!("Favourite").into())).keyed("favourite"));
            }
            match pictures.get(&item.id).filter(|_| frame.is_some()) {
                Some((_, Ok(texture))) => {
                    let (id, size) = (texture.id(), texture.size_vec2());
                    tile.thumb(ThumbAspect::from_ratio(shape), move |cx, rect| {
                        // the middle of the picture, as much as the tile's shape shows
                        let scale = (rect.width() / size.x).max(rect.height() / size.y);
                        let part = vec2(rect.width() / size.x, rect.height() / size.y) / scale;
                        cx.picture(id, rect, Rect::from_center_size(pos2(0.5, 0.5), part), 0.0);
                    })
                }
                Some((_, Err(reason))) => tile.status(TileStatus::Failed).status_tip(reason.clone().into()),
                None => tile,
            }
        });

    if let (Some(base), Some(_)) = (&base, frame) {
        for item in visible.iter().filter_map(|at| items.get(*at)) {
            gallery.picture(app, &ctx, item, base);
        }
    }
    if gallery.pictures.len() > KEPT_PICTURES {
        let seen: HashSet<&str> = visible.iter().filter_map(|at| items.get(*at)).map(|i| i.id.as_str()).collect();
        gallery.pictures.retain(|id, _| seen.contains(id.as_str()));
    }

    let clip = clip.map(|(id, _)| id);
    if let Some(request) = &out.response.menu
        && let Some(item) = items.iter().find(|i| i.id == request.key)
    {
        menu(app, ui, &out.response.response, item, clip, item.id == camera && !camera.is_empty());
    }
    for event in out.response.events {
        if let CollectionEvent::Activate(id) = event {
            match clip {
                Some(clip) if id != look => run(app, "lutLibrary.apply", json!({"id": id, "clip": clip.0})),
                Some(_) => {}
                None => app.ui.status = tl!("Select a clip to give it a LUT").to_string(),
            }
        }
    }
    import
}

fn run(app: &mut FilmcraftApp, command: &str, params: serde_json::Value) {
    if let Err(e) = app.session.execute(command, params) {
        app.ui.status = e.to_string();
    }
}

struct DeleteLut(String);

impl FormOwner for DeleteLut {
    fn accept(&mut self, app: &mut FilmcraftApp, _: &egui::Context, _: &ParamResult) -> Accepted {
        run(app, "lutLibrary.remove", json!({"id": self.0}));
        Accepted::Close
    }
}

/// Ask before the file of a library LUT goes, with how many clips of the project use it.
fn ask_to_delete(app: &mut FilmcraftApp, ctx: &egui::Context, item: &Item) {
    let entry = library::folder(&app.session).and_then(|f| library::list(&f).into_iter().find(|e| e.id == item.id));
    let used = entry.map_or(0, |e| library::clips_using(&app.session.project, &e));
    let question = tlf!("Delete “{name}” from your LUTs?", name = item.name);
    let effect = match used {
        0 => tl!("No clip in this project uses it.").to_string(),
        1 => tl!("1 clip in this project uses it and keeps its look: the project has its own copy.").to_string(),
        n => tlf!("{n} clips in this project use it and keep their look: the project has its own copy.", n = n),
    };
    let form = HostedParamDialog::command(ctx, "deleteLut", DialogFields::new(), move |fields| {
        let rows = vec![Param::read_only_text("question", "", question.clone()), Param::read_only_text("used", "", effect.clone())];
        ParamDialog::command("deleteLut", tl!("Delete LUT"), rows)
            .ok_label(tl!("Delete").into())
            .values(Bind::bound(fields))
            .shaped(command_forms::width(command_forms::CLIP_DIALOG))
    });
    if let Err(e) = command_forms::open(app, ctx, form, Box::new(DeleteLut(item.id.clone()))) {
        app.ui.status = e;
    }
}

fn menu(app: &mut FilmcraftApp, ui: &mut egui::Ui, response: &egui::Response, item: &Item, clip: Option<ClipId>, camera: bool) {
    let mut picked = None;
    Menu::context(tl!("LUT menu"), response).show(ui, |ui, _| {
        let mut entry = |ui: &mut egui::Ui, label: &str, action: &'static str, enabled: bool| {
            if MenuItem::new(label.to_string()).enabled(enabled).automation_key(format!("luts.menu.{action}")).show(ui).ran {
                picked = Some(action);
            }
        };
        entry(ui, tl!("Use as Creative Look"), "look", clip.is_some());
        if camera {
            entry(ui, tl!("Remove as Camera LUT"), "noCamera", clip.is_some());
        } else {
            entry(ui, if item.id.is_empty() { tl!("No Camera LUT") } else { tl!("Use as Camera LUT") }, "camera", clip.is_some());
        }
        if matches!(item.source, Source::File(..)) || item.id.starts_with("builtin:") {
            entry(ui, if item.favourite { tl!("Remove from Favourites") } else { tl!("Add to Favourites") }, "favourite", true);
        }
        if matches!(item.source, Source::File(..)) {
            entry(ui, tl!("Delete from Library…"), "remove", true);
        }
    });
    let clip = clip.map(|c| c.0);
    match picked {
        Some("look") => run(app, "lutLibrary.apply", json!({"id": item.id, "clip": clip})),
        Some("camera") => run(app, "lutLibrary.apply", json!({"id": item.id, "clip": clip, "as": "input"})),
        Some("noCamera") => run(app, "lutLibrary.apply", json!({"id": "", "clip": clip, "as": "input"})),
        Some("favourite") => run(app, "lutLibrary.setFavourite", json!({"id": item.id, "on": !item.favourite})),
        Some("remove") => ask_to_delete(app, ui.ctx(), item),
        _ => {}
    }
}
