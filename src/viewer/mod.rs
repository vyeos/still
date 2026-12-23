//! The viewer: what is open and how it is shown. Drawing lives in [`crate::ui`].
//!
//! Each file adds methods to [`Viewer`] for one concern:
//!
//! - [`keys`]: actions, key bindings and the shortcut list
//! - [`files`]: opening files and stepping through the folder
//! - [`edits`]: rotate, flip, crop, undo and redo in the background, saving, and
//!   asking before unsaved edits are left
//! - [`crop_mode`]: the crop rectangle and its aspect ratio
//! - [`zoom`]: where the image sits, zooming smoothly around a point
//! - [`pointer`]: clicks, drags and the wheel
//! - [`chrome`]: the on-screen message, full-screen controls, Settings and Escape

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
use std::time::{Instant, SystemTime};

use gpui::*;
use image::{DynamicImage, ImageFormat};

use crate::crop::{Handle, Rect};
use crate::document::{Decoded, Edit, Picture};
use crate::family::panel::{Closed, Settings};

pub use crop_mode::CropState;
pub use edits::{Job, LeaveAnswer, Leaving};
pub use files::Nearby;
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
    /// The image as it is on disk, kept from the first edit on (until then
    /// `picture` is it). Undo falls back to replaying `history` on it.
    pub original: Option<Arc<DynamicImage>>,
    pub picture: Picture,
    pub history: Vec<Step>,
    /// Edits undone and not replaced by a new one, the next to redo last.
    pub undone: Vec<Edit>,
    pub format: Option<ImageFormat>,
    pub bytes: u64,
    /// When the file was written, as of the decode; `None` once the pixels may
    /// differ from the file (after saving through a lossy format).
    pub modified: Option<SystemTime>,
}

impl Doc {
    fn new(path: PathBuf, decoded: Decoded) -> Self {
        let Decoded { picture, format, bytes, modified } = decoded;
        Self { path, original: None, picture, history: Vec::new(), undone: Vec::new(), format, bytes, modified }
    }

    pub fn edited(&self) -> bool {
        !self.history.is_empty()
    }
}

/// One edit made to the open image, as undo needs it.
pub struct Step {
    pub edit: Edit,
    /// The image before the edit, for edits that can't be reversed (a crop):
    /// just the pixels, its display textures are built again on undo. Only
    /// the most recent few are kept; older ones are rebuilt by replaying.
    pub before: Option<Arc<DynamicImage>>,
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
    pub(crate) _listing: Option<Task<()>>,
    /// Decoding the shown image in full, when it came from `nearby` at screen size.
    pub(crate) _upgrade: Option<Task<()>>,
    /// The images either side of the open one, decoded ahead so Left / Right is
    /// instant, and kept at screen size.
    pub(crate) nearby: Vec<Nearby>,
    /// The window's size in device pixels as of the last frame: what a picture
    /// kept nearby needs to fill. `None` before the first frame.
    pub(crate) screen: Option<(u32, u32)>,
    /// Set while the open file is still being decoded ahead: its result is adopted
    /// when it lands, if this still matches `load_gen`.
    pub(crate) awaiting: Option<usize>,
    /// The last step through the folder (`1` or `-1`), decoded ahead first.
    pub(crate) direction: isize,
    pub(crate) jobs: VecDeque<Job>,
    pub(crate) running: Option<Task<()>>,
    pub(crate) saving: bool,
    /// The "save your edits?" dialog, while it is up.
    pub(crate) leaving: Option<Leaving>,
    /// Textures no longer shown; freed from the GPU atlas on the next render.
    pub(crate) retired: Vec<Arc<RenderImage>>,

    /// Device pixels per image pixel; `None` fits the image to the window.
    /// While `glide` is set, this and `pan` are a step on the way.
    pub(crate) zoom: Option<f32>,
    /// The zoom under way, if any.
    pub(crate) glide: Option<zoom::Glide>,
    /// The zoom level being typed in the dock, if any.
    pub(crate) zoom_entry: Option<zoom::ZoomEntry>,
    /// Offset of the image's center from where it rests (see [`zoom::Clear`]), in logical pixels.
    pub(crate) pan: (f32, f32),
    /// The stage's bounds from the last paint, for pointer math.
    pub(crate) stage: Rc<Cell<Bounds<Pixels>>>,
    /// The dock's bounds where it floats over the stage, empty where it doesn't:
    /// what the fit keeps clear of, and what keeps the full-screen controls up.
    pub(crate) dock: Rc<Cell<Bounds<Pixels>>>,
    /// The same for the title bar in full screen.
    pub(crate) top: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) drag: Option<Drag>,
    /// When the wheel last looked like a touchpad, so a whole swipe pans even
    /// if one of its steps happens to look like a mouse wheel notch.
    pub(crate) touchpad_at: Option<Instant>,
    pub(crate) crop: Option<CropState>,
    pub(crate) crop_hover: Option<Handle>,

    /// The file-info panel under the name in the title bar.
    pub(crate) info_open: bool,
    /// Look, shortcuts and updates (shared with Reel and Leaf, see [`crate::family`]).
    pub(crate) settings: Entity<Settings>,
    pub(crate) settings_open: bool,
    _settings_events: [Subscription; 2],
    pub(crate) osd: Option<SharedString>,
    pub(crate) osd_gen: usize,
    pub(crate) osd_task: Option<Task<()>>,

    pub(crate) fullscreen: bool,
    pub(crate) chrome_visible: bool,
    pub(crate) chrome_gen: usize,
    pub(crate) controls_hovered: bool,
    /// Where the pointer was last seen.
    pub(crate) pointer: Option<Point<Pixels>>,
    pub(crate) hide_task: Option<Task<()>>,
    pub(crate) last_poke: Instant,
}

impl Viewer {
    pub fn new(initial: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = Settings::shared(&crate::APP, keys::shortcuts, cx);
        let settings_events = [
            cx.subscribe_in(&settings, window, |this, _, closed: &Closed, window, cx| {
                if closed.window == window.window_handle().window_id() {
                    this.close_settings(cx);
                }
            }),
            // The title bar shows the update button.
            cx.observe(&settings, |_, _, cx| cx.notify()),
        ];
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
            _listing: None,
            _upgrade: None,
            nearby: Vec::new(),
            screen: None,
            awaiting: None,
            direction: 1,
            jobs: VecDeque::new(),
            running: None,
            saving: false,
            leaving: None,
            retired: Vec::new(),
            zoom: None,
            glide: None,
            zoom_entry: None,
            pan: (0., 0.),
            stage: Rc::default(),
            dock: Rc::default(),
            top: Rc::default(),
            drag: None,
            touchpad_at: None,
            crop: None,
            crop_hover: None,
            info_open: false,
            settings,
            settings_open: false,
            _settings_events: settings_events,
            osd: None,
            osd_gen: 0,
            osd_task: None,
            fullscreen: false,
            chrome_visible: true,
            chrome_gen: 0,
            controls_hovered: false,
            pointer: None,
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
