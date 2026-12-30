//! The viewer: what is open and how it is shown. Drawing lives in [`crate::ui`].
//!
//! Each file adds methods to [`Viewer`] for one concern:
//!
//! - [`keys`]: actions, key bindings and the shortcut list
//! - [`files`]: opening files and stepping through the folder
//! - [`edits`]: rotate, flip, crop, undo and redo, shown in the background
//! - [`saving`]: saving, and asking before unsaved edits are left
//! - [`ask`]: the questions Still asks, each with its answers
//! - [`share`]: copy, paste, print, delete
//! - [`to_pdf`]: several images as one PDF
//! - [`playing`]: animations
//! - [`crop_mode`]: the crop rectangle and its aspect ratio
//! - [`typed`]: numbers typed in the dock
//! - [`zoom`]: where the image sits, zooming smoothly around a point
//! - [`pointer`]: clicks, drags and the wheel
//! - [`chrome`]: the on-screen message, full-screen controls, Settings and Escape

pub mod ask;
mod chrome;
pub mod crop_mode;
mod edits;
mod files;
pub mod keys;
mod playing;
mod pointer;
mod saving;
mod share;
mod to_pdf;
pub mod typed;
pub mod zoom;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::*;

use crate::crop::{Handle, Rect};
use crate::document::{self, Edit, Picture, Pose};
use crate::family::panel::{Closed, Settings};
use crate::prefs::Prefs;
use crate::source::{Cancel, Decoded, Format, Source, Stamp};
use crate::trash::Trashed;
use crate::ui::tiles::Tiles;

pub use ask::Question;
pub use crop_mode::CropState;
pub use files::{Nearby, Prefetched};
pub use keys::{Quit, bind_keys};
pub use playing::Playing;
pub use zoom::first_fit;

pub enum Status {
    Idle,
    Loading,
    Error(String),
    Ready,
}

/// The image on screen and what is known about its file.
pub struct Doc {
    /// `None` for a pasted image that was never saved.
    pub path: Option<PathBuf>,
    /// The file as it was opened. Edits are made to a copy of its pixels every
    /// time, so this stays what undo goes back to, before a save and after.
    pub source: Arc<Source>,
    /// What is on screen: the source with the edits in `shown`.
    pub picture: Picture,
    pub shown: Vec<Edit>,
    /// The edits asked for. `picture` catches up with them in the background
    /// (see [`Viewer::catch_up`]).
    pub history: Vec<Edit>,
    /// Edits undone and not replaced by a new one, the next to redo last.
    pub undone: Vec<Edit>,
    /// The edits in the file on disk, as of the last save.
    pub saved: Vec<Edit>,
    /// The newest picture with every texture, and the edits in it.
    whole: Option<(Vec<Edit>, Picture)>,
    /// Whole pictures from before the last crops, to undo those at once.
    kept: Vec<(Vec<Edit>, Picture)>,
    /// The whole picture is wanted, not only enough to show it fitted.
    want_whole: bool,
    /// It couldn't be decoded in full: the file is gone, or changed.
    pub(crate) no_whole: bool,
    /// The file as it is on disk now.
    pub format: Format,
    pub stamp: Stamp,
    /// That file is Still's own last save: the one it opened is in the trash.
    pub own: bool,
    pub playing: Option<Playing>,
}

impl Doc {
    fn new(path: Option<PathBuf>, decoded: Decoded) -> Self {
        let Decoded { source, picture } = decoded;
        Self {
            path,
            shown: Vec::new(),
            history: Vec::new(),
            undone: Vec::new(),
            saved: Vec::new(),
            whole: (!picture.partial).then(|| (Vec::new(), picture.clone())),
            kept: Vec::new(),
            want_whole: false,
            no_whole: false,
            format: source.format,
            stamp: source.stamp,
            own: false,
            playing: Playing::new(&source),
            source,
            picture,
        }
    }

    /// Whether the image differs from its file: edits that cancel each other
    /// out don't count, a pasted image without a file does.
    pub fn edited(&self) -> bool {
        self.path.is_none()
            || document::moves(Pose::UPRIGHT, &self.history) != document::moves(Pose::UPRIGHT, &self.saved)
    }

    /// Nothing was ever done to it: it is what its file holds.
    fn as_opened(&self) -> bool {
        self.shown.is_empty() && self.history.is_empty() && self.saved.is_empty() && !self.own
    }

    /// Nothing was done to it, or undone again: there is nothing to lose.
    pub(super) fn untouched(&self) -> bool {
        self.as_opened() && self.undone.is_empty()
    }

    /// Whether every picture with edits can be made again. For one that was
    /// edited, the file's bytes have to be in memory: the file itself may be
    /// changed or gone, or be Still's own save by now.
    fn can_replay(&self) -> bool {
        self.untouched() || self.source.held() > 0
    }

    /// Whether there are textures that showing it fitted into `fit` doesn't
    /// need, and they can go: they are quick to make again.
    fn can_shed_pixels(&self, fit: (u32, u32)) -> bool {
        let settled = self.path.is_some() && self.shown == self.history && self.can_replay();
        settled && !self.source.slow() && self.picture.too_much_for(fit)
    }

    /// Whether the file's bytes can go, to be read again when they are needed.
    /// Never with an edit made: after a save over the file, they are all there
    /// is of the picture before it.
    fn can_shed_file(&self) -> bool {
        self.path.is_some() && self.untouched() && !self.source.slow() && self.source.held() > SMALL_FILE
    }

    /// Whether there is anything to let go of while it is shown fitted into `fit`.
    fn can_shed(&self, fit: (u32, u32)) -> bool {
        let kept = !self.kept.is_empty() && self.can_replay();
        self.playing.is_none() && (kept || self.can_shed_pixels(fit) || self.can_shed_file())
    }

    /// Lets go of it: `fitted` is the picture made for `fit`.
    fn shed(&mut self, fitted: &Picture, fit: (u32, u32)) {
        if self.can_shed_pixels(fit) {
            self.picture = fitted.trimmed(fit);
            self.whole = None;
            self.want_whole = false;
        }
        if self.can_replay() {
            self.kept.clear();
        }
        if self.can_shed_file() {
            self.source = Arc::new(self.source.without_data());
        }
    }

    /// The frame shown, for an animation.
    pub fn frame(&self) -> usize {
        self.playing.as_ref().map_or(0, |p| p.index)
    }

    /// What it is called: the file's name.
    pub fn name(&self) -> String {
        self.path.as_deref().map_or_else(|| PASTED.to_string(), file_name)
    }
}

/// Files up to this large stay in memory while they are shown.
const SMALL_FILE: usize = 4 << 20;

const PASTED: &str = "Pasted image";

#[derive(Clone, Copy)]
pub enum Drag {
    Pan {
        from: Point<Pixels>,
        start: (f32, f32),
    },
    /// Moving or resizing the crop rectangle.
    Crop {
        handle: Handle,
        start: Rect,
        from: Point<Pixels>,
    },
    /// Drawing a new crop rectangle from a corner, in image pixels.
    CropNew {
        anchor: (f32, f32),
    },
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
    /// The file being opened, while it waits for its turn to be decoded.
    pub(crate) waiting: Option<PathBuf>,
    /// Stops the decode of a file that is no longer being opened.
    pub(crate) loading: Cancel,
    /// Files being decoded now, wanted or not.
    pub(crate) decoding: usize,
    pub(crate) _listing: Option<Task<()>>,
    /// Looks for changes in the open file's folder.
    pub(crate) _watch: Option<Task<()>>,
    /// Until the whole image is let go of, once only its fitted view is needed.
    pub(crate) _rest: Option<Task<()>>,
    /// Until nothing was drawn for a while (see `prepare_frame`).
    #[cfg(windows)]
    pub(crate) _still: Option<Task<()>>,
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
    /// The picture on screen catching up with the edits.
    pub(crate) running: Option<Task<()>>,
    pub(crate) saving: bool,
    /// Save was asked for while another was under way: what comes after it.
    pub(crate) save_next: Option<Option<saving::Then>>,
    /// The question on screen, if any.
    pub(crate) question: Option<Question>,
    /// Files moved to the trash, the latest last, to bring back.
    pub(crate) deleted: Vec<Trashed>,
    /// The parts of a very large image that are in view.
    pub(crate) tiles: Rc<RefCell<Tiles>>,

    /// Device pixels per image pixel; `None` fits the image to the window.
    /// While `glide` is set, this and `pan` are a step on the way.
    pub(crate) zoom: Option<f32>,
    /// The zoom under way, if any.
    pub(crate) glide: Option<zoom::Glide>,
    /// The number being typed in the dock, if any.
    pub(crate) typed: Option<typed::Typed>,
    /// Offset of the image's center from where it rests (see [`zoom::Clear`]), in logical pixels.
    pub(crate) pan: (f32, f32),
    /// The stage's bounds from the last paint, for pointer math.
    pub(crate) stage: Rc<Cell<Bounds<Pixels>>>,
    /// The dock's bounds where it floats over the stage, empty where it doesn't:
    /// what the fit keeps clear of, and what keeps the full-screen controls up.
    pub(crate) dock: Rc<Cell<Bounds<Pixels>>>,
    /// The same for the title bar in full screen.
    pub(crate) top: Rc<Cell<Bounds<Pixels>>>,
    /// The dock's More button: its menu opens over it.
    pub(crate) more: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) drag: Option<Drag>,
    /// When the wheel last looked like a touchpad, so a whole swipe pans even
    /// if one of its steps happens to look like a mouse wheel notch.
    pub(crate) touchpad_at: Option<Instant>,
    pub(crate) crop: Option<CropState>,
    pub(crate) crop_hover: Option<Handle>,
    /// Whether the crop is being dragged, and since when (or since when not).
    pub(crate) crop_grip: (bool, Option<Instant>),
    /// What was asked for while the picture hadn't caught up with the edits.
    pub(crate) crop_next: Option<crop_mode::Next>,

    /// The file-info panel under the name in the title bar.
    pub(crate) info_open: bool,
    /// Look, shortcuts and updates (see [`crate::family`]).
    pub(crate) settings: Entity<Settings>,
    pub(crate) settings_open: bool,
    pub(crate) prefs: Entity<Prefs>,
    _settings_events: [Subscription; 3],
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
    pub fn new(initial: Option<Prefetched>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = Settings::shared(&crate::APP, keys::shortcuts, cx);
        let prefs = Prefs::shared(&settings, cx);
        let settings_events = [
            cx.subscribe_in(&settings, window, |this, _, closed: &Closed, window, cx| {
                if closed.window == window.window_handle().window_id() {
                    this.close_settings(cx);
                }
            }),
            // The title bar shows the update button.
            cx.observe(&settings, |_, _, cx| cx.notify()),
            cx.observe(&prefs, |_, _, cx| cx.notify()),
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
            waiting: None,
            loading: Cancel::default(),
            decoding: 0,
            _listing: None,
            _watch: None,
            _rest: None,
            #[cfg(windows)]
            _still: None,
            nearby: Vec::new(),
            screen: None,
            awaiting: None,
            direction: 1,
            running: None,
            saving: false,
            save_next: None,
            question: None,
            deleted: Vec::new(),
            tiles: Rc::default(),
            zoom: None,
            glide: None,
            typed: None,
            pan: (0., 0.),
            stage: Rc::default(),
            dock: Rc::default(),
            top: Rc::default(),
            more: Rc::default(),
            drag: None,
            touchpad_at: None,
            crop: None,
            crop_hover: None,
            crop_grip: (false, None),
            crop_next: None,
            info_open: false,
            settings,
            settings_open: false,
            prefs,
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
        if let Some(prefetched) = initial {
            viewer.open_prefetched(prefetched, cx);
        }
        viewer
    }

    /// Nothing is open or being opened.
    pub fn empty(&self) -> bool {
        self.path.is_none() && self.doc.is_none()
    }

    /// An image is shown and nothing is loading.
    pub(crate) fn ready(&self) -> bool {
        self.doc.is_some() && matches!(self.status, Status::Ready)
    }
}

/// A name for a headline: the middle of a long one left out, since its start and
/// its end are what tell files apart.
pub(crate) fn short_name(name: &str) -> String {
    const START: usize = 24;
    const END: usize = 14;
    let count = name.chars().count();
    if count <= START + END + 2 {
        return name.to_string();
    }
    let start: String = name.chars().take(START).collect();
    let end: String = name.chars().skip(count - END).collect();
    format!("{}…{}", start.trim_end(), end.trim_start())
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::short_name;

    #[test]
    fn a_long_name_keeps_its_start_and_its_end() {
        assert_eq!(short_name("Morning fog.jpg"), "Morning fog.jpg");
        let long = short_name("A walk along the northern ridge before sunrise, second attempt.jpg");
        assert_eq!(long, "A walk along the norther…nd attempt.jpg");
        assert_eq!(short_name(&"é".repeat(40)).chars().count(), 40);
        assert_eq!(short_name(&"é".repeat(41)).chars().count(), 39);
    }
}
