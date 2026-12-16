//! Opening files and stepping through the images in their folder.
//!
//! Stepping is made instant by decoding ahead: once an image is shown, the
//! next one in the direction of travel and the one behind are decoded in the
//! background and kept in [`Viewer::nearby`]. The image being left is kept
//! there too (if unedited), so stepping back costs nothing. Anything that is
//! no longer a neighbour is dropped, which bounds the memory to two images.
//!
//! A neighbour is kept at screen size: only the display textures that showing
//! it fitted needs (see [`Picture::trimmed`]), about 15 MB for any photo on a
//! 2560×1440 screen instead of about 200 MB for a 24 MP one. Stepping onto it
//! shows it at once from those, and [`Viewer::upgrade`] decodes it in full in
//! the background for zooming in, edits and saving.

use std::path::{Path, PathBuf};

use anyhow::Result;
use gpui::*;

use super::{Doc, Status, Viewer, file_name};
use crate::document::{self, Decoded, Picture};
use crate::family::panel::Page;

/// Images larger than this are not decoded ahead (each one costs about 5.3 bytes
/// a pixel for its display textures, more if it keeps its pixels too); they load when opened.
const AHEAD_MAX_PIXELS: u64 = 36_000_000;

/// An image near the open one, decoded or being decoded.
pub struct Nearby {
    pub path: PathBuf,
    state: Ahead,
}

enum Ahead {
    /// Dropping the task cancels the decode.
    Decoding { _task: Task<()> },
    Done(Result<Decoded>),
    /// Over [`AHEAD_MAX_PIXELS`]: decoded only when opened.
    TooLarge,
}

impl Viewer {
    /// Opens `path`, decoding it in the background unless it was decoded ahead.
    /// The previous image stays on screen until the new one is ready, so
    /// stepping through a folder doesn't flash.
    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.keep_outgoing(&path);
        self.title = file_name(&path).into();
        self.path = Some(path.clone());
        self.status = Status::Loading;
        if self.settings.read(cx).page() == Page::Shortcuts {
            self.settings_open = false;
        }
        self.drag = None;
        self.crop = None;
        self.jobs.clear();
        self.running = None;
        self.load_gen += 1;
        self.awaiting = None;
        self._load = None;
        self._upgrade = None;
        if self.files.iter().all(|p| p != &path) {
            self.list_folder(&path, cx);
        }

        if let Some(index) = self.nearby.iter().position(|n| n.path == path) {
            match &self.nearby[index].state {
                Ahead::Decoding { .. } => {
                    // Already on its way: take it when it lands.
                    self.awaiting = Some(self.load_gen);
                    cx.notify();
                    return;
                }
                Ahead::Done(Ok(decoded)) if decoded.modified != document::modified(&path) => {
                    // Changed on disk since: decode again below.
                    let stale = self.nearby.remove(index);
                    self.retire_nearby(stale);
                }
                Ahead::TooLarge => {
                    self.nearby.remove(index);
                }
                Ahead::Done(_) => {
                    let Ahead::Done(result) = self.nearby.remove(index).state else { unreachable!() };
                    self.finish_load(path, result, cx);
                    return;
                }
            }
        }

        let generation = self.load_gen;
        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { document::decode(&path) }
        });
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |viewer, cx| {
                if viewer.load_gen == generation {
                    viewer.finish_load(path, result, cx);
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// Shows a decoded file (or why it couldn't be), then decodes its neighbours.
    fn finish_load(&mut self, path: PathBuf, result: Result<Decoded>, cx: &mut Context<Self>) {
        match result {
            Ok(decoded) => {
                let partial = decoded.picture.partial;
                self.set_doc(Some(Doc::new(path.clone(), decoded)));
                self.status = Status::Ready;
                if partial {
                    self.upgrade(path, cx);
                }
            }
            Err(err) => {
                self.set_doc(None);
                self.status = Status::Error(err.to_string());
            }
        }
        self.decode_nearby(cx);
        cx.notify();
    }

    /// The picture on screen was decoded ahead and kept at screen size: decode
    /// it in full in the background, for zooming in, edits and saving. Until
    /// then it shows from the textures it has, and edits wait.
    fn upgrade(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let generation = self.load_gen;
        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { document::decode(&path) }
        });
        self._upgrade = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |viewer, cx| {
                viewer._upgrade = None;
                if viewer.load_gen != generation {
                    return;
                }
                match result {
                    Ok(decoded) => {
                        if let Some(doc) = viewer.doc.as_mut().filter(|d| d.path == path && d.picture.partial) {
                            let old = std::mem::replace(&mut doc.picture, decoded.picture);
                            (doc.format, doc.bytes, doc.modified) = (decoded.format, decoded.bytes, decoded.modified);
                            if !viewer.nearby_holds(&old) {
                                viewer.retired.extend(old.levels);
                            }
                        }
                    }
                    Err(err) => {
                        viewer.jobs.clear();
                        viewer.show_osd(format!("Couldn't load the full image: {err}"), cx);
                    }
                }
                viewer.run_next_job(cx);
                viewer.decode_nearby(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    fn set_doc(&mut self, doc: Option<Doc>) {
        if let Some(old) = self.doc.take() {
            match self.nearby.iter_mut().find(|n| matches!(&n.state, Ahead::Done(Ok(d)) if d.picture.same(&old.picture))) {
                // Kept nearby: now that it is off screen, down to screen size.
                // Those textures stay uploaded for when it comes back.
                Some(Nearby { state: Ahead::Done(Ok(decoded)), .. }) => {
                    if let Some(fit) = self.screen {
                        let (trimmed, dropped) = decoded.picture.trimmed(fit);
                        decoded.picture = trimmed;
                        self.retired.extend(dropped);
                    }
                }
                _ => self.retired.extend(old.picture.levels),
            }
        }
        self.doc = doc;
        self.crop = None;
        self.glide = None;
        self.zoom = None;
        self.pan = (0., 0.);
    }

    /// Before leaving the shown image for `next`, keeps it nearby if it still
    /// matches its file, so stepping back shows it at once.
    fn keep_outgoing(&mut self, next: &Path) {
        let Some(doc) = self.doc.as_ref() else { return };
        let current = self.path.as_deref() == Some(doc.path.as_path()) && matches!(self.status, Status::Ready);
        if !current || doc.edited() || doc.path == next || doc.modified.is_none() {
            return;
        }
        if self.nearby.iter().any(|n| n.path == doc.path) {
            return;
        }
        let decoded = Decoded {
            picture: doc.picture.clone(),
            format: doc.format,
            bytes: doc.bytes,
            modified: doc.modified,
        };
        self.nearby.push(Nearby { path: doc.path.clone(), state: Ahead::Done(Ok(decoded)) });
    }

    /// The neighbours to have ready: the next one in the direction of travel
    /// first, then the one behind.
    fn wanted_nearby(&self) -> Vec<PathBuf> {
        let len = self.files.len() as isize;
        let Some(index) = self.file_index().filter(|_| len > 1) else { return Vec::new() };
        let mut wanted: Vec<PathBuf> = Vec::new();
        for step in [self.direction, -self.direction] {
            let path = &self.files[(index as isize + step).rem_euclid(len) as usize];
            if Some(path.as_path()) != self.path.as_deref() && !wanted.contains(path) {
                wanted.push(path.clone());
            }
        }
        wanted
    }

    /// Drops what is no longer a neighbour and starts decoding the next
    /// neighbour that isn't ready yet. One decode runs at a time (the next
    /// starts when it lands): each briefly holds the whole image and its
    /// full-size texture, so two at once would double that peak.
    fn decode_nearby(&mut self, cx: &mut Context<Self>) {
        let wanted = self.wanted_nearby();
        for entry in std::mem::take(&mut self.nearby) {
            if wanted.contains(&entry.path) {
                self.nearby.push(entry);
            } else {
                self.retire_nearby(entry);
            }
        }
        // The shown image's full decode (see `upgrade`) goes first too.
        if self._upgrade.is_some() || self.nearby.iter().any(|n| matches!(n.state, Ahead::Decoding { .. })) {
            return;
        }
        if let Some(path) = wanted.into_iter().find(|path| self.nearby.iter().all(|n| &n.path != path)) {
            let work = cx.background_executor().spawn({
                let path = path.clone();
                async move { document::decode_ahead(&path, AHEAD_MAX_PIXELS) }
            });
            let task = cx.spawn({
                let path = path.clone();
                async move |this, cx| {
                    let result = work.await;
                    this.update(cx, |viewer, cx| viewer.decoded_ahead(path, result, cx)).ok();
                }
            });
            self.nearby.push(Nearby { path, state: Ahead::Decoding { _task: task } });
        }
    }

    /// A decode ahead finished: show it if it is the file being opened, else keep it.
    fn decoded_ahead(&mut self, path: PathBuf, result: Option<Result<Decoded>>, cx: &mut Context<Self>) {
        let Some(index) = self.nearby.iter().position(|n| n.path == path) else { return };
        let waited_for = self.awaiting == Some(self.load_gen) && self.path.as_ref() == Some(&path);
        match result {
            Some(result) if waited_for => {
                self.nearby.remove(index);
                self.awaiting = None;
                self.finish_load(path, result, cx);
            }
            Some(mut result) => {
                // Kept for later: only what showing it fitted needs. Its larger
                // textures were never uploaded, so they are simply let go.
                if let (Ok(decoded), Some(fit)) = (&mut result, self.screen) {
                    decoded.picture = decoded.picture.trimmed(fit).0;
                }
                self.nearby[index].state = Ahead::Done(result);
                self.decode_next(cx);
            }
            // Too large to decode ahead.
            None if waited_for => {
                self.nearby.remove(index);
                self.open(path, cx);
            }
            None => {
                self.nearby[index].state = Ahead::TooLarge;
                self.decode_next(cx);
            }
        }
    }

    /// Starts on the next neighbour, unless an image is being opened: then
    /// that goes first, and its neighbours follow once it is shown.
    fn decode_next(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.status, Status::Loading) {
            self.decode_nearby(cx);
        }
    }

    /// Whether `picture` (by its textures) is kept nearby.
    fn nearby_holds(&self, picture: &Picture) -> bool {
        self.nearby.iter().any(|n| match &n.state {
            Ahead::Done(Ok(decoded)) => decoded.picture.same(picture),
            _ => false,
        })
    }

    /// Lets go of a nearby image, freeing its textures if they were ever shown.
    fn retire_nearby(&mut self, entry: Nearby) {
        if let Ahead::Done(Ok(decoded)) = entry.state {
            let shown = self.doc.as_ref().is_some_and(|d| d.picture.same(&decoded.picture));
            if !shown {
                self.retired.extend(decoded.picture.levels);
            }
        }
    }

    /// Lists the images in `path`'s folder in the background (a big folder can
    /// take a while); until then the folder is just this one file.
    pub(crate) fn list_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.files = vec![path.to_path_buf()];
        let task = cx.background_executor().spawn({
            let path = path.to_path_buf();
            async move { document::siblings(&path) }
        });
        self._listing = Some(cx.spawn(async move |this, cx| {
            let files = task.await;
            this.update(cx, |viewer, cx| {
                let still_here = viewer.path.as_ref().is_some_and(|p| files.contains(p));
                if still_here {
                    viewer.files = files;
                    if matches!(viewer.status, Status::Ready | Status::Error(_)) {
                        viewer.decode_nearby(cx);
                    }
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Opens `path` once any unsaved edits to the open image are dealt with.
    pub(crate) fn open_checked(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_then(window, cx, move |viewer, _, cx| viewer.open(path, cx));
    }

    pub(crate) fn prompt_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update_in(cx, |viewer, window, cx| viewer.open_checked(path, window, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// Where the shown (or loading) file is in its folder.
    pub(crate) fn file_index(&self) -> Option<usize> {
        let path = self.path.as_deref()?;
        self.files.iter().position(|p| p == path)
    }

    /// Opens the next (`1`) or previous (`-1`) image in the folder, wrapping around.
    /// The next image is picked before asking about unsaved edits: saving them
    /// as a new file moves the window to that file and its fresh folder listing.
    pub(crate) fn step_file(&mut self, direction: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.len() < 2 {
            return;
        }
        let Some(index) = self.file_index() else { return };
        let len = self.files.len() as isize;
        let next = (index as isize + direction).rem_euclid(len) as usize;
        let path = self.files[next].clone();
        self.leave_then(window, cx, move |viewer, _, cx| {
            viewer.direction = direction;
            viewer.open(path, cx);
        });
    }
}
