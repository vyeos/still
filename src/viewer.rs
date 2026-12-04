use std::cell::Cell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{prelude::*, *};
use image::{DynamicImage, ImageFormat};

use crate::crop::{self, Aspect, Handle, Rect};
use crate::document::{self, Edit, Picture};
use crate::theme::{self, MONO_FONT, UI_FONT};
use crate::ui::{self, brand_mark, ghost_button, icon_button, kbd, label, primary_button, tip};

actions!(
    viewer,
    [
        Open,
        Prev,
        Next,
        ZoomIn,
        ZoomOut,
        ZoomFit,
        ZoomActual,
        RotateCw,
        RotateCcw,
        Undo,
        Save,
        ToggleCrop,
        ApplyCrop,
        CycleAspect,
        SwapAspect,
        ToggleFullscreen,
        Escape,
        ToggleHelp,
        Quit,
    ]
);

const OPEN_KEYS: &str = if cfg!(target_os = "macos") { "Cmd O" } else { "Ctrl O" };
const SAVE_KEYS: &str = if cfg!(target_os = "macos") { "Cmd S" } else { "Ctrl S" };
const UNDO_KEYS: &str = if cfg!(target_os = "macos") { "Cmd Z" } else { "Ctrl Z" };
const FORMATS: &str = "PNG  JPEG  GIF  WEBP  BMP  TIFF  ICO";

/// Zoom stops for the keyboard and buttons, in device pixels per image pixel.
/// "Fit" is added to these at run time.
const ZOOM_STEPS: [f32; 18] =
    [0.05, 0.1, 0.125, 0.25, 1. / 3., 0.5, 2. / 3., 1., 1.5, 2., 3., 4., 6., 8., 12., 16., 24., 32.];
const MAX_ZOOM: f32 = 32.;
/// Zoom per mouse-wheel notch.
const WHEEL_ZOOM: f32 = 1.2;
const CHROME_HIDE_AFTER: Duration = Duration::from_millis(2200);

/// (key, description) pairs shown in the shortcuts panel, grouped.
const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    (
        "Browse",
        &[("Left / Right", "Previous / next image"), (OPEN_KEYS, "Open file"), (SAVE_KEYS, "Save a copy")],
    ),
    ("Edit", &[("R / Shift R", "Rotate right / left"), (UNDO_KEYS, "Undo")]),
    (
        "Crop",
        &[
            ("C", "Crop"),
            ("Drag", "Move, resize or redraw"),
            ("A", "Next aspect ratio"),
            ("X", "Portrait / landscape"),
            ("Enter", "Apply"),
            ("Esc", "Cancel"),
        ],
    ),
    (
        "View",
        &[
            ("+ / -", "Zoom in / out"),
            ("Wheel", "Zoom at the pointer"),
            ("Drag", "Pan a zoomed image"),
            ("0", "Fit to window"),
            ("1", "Actual size"),
            ("Double-click", "Fit / actual size"),
            ("F / F11", "Full screen"),
            ("?", "This panel"),
        ],
    ),
];

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Viewer");
    cx.bind_keys([
        KeyBinding::new("secondary-o", Open, ctx),
        KeyBinding::new("left", Prev, ctx),
        KeyBinding::new("right", Next, ctx),
        KeyBinding::new("pageup", Prev, ctx),
        KeyBinding::new("pagedown", Next, ctx),
        KeyBinding::new("=", ZoomIn, ctx),
        KeyBinding::new("+", ZoomIn, ctx),
        KeyBinding::new("shift-=", ZoomIn, ctx),
        KeyBinding::new("secondary-=", ZoomIn, ctx),
        KeyBinding::new("-", ZoomOut, ctx),
        KeyBinding::new("secondary--", ZoomOut, ctx),
        KeyBinding::new("0", ZoomFit, ctx),
        KeyBinding::new("secondary-0", ZoomFit, ctx),
        KeyBinding::new("1", ZoomActual, ctx),
        KeyBinding::new("r", RotateCw, ctx),
        KeyBinding::new("shift-r", RotateCcw, ctx),
        KeyBinding::new("secondary-z", Undo, ctx),
        KeyBinding::new("secondary-s", Save, ctx),
        KeyBinding::new("secondary-shift-s", Save, ctx),
        KeyBinding::new("c", ToggleCrop, ctx),
        KeyBinding::new("enter", ApplyCrop, Some("Crop")),
        KeyBinding::new("a", CycleAspect, Some("Crop")),
        KeyBinding::new("x", SwapAspect, Some("Crop")),
        KeyBinding::new("f", ToggleFullscreen, ctx),
        KeyBinding::new("f11", ToggleFullscreen, ctx),
        KeyBinding::new("alt-enter", ToggleFullscreen, ctx),
        KeyBinding::new("escape", Escape, ctx),
        KeyBinding::new("shift-/", ToggleHelp, ctx),
        KeyBinding::new("?", ToggleHelp, ctx),
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-w", Quit, None),
    ]);
}

enum Status {
    Idle,
    Loading,
    Error(String),
    Ready,
}

/// The image on screen and what is known about its file.
struct Doc {
    path: PathBuf,
    /// The image as it is on disk; undo replays `edits` on it.
    original: Arc<DynamicImage>,
    picture: Picture,
    edits: Vec<Edit>,
    format: Option<ImageFormat>,
    bytes: u64,
}

impl Doc {
    fn new(path: PathBuf, picture: Picture, format: Option<ImageFormat>, bytes: u64) -> Self {
        Self { path, original: picture.image.clone(), picture, edits: Vec::new(), format, bytes }
    }
}

/// Pixel work done in the background, one job at a time, in order.
#[derive(Clone, Copy)]
enum Job {
    Apply(Edit),
    Undo,
}

#[derive(Clone, Copy)]
enum Drag {
    Pan { from: Point<Pixels>, start: (f32, f32) },
    /// Moving or resizing the crop rectangle.
    Crop { handle: Handle, start: Rect, from: Point<Pixels> },
    /// Drawing a new crop rectangle from a corner, in image pixels.
    CropNew { anchor: (f32, f32) },
}

/// Crop mode: the rectangle (image pixels) and how it is constrained.
#[derive(Clone, Copy)]
struct CropState {
    rect: Rect,
    aspect: Aspect,
    portrait: bool,
}

impl CropState {
    fn ratio(&self, bounds: (f32, f32)) -> Option<f32> {
        self.aspect.ratio(self.portrait, bounds)
    }
}

/// How far from a crop edge or corner (logical pixels) the pointer still grabs it.
const HANDLE_REACH: f32 = 10.;
/// Space around the image in crop mode, so handles at the edges stay reachable.
const CROP_INSET: f32 = 28.;

fn to_f32(p: Point<Pixels>) -> (f32, f32) {
    (f32::from(p.x), f32::from(p.y))
}

/// A crop rectangle in image pixels, placed over the image's on-screen rect.
fn crop_to_screen(rect: Rect, image: Bounds<Pixels>, bounds: (f32, f32)) -> Rect {
    let scale = f32::from(image.size.width) / bounds.0.max(1.);
    Rect::new(
        f32::from(image.origin.x) + rect.x * scale,
        f32::from(image.origin.y) + rect.y * scale,
        rect.w * scale,
        rect.h * scale,
    )
}

/// The crop overlay: the image dimmed outside the crop, a hairline frame in the
/// accent, rule-of-thirds guides, and square handles at corners and edge midpoints.
fn paint_crop(window: &mut Window, image: Bounds<Pixels>, crop: Rect) {
    let b = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w.max(0.)), px(h.max(0.))));
    let (ix, iy) = to_f32(image.origin);
    let (iw, ih) = (f32::from(image.size.width), f32::from(image.size.height));
    let shade = theme::crop_shade();
    window.paint_quad(fill(b(ix, iy, iw, crop.y - iy), shade));
    window.paint_quad(fill(b(ix, crop.bottom(), iw, iy + ih - crop.bottom()), shade));
    window.paint_quad(fill(b(ix, crop.y, crop.x - ix, crop.h), shade));
    window.paint_quad(fill(b(crop.right(), crop.y, ix + iw - crop.right(), crop.h), shade));

    let guide = theme::text().opacity(0.28);
    for i in 1..3 {
        let t = i as f32 / 3.;
        window.paint_quad(fill(b(crop.x + crop.w * t, crop.y, 1., crop.h), guide));
        window.paint_quad(fill(b(crop.x, crop.y + crop.h * t, crop.w, 1.), guide));
    }
    window.paint_quad(outline(b(crop.x, crop.y, crop.w, crop.h), theme::accent(), BorderStyle::Solid));

    const HANDLE: f32 = 8.;
    let (cx, cy) = crop.center();
    for (x, y) in [
        (crop.x, crop.y),
        (cx, crop.y),
        (crop.right(), crop.y),
        (crop.x, cy),
        (crop.right(), cy),
        (crop.x, crop.bottom()),
        (cx, crop.bottom()),
        (crop.right(), crop.bottom()),
    ] {
        window.paint_quad(quad(
            b(x - HANDLE / 2., y - HANDLE / 2., HANDLE, HANDLE),
            px(0.),
            theme::accent(),
            px(1.),
            theme::stage(),
            BorderStyle::Solid,
        ));
    }
}

/// A screen point in image pixels, clamped to the image.
fn screen_to_image(point: Point<Pixels>, image: Bounds<Pixels>, bounds: (f32, f32)) -> (f32, f32) {
    let scale = bounds.0 / f32::from(image.size.width).max(1.);
    let x = (f32::from(point.x - image.origin.x) * scale).clamp(0., bounds.0);
    let y = (f32::from(point.y - image.origin.y) * scale).clamp(0., bounds.1);
    (x, y)
}

/// Where the image sits on screen for a given stage and zoom.
#[derive(Clone, Copy)]
struct Layout {
    rect: Bounds<Pixels>,
    /// Device pixels per image pixel.
    zoom: f32,
    fit: f32,
    /// The pan, limited so a zoomed image always covers the stage.
    pan: (f32, f32),
    /// Whether the image is larger than the stage and can be dragged.
    pannable: bool,
}

/// `inset` keeps a margin around a fitted image.
fn layout(
    stage: Bounds<Pixels>,
    image: (u32, u32),
    zoom: Option<f32>,
    pan: (f32, f32),
    scale: f32,
    inset: f32,
) -> Layout {
    let (iw, ih) = (image.0.max(1) as f32, image.1.max(1) as f32);
    let (sw, sh) = (f32::from(stage.size.width).max(1.), f32::from(stage.size.height).max(1.));
    let (fw, fh) = ((sw - 2. * inset).max(1.), (sh - 2. * inset).max(1.));
    // Fit never enlarges: a small image shows at its actual size.
    let fit = (fw * scale / iw).min(fh * scale / ih).min(1.);
    let zoom = zoom.unwrap_or(fit);
    let (w, h) = (iw * zoom / scale, ih * zoom / scale);
    let (max_x, max_y) = (((w - sw) / 2.).max(0.), ((h - sh) / 2.).max(0.));
    let pan = (pan.0.clamp(-max_x, max_x), pan.1.clamp(-max_y, max_y));
    let cx = f32::from(stage.origin.x) + sw / 2. + pan.0;
    let cy = f32::from(stage.origin.y) + sh / 2. + pan.1;
    Layout {
        rect: Bounds::new(point(px(cx - w / 2.), px(cy - h / 2.)), size(px(w), px(h))),
        zoom,
        fit,
        pan,
        pannable: max_x > 0.5 || max_y > 0.5,
    }
}

pub struct Viewer {
    pub focus_handle: FocusHandle,
    title: SharedString,
    window_title: SharedString,
    status: Status,
    doc: Option<Doc>,
    /// Images in the open file's folder, for Left / Right.
    files: Vec<PathBuf>,
    /// The file shown or being opened.
    path: Option<PathBuf>,
    load_gen: usize,
    _load: Option<Task<()>>,
    jobs: VecDeque<Job>,
    running: Option<Task<()>>,
    saving: bool,
    /// Textures no longer shown; freed from the GPU atlas on the next render.
    retired: Vec<Arc<RenderImage>>,

    /// Device pixels per image pixel; `None` fits the image to the window.
    zoom: Option<f32>,
    /// Offset of the image's center from the stage's center, in logical pixels.
    pan: (f32, f32),
    stage: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
    crop: Option<CropState>,
    crop_hover: Option<Handle>,

    help: bool,
    osd: Option<SharedString>,
    osd_gen: usize,
    osd_task: Option<Task<()>>,

    fullscreen: bool,
    chrome_visible: bool,
    chrome_gen: usize,
    controls_hovered: bool,
    hide_task: Option<Task<()>>,
    last_poke: Instant,
}

impl Viewer {
    pub fn new(initial: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut viewer = Self {
            focus_handle: cx.focus_handle(),
            title: SharedString::default(),
            window_title: SharedString::default(),
            status: Status::Idle,
            doc: None,
            files: Vec::new(),
            path: None,
            load_gen: 0,
            _load: None,
            jobs: VecDeque::new(),
            running: None,
            saving: false,
            retired: Vec::new(),
            zoom: None,
            pan: (0., 0.),
            stage: Rc::default(),
            drag: None,
            crop: None,
            crop_hover: None,
            help: false,
            osd: None,
            osd_gen: 0,
            osd_task: None,
            fullscreen: false,
            chrome_visible: true,
            chrome_gen: 0,
            controls_hovered: false,
            hide_task: None,
            last_poke: Instant::now(),
        };
        if let Some(path) = initial {
            viewer.open(path, cx);
        }
        viewer
    }

    // ----- files -----------------------------------------------------------

    /// Opens `path`, decoding it in the background. The previous image stays on
    /// screen until the new one is ready, so stepping through a folder doesn't flash.
    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.title = file_name(&path).into();
        self.path = Some(path.clone());
        self.status = Status::Loading;
        self.help = false;
        self.drag = None;
        self.crop = None;
        self.jobs.clear();
        self.running = None;
        self.load_gen += 1;
        let generation = self.load_gen;
        if self.files.iter().all(|p| p != &path) {
            self.files = document::siblings(&path);
        }

        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { document::decode(&path) }
        });
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |viewer, cx| {
                if viewer.load_gen != generation {
                    return;
                }
                match result {
                    Ok(decoded) => {
                        viewer.set_doc(Some(Doc::new(path, decoded.picture, decoded.format, decoded.bytes)));
                        viewer.status = Status::Ready;
                    }
                    Err(err) => {
                        viewer.set_doc(None);
                        viewer.status = Status::Error(err.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn set_doc(&mut self, doc: Option<Doc>) {
        if let Some(old) = self.doc.take() {
            self.retired.extend(old.picture.levels);
        }
        self.doc = doc;
        self.crop = None;
        self.zoom = None;
        self.pan = (0., 0.);
    }

    fn prompt_open(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |viewer, cx| viewer.open(path, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// The path being shown or loaded.
    fn current_path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn file_index(&self) -> Option<usize> {
        let path = self.current_path()?;
        self.files.iter().position(|p| p == path)
    }

    /// Opens the next (`1`) or previous (`-1`) image in the folder, wrapping around.
    fn step_file(&mut self, direction: isize, cx: &mut Context<Self>) {
        if self.files.len() < 2 {
            return;
        }
        let Some(index) = self.file_index() else { return };
        let len = self.files.len() as isize;
        let next = (index as isize + direction).rem_euclid(len) as usize;
        let path = self.files[next].clone();
        self.open(path, cx);
    }

    // ----- edits -----------------------------------------------------------

    fn busy(&self) -> bool {
        self.running.is_some() || !self.jobs.is_empty()
    }

    fn queue(&mut self, job: Job, cx: &mut Context<Self>) {
        if self.doc.is_none() || !matches!(self.status, Status::Ready) {
            return;
        }
        self.jobs.push_back(job);
        self.run_next_job(cx);
    }

    /// Starts the next queued job unless one is running. Each job starts from the
    /// result of the one before it.
    fn run_next_job(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Some(doc) = self.doc.as_ref() else {
            self.jobs.clear();
            return;
        };
        let Some(job) = self.jobs.pop_front() else { return };
        let generation = self.load_gen;
        let work = match job {
            Job::Apply(edit) => {
                let image = doc.picture.image.clone();
                cx.background_executor().spawn(async move { Picture::new(edit.apply(&image)) })
            }
            Job::Undo => {
                if doc.edits.is_empty() {
                    self.show_osd("Nothing to undo", cx);
                    return self.run_next_job(cx);
                }
                let original = doc.original.clone();
                let edits = doc.edits[..doc.edits.len() - 1].to_vec();
                cx.background_executor().spawn(async move { Picture::new(document::replay(&original, &edits)) })
            }
        };
        self.running = Some(cx.spawn(async move |this, cx| {
            let picture = work.await;
            this.update(cx, |viewer, cx| {
                viewer.running = None;
                if viewer.load_gen == generation {
                    viewer.finish_job(job, picture, cx);
                }
                viewer.run_next_job(cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn finish_job(&mut self, job: Job, picture: Picture, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_mut() else { return };
        let message = match job {
            Job::Apply(edit) => {
                doc.edits.push(edit);
                match edit {
                    Edit::RotateCw | Edit::RotateCcw => None,
                    Edit::Crop { w, h, .. } => Some(format!("Cropped to {w}×{h}")),
                }
            }
            Job::Undo => {
                doc.edits.pop();
                Some("Undone".to_string())
            }
        };
        let old = std::mem::replace(&mut doc.picture, picture);
        let before = (old.image.width() as f32, old.image.height() as f32);
        self.retired.extend(old.levels);
        // A rotation while cropping turns the crop rectangle with the image.
        if let (Some(crop), Job::Apply(edit @ (Edit::RotateCw | Edit::RotateCcw))) = (self.crop.as_mut(), job) {
            crop.rect = if edit == Edit::RotateCw { crop.rect.rotated_cw(before) } else { crop.rect.rotated_ccw(before) };
            crop.portrait = !crop.portrait;
        }
        self.pan = (0., 0.);
        if let Some(message) = message {
            self.show_osd(message, cx);
        }
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        // Undo inside crop mode backs out of the crop first.
        if self.crop.take().is_some() {
            self.drag = None;
            cx.notify();
            return;
        }
        self.queue(Job::Undo, cx);
    }

    // ----- crop ------------------------------------------------------------

    fn image_bounds(&self) -> (f32, f32) {
        self.doc.as_ref().map(|d| d.picture.size()).map(|(w, h)| (w as f32, h as f32)).unwrap_or((1., 1.))
    }

    fn toggle_crop(&mut self, cx: &mut Context<Self>) {
        if self.crop.take().is_some() {
            self.drag = None;
            cx.notify();
            return;
        }
        if self.doc.is_none() || !matches!(self.status, Status::Ready) || self.busy() {
            return;
        }
        let bounds = self.image_bounds();
        self.crop = Some(CropState { rect: Rect::full(bounds), aspect: Aspect::Free, portrait: bounds.1 > bounds.0 });
        self.crop_hover = None;
        self.zoom = None;
        self.pan = (0., 0.);
        cx.notify();
    }

    fn set_crop_rect(&mut self, rect: Rect, cx: &mut Context<Self>) {
        if let Some(crop) = self.crop.as_mut() {
            if crop.rect != rect {
                crop.rect = rect;
                cx.notify();
            }
        }
    }

    fn set_aspect(&mut self, aspect: Aspect, portrait: bool, cx: &mut Context<Self>) {
        let bounds = self.image_bounds();
        let Some(crop) = self.crop.as_mut() else { return };
        crop.aspect = aspect;
        crop.portrait = portrait;
        if let Some(ratio) = crop.ratio(bounds) {
            crop.rect = crop::fit(ratio, crop.rect, bounds);
        }
        cx.notify();
    }

    fn cycle_aspect(&mut self, cx: &mut Context<Self>) {
        if let Some(crop) = self.crop {
            self.set_aspect(crop.aspect.next(), crop.portrait, cx);
        }
    }

    fn swap_aspect(&mut self, cx: &mut Context<Self>) {
        if let Some(crop) = self.crop {
            self.set_aspect(crop.aspect, !crop.portrait, cx);
        }
    }

    fn apply_crop(&mut self, cx: &mut Context<Self>) {
        let Some(crop) = self.crop else { return };
        if self.busy() {
            return;
        }
        let Some(size) = self.doc.as_ref().map(|d| d.picture.size()) else { return };
        let (x, y, w, h) = crop.rect.pixels(size);
        self.crop = None;
        self.drag = None;
        if (x, y, w, h) != (0, 0, size.0, size.1) {
            self.zoom = None;
            self.queue(Job::Apply(Edit::Crop { x, y, w, h }), cx);
        }
        cx.notify();
    }

    fn rotate(&mut self, clockwise: bool, cx: &mut Context<Self>) {
        self.queue(Job::Apply(if clockwise { Edit::RotateCw } else { Edit::RotateCcw }), cx);
    }

    /// Saves the edited image under a new name (or over the file, if picked).
    fn prompt_save(&mut self, cx: &mut Context<Self>) {
        if self.saving || self.busy() {
            return;
        }
        let Some(doc) = self.doc.as_ref() else { return };
        let dir = doc.path.parent().map(Path::to_path_buf).unwrap_or_default();
        let stem = doc.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "image".into());
        let ext = doc.path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "png".into());
        let suggested = format!("{stem}-edited.{ext}");
        let image = doc.picture.image.clone();
        let generation = self.load_gen;
        let target = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else { return };
            this.update(cx, |viewer, cx| {
                viewer.saving = true;
                cx.notify();
            })
            .ok();
            let result = cx
                .background_executor()
                .spawn({
                    let (path, image) = (path.clone(), image.clone());
                    async move { document::save(&image, &path) }
                })
                .await;
            this.update(cx, |viewer, cx| {
                viewer.saving = false;
                match result {
                    Ok(bytes) => viewer.saved(path, image, bytes, generation, cx),
                    Err(err) => viewer.show_osd(format!("Couldn't save: {err}"), cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// After a save, the window shows the new file: its edits are now the original.
    fn saved(&mut self, path: PathBuf, image: Arc<DynamicImage>, bytes: u64, generation: usize, cx: &mut Context<Self>) {
        self.show_osd(format!("Saved {}", file_name(&path)), cx);
        if self.load_gen != generation {
            return;
        }
        let Some(doc) = self.doc.as_mut() else { return };
        if !Arc::ptr_eq(&doc.picture.image, &image) {
            // Edited again while saving: keep those edits, only note the new file.
            return;
        }
        doc.original = image;
        doc.edits.clear();
        doc.format = ImageFormat::from_path(&path).ok();
        doc.bytes = bytes;
        doc.path = path.clone();
        self.title = file_name(&path).into();
        self.files = document::siblings(&path);
        self.path = Some(path);
    }

    // ----- zoom and pan ----------------------------------------------------

    fn layout_now(&self, window: &Window) -> Option<Layout> {
        let doc = self.doc.as_ref()?;
        let inset = if self.crop.is_some() { CROP_INSET } else { 0. };
        Some(layout(self.stage.get(), doc.picture.size(), self.zoom, self.pan, window.scale_factor(), inset))
    }

    /// Zooms to `zoom` (`None` = fit), keeping the image point under `anchor` still.
    fn zoom_to(&mut self, zoom: Option<f32>, anchor: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(before) = self.layout_now(window) else { return };
        let min = before.fit.min(ZOOM_STEPS[0]);
        let target = zoom.map(|z| z.clamp(min, MAX_ZOOM));
        // Within a hair of "fit" is fit, so the view follows the window again.
        let target = target.filter(|z| (z / before.fit - 1.).abs() > 0.02);
        let new_zoom = target.unwrap_or(before.fit);

        let stage = self.stage.get();
        let center = stage.center();
        let anchor = anchor.unwrap_or(center);
        let image_center = before.rect.center();
        let ratio = new_zoom / before.zoom;
        let (ax, ay) = (f32::from(anchor.x), f32::from(anchor.y));
        let new_cx = ax - (ax - f32::from(image_center.x)) * ratio;
        let new_cy = ay - (ay - f32::from(image_center.y)) * ratio;
        self.zoom = target;
        self.pan = (new_cx - f32::from(center.x), new_cy - f32::from(center.y));
        if let Some(after) = self.layout_now(window) {
            self.pan = after.pan;
        }
        cx.notify();
    }

    /// Moves to the next zoom stop in `direction`, counting "fit" as a stop.
    fn step_zoom(&mut self, direction: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.layout_now(window) else { return };
        let stops = ZOOM_STEPS.iter().copied().chain([now.fit]);
        let next = if direction > 0 {
            stops.filter(|z| *z > now.zoom * 1.001).fold(None, |best: Option<f32>, z| Some(best.map_or(z, |b| b.min(z))))
        } else {
            stops.filter(|z| *z < now.zoom / 1.001).fold(None, |best: Option<f32>, z| Some(best.map_or(z, |b| b.max(z))))
        };
        if let Some(next) = next {
            self.zoom_to(Some(next), None, window, cx);
        }
    }

    fn toggle_actual_size(&mut self, anchor: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.layout_now(window) else { return };
        if (now.zoom - 1.).abs() < 0.001 && (now.fit - 1.).abs() > 0.001 {
            self.zoom_to(None, anchor, window, cx);
        } else {
            self.zoom_to(Some(1.), anchor, window, cx);
        }
    }

    // ----- pointer ---------------------------------------------------------

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.layout_now(window) else { return };
        if let Some(crop) = self.crop {
            let bounds = self.image_bounds();
            let screen = crop_to_screen(crop.rect, now.rect, bounds);
            let handle = crop::hit(screen, to_f32(event.position), HANDLE_REACH);
            if event.click_count == 2 && handle == Some(Handle::Move) {
                self.apply_crop(cx);
                return;
            }
            self.drag = Some(match handle {
                Some(handle) => Drag::Crop { handle, start: crop.rect, from: event.position },
                None => Drag::CropNew { anchor: screen_to_image(event.position, now.rect, bounds) },
            });
            cx.notify();
            return;
        }
        if event.click_count == 2 {
            self.toggle_actual_size(Some(event.position), window, cx);
            return;
        }
        if now.pannable {
            self.drag = Some(Drag::Pan { from: event.position, start: now.pan });
            cx.notify();
        }
    }

    fn pointer_moved(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.drag {
            Some(Drag::Pan { from, start }) => {
                let delta = event.position - from;
                self.pan = (start.0 + f32::from(delta.x), start.1 + f32::from(delta.y));
                if let Some(now) = self.layout_now(window) {
                    self.pan = now.pan;
                }
                cx.notify();
            }
            Some(Drag::Crop { handle, start, from }) => {
                let (Some(now), Some(crop)) = (self.layout_now(window), self.crop) else { return };
                let bounds = self.image_bounds();
                // Screen pixels to image pixels.
                let per_px = bounds.0 / f32::from(now.rect.size.width).max(1.);
                let delta = event.position - from;
                let delta = (f32::from(delta.x) * per_px, f32::from(delta.y) * per_px);
                let rect = crop::drag(start, handle, delta, crop.ratio(bounds), bounds);
                self.set_crop_rect(rect, cx);
            }
            Some(Drag::CropNew { anchor }) => {
                let (Some(now), Some(crop)) = (self.layout_now(window), self.crop) else { return };
                let bounds = self.image_bounds();
                let to = screen_to_image(event.position, now.rect, bounds);
                // Ignore the first pixels of travel so a click doesn't collapse the crop.
                let reach = 4. * bounds.0 / f32::from(now.rect.size.width).max(1.);
                if (to.0 - anchor.0).abs() < reach && (to.1 - anchor.1).abs() < reach {
                    return;
                }
                self.set_crop_rect(crop::from_corners(anchor, to, crop.ratio(bounds), bounds), cx);
            }
            None => {
                if let (Some(crop), Some(now)) = (self.crop, self.layout_now(window)) {
                    let screen = crop_to_screen(crop.rect, now.rect, self.image_bounds());
                    let hover = crop::hit(screen, to_f32(event.position), HANDLE_REACH);
                    if hover != self.crop_hover {
                        self.crop_hover = hover;
                        cx.notify();
                    }
                }
            }
        }
        if self.fullscreen && (!self.chrome_visible || self.last_poke.elapsed() > Duration::from_millis(250)) {
            self.reveal_chrome(cx);
        }
    }

    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    fn scrolled(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let notches = match event.delta {
            ScrollDelta::Lines(p) => p.y,
            ScrollDelta::Pixels(p) => f32::from(p.y) / 60.,
        };
        if notches.abs() < 0.01 {
            return;
        }
        let Some(now) = self.layout_now(window) else { return };
        self.zoom_to(Some(now.zoom * WHEEL_ZOOM.powf(notches)), Some(event.position), window, cx);
    }

    // ----- misc ------------------------------------------------------------

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.help {
            self.help = false;
        } else if self.crop.is_some() {
            self.crop = None;
            self.drag = None;
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        cx.notify();
    }

    fn toggle_help(&mut self, cx: &mut Context<Self>) {
        self.help = !self.help;
        cx.notify();
    }

    fn show_osd(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.osd = Some(text.into());
        self.osd_gen += 1;
        let generation = self.osd_gen;
        self.osd_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1200)).await;
            this.update(cx, |viewer, cx| {
                if viewer.osd_gen == generation {
                    viewer.osd = None;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Full screen only: shows the bars and restarts the hide countdown.
    fn reveal_chrome(&mut self, cx: &mut Context<Self>) {
        if !self.fullscreen {
            return;
        }
        if !self.chrome_visible {
            self.chrome_visible = true;
            self.chrome_gen += 1;
            cx.notify();
        }
        self.last_poke = Instant::now();
        self.hide_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHROME_HIDE_AFTER).await;
            this.update(cx, |viewer, cx| {
                let idle = viewer.fullscreen
                    && !viewer.controls_hovered
                    && !viewer.help
                    && viewer.drag.is_none()
                    && viewer.crop.is_none();
                if idle && viewer.chrome_visible {
                    viewer.chrome_visible = false;
                    viewer.chrome_gen += 1;
                    cx.notify();
                }
            })
            .ok();
        }));
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn format_zoom(zoom: f32) -> String {
    let percent = zoom * 100.;
    if percent < 10. { format!("{percent:.1}%") } else { format!("{}%", percent.round()) }
}

// ----- rendering -------------------------------------------------------------

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Textures that were replaced are no longer in the scene being built: free their GPU memory.
        for image in self.retired.drain(..) {
            cx.drop_image(image, Some(window));
        }

        let fullscreen = window.is_fullscreen();
        if fullscreen != self.fullscreen {
            self.fullscreen = fullscreen;
            self.chrome_visible = true;
            self.chrome_gen += 1;
            if fullscreen {
                self.reveal_chrome(cx);
            }
        }

        let title = if self.title.is_empty() { SharedString::from("Glint") } else { self.title.clone() };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }

        let hide_cursor = fullscreen && !self.chrome_visible;
        let this = cx.entity().downgrade();

        div()
            .id("viewer")
            .key_context("Viewer")
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::stage())
            .font_family(UI_FONT)
            .text_size(px(theme::UI_SIZE))
            .text_color(theme::text())
            .when(hide_cursor, |d| d.cursor(CursorStyle::None))
            .on_action(cx.listener(|this, _: &Open, _, cx| this.prompt_open(cx)))
            .on_action(cx.listener(|this, _: &Prev, _, cx| this.step_file(-1, cx)))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.step_file(1, cx)))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| this.step_zoom(1, window, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| this.step_zoom(-1, window, cx)))
            .on_action(cx.listener(|this, _: &ZoomFit, window, cx| this.zoom_to(None, None, window, cx)))
            .on_action(cx.listener(|this, _: &ZoomActual, window, cx| this.zoom_to(Some(1.), None, window, cx)))
            .on_action(cx.listener(|this, _: &RotateCw, _, cx| this.rotate(true, cx)))
            .on_action(cx.listener(|this, _: &RotateCcw, _, cx| this.rotate(false, cx)))
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.undo(cx)))
            .on_action(cx.listener(|this, _: &ToggleCrop, _, cx| this.toggle_crop(cx)))
            .on_action(cx.listener(|this, _: &ApplyCrop, _, cx| this.apply_crop(cx)))
            .on_action(cx.listener(|this, _: &CycleAspect, _, cx| this.cycle_aspect(cx)))
            .on_action(cx.listener(|this, _: &SwapAspect, _, cx| this.swap_aspect(cx)))
            .on_action(cx.listener(|this, _: &Save, _, cx| this.prompt_save(cx)))
            .on_action(cx.listener(|_, _: &ToggleFullscreen, window, _| window.toggle_fullscreen()))
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.escape(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleHelp, _, cx| this.toggle_help(cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    this.open(path.clone(), cx);
                }
            }))
            // Window-wide pointer tracking: drags keep working outside the stage.
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let on_move = this.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble {
                                on_move.update(cx, |viewer, cx| viewer.pointer_moved(event, window, cx)).ok();
                            }
                        });
                        let on_up = this.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble
                                && matches!(event.button, MouseButton::Left | MouseButton::Middle)
                            {
                                on_up.update(cx, |viewer, cx| viewer.mouse_up(cx)).ok();
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
            .when(!fullscreen, |d| d.child(self.render_titlebar(window, cx)))
            .child(self.render_stage(window, cx))
            .when(!fullscreen, |d| d.child(self.render_bottom_bar(window, cx)))
    }
}

impl Viewer {
    /// "4032×3024 · JPEG · 2.4 MB"
    fn details(&self) -> Option<String> {
        let doc = self.doc.as_ref()?;
        let (w, h) = doc.picture.size();
        let mut parts = vec![format!("{w}×{h}")];
        if let Some(format) = doc.format {
            parts.push(document::format_name(format).to_string());
        }
        if doc.bytes > 0 {
            parts.push(document::format_bytes(doc.bytes));
        }
        if !doc.edits.is_empty() {
            parts.push("Edited".to_string());
        }
        Some(parts.join("  ·  "))
    }

    fn render_titlebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Who draws the window controls:
        // - Windows: we do, as hit-test areas the OS treats as native caption buttons.
        // - macOS: the system, as traffic lights over our bar (leave room on the left).
        // - Linux: the window manager when it can; otherwise (GNOME on Wayland) we
        //   draw the buttons and start window moves ourselves.
        let mac = cfg!(target_os = "macos");
        let own_buttons = cfg!(windows)
            || (cfg!(target_os = "linux") && matches!(window.window_decorations(), Decorations::Client { .. }));
        let manual_controls = !cfg!(windows) && own_buttons;

        let caption = |id: &'static str, icon: &'static str, area: WindowControlArea, close: bool| {
            div()
                .id(id)
                .group(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(46.))
                .h_full()
                .occlude()
                .window_control_area(area)
                .hover(move |s| if close { s.bg(theme::danger()) } else { s.bg(theme::hover()) })
                .when(manual_controls, |d| {
                    d.on_click(move |_, window, _| match area {
                        WindowControlArea::Min => window.minimize_window(),
                        WindowControlArea::Max => window.zoom_window(),
                        WindowControlArea::Close => window.remove_window(),
                        WindowControlArea::Drag => {}
                    })
                })
                .child(
                    svg()
                        .path(format!("icons/{icon}.svg"))
                        .size(px(16.))
                        .text_color(theme::text_muted())
                        .group_hover(id, |s| s.text_color(gpui::white())),
                )
        };

        div()
            .id("titlebar")
            .flex_none()
            .h(px(if mac { 38. } else { 34. }))
            .flex()
            .items_center()
            .bg(theme::chrome())
            .border_b_1()
            .border_color(theme::border())
            .window_control_area(WindowControlArea::Drag)
            .when(mac, |d| {
                d.on_click(|event, window, _| {
                    if event.click_count() == 2 {
                        window.titlebar_double_click();
                    }
                })
            })
            .when(manual_controls, |d| {
                d.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .on_mouse_down(MouseButton::Right, |event, window, _| window.show_window_menu(event.position))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pl(px(if mac { 80. } else { 12. }))
                    .min_w_0()
                    .flex_1()
                    .child(brand_mark())
                    .child(self.render_name())
                    .when_some(self.details(), |d, details| {
                        d.child(
                            div()
                                .flex_none()
                                .font_family(MONO_FONT)
                                .text_size(px(11.5))
                                .text_color(theme::text_faint())
                                .child(details),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .pr(px(8.))
                    .child(
                        icon_button("tb-open", "folder", false, true)
                            .occlude()
                            .tooltip(tip("Open file", Some(OPEN_KEYS)))
                            .on_click(cx.listener(|this, _, _, cx| this.prompt_open(cx))),
                    )
                    .child(
                        icon_button("tb-help", "keyboard", self.help, true)
                            .occlude()
                            .tooltip(tip("Keyboard shortcuts", Some("?")))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_help(cx))),
                    ),
            )
            .when(own_buttons, |d| {
                d.child(
                    div()
                        .flex()
                        .h_full()
                        .child(caption("cap-min", "win-min", WindowControlArea::Min, false))
                        .child(caption(
                            "cap-max",
                            if window.is_maximized() { "win-restore" } else { "win-max" },
                            WindowControlArea::Max,
                            false,
                        ))
                        .child(caption("cap-close", "win-close", WindowControlArea::Close, true)),
                )
            })
    }

    fn render_name(&self) -> impl IntoElement {
        div()
            .min_w_0()
            .truncate()
            .text_color(if self.title.is_empty() { theme::text_faint() } else { theme::text() })
            .child(if self.title.is_empty() { SharedString::from("No file open") } else { self.title.clone() })
    }

    fn render_stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stage_cell = self.stage.clone();
        let picture = self.doc.as_ref().map(|d| d.picture.clone());
        let (zoom, pan) = (self.zoom, self.pan);
        let pannable = self.layout_now(window).is_some_and(|l| l.pannable);
        let crop = self.crop;
        let inset = if crop.is_some() { CROP_INSET } else { 0. };
        let handle_cursor = |handle: Handle| match handle {
            Handle::Move => CursorStyle::OpenHand,
            Handle::N | Handle::S => CursorStyle::ResizeUpDown,
            Handle::E | Handle::W => CursorStyle::ResizeLeftRight,
            Handle::NW | Handle::SE => CursorStyle::ResizeUpLeftDownRight,
            Handle::NE | Handle::SW => CursorStyle::ResizeUpRightDownLeft,
        };
        let cursor = match self.drag {
            Some(Drag::Pan { .. }) => CursorStyle::ClosedHand,
            Some(Drag::Crop { handle: Handle::Move, .. }) => CursorStyle::ClosedHand,
            Some(Drag::Crop { handle, .. }) => handle_cursor(handle),
            Some(Drag::CropNew { .. }) => CursorStyle::Crosshair,
            None if crop.is_some() => self.crop_hover.map_or(CursorStyle::Crosshair, handle_cursor),
            None if pannable => CursorStyle::OpenHand,
            None => CursorStyle::Arrow,
        };
        let fullscreen = self.fullscreen;

        div()
            .id("stage")
            .when(crop.is_some(), |d| d.key_context("Crop"))
            // Focus lives on the stage, not the window root: GPUI marks mouse-downs inside a
            // focusable element as handled, which on Windows would swallow the title bar's
            // non-client press and stop the OS from dragging the window.
            .track_focus(&self.focus_handle)
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(theme::stage())
            .border_2()
            .border_color(gpui::transparent_black())
            .cursor(cursor)
            .drag_over::<ExternalPaths>(|style, _, _, _| style.border_color(theme::accent()).bg(theme::accent_subtle()))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, window, cx| this.mouse_down(event, window, cx)))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if let Some(now) = this.layout_now(window).filter(|l| l.pannable) {
                        this.drag = Some(Drag::Pan { from: event.position, start: now.pan });
                        cx.notify();
                    }
                }),
            )
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| this.scrolled(event, window, cx)))
            // The image is painted straight into its rect, from the display texture closest
            // to its on-screen size. Prepaint records the stage bounds for pointer math.
            .child(
                canvas(
                    move |bounds, _, _| stage_cell.set(bounds),
                    move |bounds, _, window, _| {
                        let Some(picture) = picture else { return };
                        let scale = window.scale_factor();
                        let at = layout(bounds, picture.size(), zoom, pan, scale, inset);
                        let level = picture.level_for(f32::from(at.rect.size.width) * scale).clone();
                        let _ = window.paint_image(at.rect, Corners::default(), level, 0, false);
                        if let Some(crop) = crop {
                            let (w, h) = picture.size();
                            paint_crop(window, at.rect, crop_to_screen(crop.rect, at.rect, (w as f32, h as f32)));
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .map(|d| match &self.status {
                Status::Idle => d.child(self.render_empty(cx)),
                Status::Loading => d.child(self.render_loading()),
                Status::Error(message) => d.child(self.render_error(message.clone(), cx)),
                Status::Ready => d.when(self.busy() || self.saving, |d| d.child(ui::loading_line())),
            })
            .when_some(self.osd.clone(), |d, text| d.child(ui::osd(text, self.osd_gen)))
            .when(fullscreen, |d| d.child(self.render_overlay(window, cx)))
            .when(self.help, |d| d.child(self.render_help(cx)))
    }

    /// Full screen: the bars float over the image and fade out when the pointer rests.
    fn render_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.chrome_visible;
        let animation = || Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint());

        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .h(px(40.))
                    .bg(theme::scrim())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(brand_mark())
                    .child(self.render_name())
                    .when_some(self.details(), |d, details| {
                        d.child(
                            div()
                                .flex_none()
                                .font_family(MONO_FONT)
                                .text_size(px(11.5))
                                .text_color(theme::text_faint())
                                .child(details),
                        )
                    })
                    .with_animation(("top-chrome", self.chrome_gen), animation(), move |el, t| {
                        el.opacity(if visible { t } else { 1. - t })
                    }),
            )
            .child(
                div()
                    .id("bottom-chrome")
                    .occlude()
                    .on_hover(cx.listener(|this, hovered: &bool, _, _| this.controls_hovered = *hovered))
                    .child(self.render_bottom_bar(window, cx))
                    .with_animation(("bottom-chrome", self.chrome_gen), animation(), move |el, t| {
                        el.opacity(if visible { t } else { 1. - t })
                    }),
            )
    }

    fn render_bottom_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.crop {
            Some(crop) => self.render_crop_bar(crop, cx).into_any_element(),
            None => self.render_view_bar(window, cx).into_any_element(),
        }
    }

    /// Crop mode: aspect ratios on the left, the crop size, then Cancel and Apply.
    fn render_crop_bar(&mut self, crop: CropState, cx: &mut Context<Self>) -> impl IntoElement {
        let size = self.doc.as_ref().map(|d| d.picture.size()).unwrap_or((1, 1));
        let (_, _, w, h) = crop.rect.pixels(size);
        let flippable = !matches!(crop.aspect, Aspect::Free | Aspect::Square);

        div()
            .flex_none()
            .h(px(44.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(2.))
            .bg(if self.fullscreen { theme::scrim() } else { theme::chrome() })
            .border_t_1()
            .border_color(theme::border())
            .child(label("Crop").text_color(theme::accent()).mr(px(10.)))
            .children(Aspect::ALL.iter().map(|&aspect| {
                ui::chip(SharedString::from(format!("aspect-{aspect:?}")), aspect.label(crop.portrait), crop.aspect == aspect)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let portrait = this.crop.map_or(false, |c| c.portrait);
                        this.set_aspect(aspect, portrait, cx);
                    }))
            }))
            .child(
                icon_button("aspect-swap", "swap", false, flippable)
                    .tooltip(tip("Portrait / landscape", Some("X")))
                    .when(flippable, |d| d.on_click(cx.listener(|this, _, _, cx| this.swap_aspect(cx)))),
            )
            .child(
                div()
                    .ml(px(12.))
                    .font_family(MONO_FONT)
                    .text_size(px(12.))
                    .text_color(theme::text())
                    .child(format!("{w} × {h}")),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(ghost_button("crop-cancel", "Cancel", Some("Esc")).on_click(cx.listener(|this, _, _, cx| {
                        this.crop = None;
                        this.drag = None;
                        cx.notify();
                    })))
                    .child(
                        primary_button("crop-apply", "check", "Apply", Some("Enter"))
                            .on_click(cx.listener(|this, _, _, cx| this.apply_crop(cx))),
                    ),
            )
    }

    fn render_view_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.doc.is_some();
        let now = self.layout_now(window);
        let fit_mode = self.zoom.is_none();
        let index = self.file_index().filter(|_| self.files.len() > 1);
        let browsable = index.is_some();
        let edited = self.doc.as_ref().is_some_and(|d| !d.edits.is_empty());

        div()
            .flex_none()
            .h(px(44.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(2.))
            .bg(if self.fullscreen { theme::scrim() } else { theme::chrome() })
            .border_t_1()
            .border_color(theme::border())
            .child(
                icon_button("prev", "prev", false, browsable)
                    .tooltip(tip("Previous image", Some("Left")))
                    .on_click(cx.listener(|this, _, _, cx| this.step_file(-1, cx))),
            )
            .child(
                icon_button("next", "next", false, browsable)
                    .tooltip(tip("Next image", Some("Right")))
                    .on_click(cx.listener(|this, _, _, cx| this.step_file(1, cx))),
            )
            .when_some(index, |d, i| {
                d.child(
                    div()
                        .ml(px(6.))
                        .font_family(MONO_FONT)
                        .text_size(px(12.))
                        .text_color(theme::text_faint())
                        .child(format!("{} / {}", i + 1, self.files.len())),
                )
            })
            .child(div().ml(px(8.)).mr(px(6.)).w(px(1.)).h(px(16.)).bg(theme::border()))
            .child(
                icon_button("rotate-ccw", "rotate-ccw", false, ready)
                    .tooltip(tip("Rotate left", Some("Shift R")))
                    .on_click(cx.listener(|this, _, _, cx| this.rotate(false, cx))),
            )
            .child(
                icon_button("rotate-cw", "rotate", false, ready)
                    .tooltip(tip("Rotate right", Some("R")))
                    .on_click(cx.listener(|this, _, _, cx| this.rotate(true, cx))),
            )
            .child(
                icon_button("crop", "crop", false, ready)
                    .tooltip(tip("Crop", Some("C")))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_crop(cx))),
            )
            .child(
                icon_button("undo", "undo", false, edited)
                    .tooltip(tip("Undo", Some(UNDO_KEYS)))
                    .on_click(cx.listener(|this, _, _, cx| this.queue(Job::Undo, cx))),
            )
            .child(
                icon_button("save", "save", false, ready)
                    .tooltip(tip("Save a copy", Some(SAVE_KEYS)))
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_save(cx))),
            )
            .child(div().flex_1())
            .child(
                icon_button("zoom-out", "zoom-out", false, ready)
                    .tooltip(tip("Zoom out", Some("-")))
                    .on_click(cx.listener(|this, _, window, cx| this.step_zoom(-1, window, cx))),
            )
            .child(
                div()
                    .id("zoom-level")
                    .w(px(58.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .font_family(MONO_FONT)
                    .text_size(px(12.))
                    .text_color(if ready { theme::text_muted() } else { theme::text_faint() })
                    .when(ready, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                            .tooltip(tip("Actual size", Some("1")))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_actual_size(None, window, cx)))
                    })
                    .child(now.map(|l| format_zoom(l.zoom)).unwrap_or_else(|| "–".into())),
            )
            .child(
                icon_button("zoom-in", "zoom-in", false, ready)
                    .tooltip(tip("Zoom in", Some("+")))
                    .on_click(cx.listener(|this, _, window, cx| this.step_zoom(1, window, cx))),
            )
            .child(
                icon_button("fit", "fit", ready && fit_mode, ready)
                    .tooltip(tip("Fit to window", Some("0")))
                    .on_click(cx.listener(|this, _, window, cx| this.zoom_to(None, None, window, cx))),
            )
            .child(div().w(px(6.)))
            .child(
                icon_button("fullscreen", if self.fullscreen { "fullscreen-exit" } else { "fullscreen" }, false, true)
                    .tooltip(tip(if self.fullscreen { "Exit full screen" } else { "Full screen" }, Some("F")))
                    .on_click(cx.listener(|_, _, window, _| window.toggle_fullscreen())),
            )
    }

    fn render_empty(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .child(
                // Oversized picture outline as quiet texture, pushed off to the right.
                div()
                    .absolute()
                    .right(relative(0.08))
                    .top(relative(0.18))
                    .child(svg().path("icons/picture.svg").size(px(240.)).text_color(theme::hover())),
            )
            .child(
                div()
                    .pl(relative(0.09))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .max_w(px(460.))
                    .child(label("No image").text_color(theme::accent()))
                    .child(
                        div()
                            .text_size(px(28.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child("Open an image to view it"),
                    )
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .line_height(px(20.))
                            .child("Drop a file anywhere in this window, or browse for one. Press ? to see every shortcut."),
                    )
                    .child(
                        div()
                            .mt(px(8.))
                            .flex()
                            .gap(px(8.))
                            .child(
                                primary_button("open-file", "folder", "Open file", Some(OPEN_KEYS))
                                    .on_click(cx.listener(|this, _, _, cx| this.prompt_open(cx))),
                            )
                            .child(
                                ghost_button("show-help", "Shortcuts", None)
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_help(cx))),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(18.))
                            .font_family(MONO_FONT)
                            .text_size(px(11.))
                            .text_color(theme::text_faint())
                            .child(FORMATS),
                    ),
            )
    }

    fn render_loading(&self) -> impl IntoElement {
        div().absolute().inset_0().child(ui::loading_line()).when(self.doc.is_none(), |d| {
            d.child(
                div()
                    .absolute()
                    .left(relative(0.09))
                    .bottom(px(28.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(label("Opening").text_color(theme::text_faint()))
                    .child(div().text_color(theme::text_muted()).child(self.title.clone())),
            )
        })
    }

    fn render_error(&self, message: String, cx: &mut Context<Self>) -> impl IntoElement {
        div().absolute().inset_0().flex().items_center().child(
            div()
                .pl(relative(0.09))
                .flex()
                .flex_col()
                .gap(px(10.))
                .max_w(px(520.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(svg().path("icons/alert.svg").size(px(16.)).text_color(theme::accent()))
                        .child(label("Can't open this file").text_color(theme::accent())),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(22.))
                        .line_height(px(30.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(if self.title.is_empty() { SharedString::from("Open error") } else { self.title.clone() }),
                )
                .child(div().text_color(theme::text_muted()).line_height(px(20.)).child(message))
                .child(
                    div().mt(px(8.)).flex().child(
                        primary_button("open-other", "folder", "Open another file", Some(OPEN_KEYS))
                            .on_click(cx.listener(|this, _, _, cx| this.prompt_open(cx))),
                    ),
                ),
        )
    }

    fn render_help(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("help-scrim")
            .absolute()
            .inset_0()
            .bg(theme::scrim())
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.help = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("help-panel")
                    .absolute()
                    .top(px(16.))
                    .bottom(px(16.))
                    .right(px(16.))
                    .w(px(340.))
                    .flex()
                    .flex_col()
                    .bg(theme::elevated())
                    .border_1()
                    .border_color(theme::border_strong())
                    .rounded(px(4.))
                    .overflow_y_scroll()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .px(px(16.))
                            .h(px(44.))
                            .border_b_1()
                            .border_color(theme::border())
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Keyboard shortcuts"))
                            .child(icon_button("help-close", "close", false, true).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.help = false;
                                    cx.notify();
                                },
                            ))),
                    )
                    .children(SHORTCUTS.iter().map(|(group, rows)| {
                        div()
                            .flex_none()
                            .px(px(16.))
                            .py(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(label(group).text_color(theme::text_faint()))
                            .children(rows.iter().map(|(keys, what)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().text_color(theme::text_muted()).child(*what))
                                    .child(kbd(keys))
                            }))
                    })),
            )
    }
}
