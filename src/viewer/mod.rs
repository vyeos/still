//! The viewer: what is open and how it is shown. Drawing lives in [`crate::ui`].
//!
//! Each file adds methods to [`Viewer`] for one concern:
//!
//! - [`keys`]: actions, key bindings and the shortcut list
//! - [`files`]: opening files and stepping through the folder
//! - [`edits`]: rotate, crop and undo in the background, and saving a copy
//! - [`crop_mode`]: the crop rectangle and its aspect ratio
//! - [`zoom`]: where the image sits, zoom stops, zooming around a point
//! - [`pointer`]: clicks, drags and the wheel
//! - [`chrome`]: the on-screen message, full-screen bars, help and Escape

mod chrome;
pub mod crop_mode;
mod edits;
mod files;
pub mod keys;
mod pointer;
pub mod zoom;

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::*;
use image::{DynamicImage, ImageFormat};

use crate::crop::{Handle, Rect};
use crate::document::{Edit, Picture};

pub use crop_mode::CropState;
pub use edits::Job;
pub use keys::{Quit, bind_keys};

pub enum Status {
    Idle,
    Loading,
    Error(String),
    Ready,
}

/// The image on screen and what is known about its file.
pub struct Doc {
    pub path: PathBuf,
    /// The image as it is on disk; undo replays `edits` on it.
    pub original: Arc<DynamicImage>,
    pub picture: Picture,
    pub edits: Vec<Edit>,
    pub format: Option<ImageFormat>,
    pub bytes: u64,
}

impl Doc {
    fn new(path: PathBuf, picture: Picture, format: Option<ImageFormat>, bytes: u64) -> Self {
        Self { path, original: picture.image.clone(), picture, edits: Vec::new(), format, bytes }
    }
}

#[derive(Clone, Copy)]
pub enum Drag {
    Pan { from: Point<Pixels>, start: (f32, f32) },
    /// Moving or resizing the crop rectangle.
    Crop { handle: Handle, start: Rect, from: Point<Pixels> },
    /// Drawing a new crop rectangle from a corner, in image pixels.
    CropNew { anchor: (f32, f32) },
}

pub struct Viewer {
    pub focus_handle: FocusHandle,
    pub(crate) title: SharedString,
    pub(crate) window_title: SharedString,
    pub(crate) status: Status,
    pub(crate) doc: Option<Doc>,
    /// Images in the open file's folder, for Left / Right.
    pub(crate) files: Vec<PathBuf>,
    /// The file shown or being opened.
    pub(crate) path: Option<PathBuf>,
    pub(crate) load_gen: usize,
    pub(crate) _load: Option<Task<()>>,
    pub(crate) jobs: VecDeque<Job>,
    pub(crate) running: Option<Task<()>>,
    pub(crate) saving: bool,
    /// Textures no longer shown; freed from the GPU atlas on the next render.
    pub(crate) retired: Vec<Arc<RenderImage>>,

    /// Device pixels per image pixel; `None` fits the image to the window.
    pub(crate) zoom: Option<f32>,
    /// Offset of the image's center from the stage's center, in logical pixels.
    pub(crate) pan: (f32, f32),
    /// The stage's bounds from the last paint, for pointer math.
    pub(crate) stage: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) drag: Option<Drag>,
    pub(crate) crop: Option<CropState>,
    pub(crate) crop_hover: Option<Handle>,

    pub(crate) help: bool,
    pub(crate) osd: Option<SharedString>,
    pub(crate) osd_gen: usize,
    pub(crate) osd_task: Option<Task<()>>,

    pub(crate) fullscreen: bool,
    pub(crate) chrome_visible: bool,
    pub(crate) chrome_gen: usize,
    pub(crate) controls_hovered: bool,
    pub(crate) hide_task: Option<Task<()>>,
    pub(crate) last_poke: Instant,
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

    /// An image is shown and nothing is loading.
    pub(crate) fn ready(&self) -> bool {
        self.doc.is_some() && matches!(self.status, Status::Ready)
    }
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned())
}
