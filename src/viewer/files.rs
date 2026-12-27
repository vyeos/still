//! Opening files and stepping through the images in their folder.
//!
//! Stepping is made instant by decoding ahead: once an image is shown, the
//! next one in the direction of travel and the one behind are decoded in the
//! background and kept in [`Viewer::nearby`]. The image being left is kept
//! there too (if unedited), so stepping back costs nothing. Anything that is
//! no longer a neighbour is dropped, which bounds the memory to two images.
//!
//! A neighbour is kept at screen size: only the display textures that showing
//! it fitted needs (see [`Picture::trimmed`]), about 10 MB for any photo on a
//! 2560×1440 screen instead of about 200 MB for a 24 MP one. A JPEG is even
//! decoded at a fraction of its size. Stepping onto it shows it at once from
//! those; the whole image follows when it is needed, to zoom in or crop (see
//! [`Viewer::need_whole`]), and is let go of again a while after ([`REST`]).
//!
//! A decode can't be stopped half way, so [`DECODES`] at most run at once: with
//! the arrow key held, the ones for images already passed would otherwise pile
//! up, each with its memory.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::Result;
use gpui::*;

use super::{Doc, Status, Viewer, file_name};
use crate::document::{self, Picture};
use crate::family::panel::Page;
use crate::source::{self, Cancel, Decoded, Parts, Stamp};

/// Images larger than this are not decoded ahead unless they can be decoded at
/// a fraction of their size (JPEG): each briefly takes 5.3 bytes a pixel for
/// its display textures, more if it has more than 8 bits a channel. They load
/// when opened.
const AHEAD_MAX_PIXELS: u64 = 36_000_000;

/// Files decoded at once: the one the user waits for, and one that was started
/// for a file they have passed since.
const DECODES: usize = 2;

/// How long the whole image is kept once it is shown fitted again: zooming back
/// in right away shouldn't have to wait for another decode.
const REST: Duration = Duration::from_secs(5);

/// How often the open file's folder is looked at for new and removed images.
const WATCH: Duration = Duration::from_secs(2);

/// An image near the open one, decoded or being decoded.
pub struct Nearby {
    pub path: PathBuf,
    state: Ahead,
}

enum Ahead {
    Decoding(Cancel),
    Done(Result<Decoded>),
    /// Over [`AHEAD_MAX_PIXELS`]: decoded only when opened.
    TooLarge,
}

/// The file Still was started with, being decoded since before there was a window.
pub struct Prefetched {
    path: PathBuf,
    decoded: flume::Receiver<Result<Decoded>>,
}

impl Prefetched {
    /// Starts decoding `path`, for a window of about `fit` device pixels.
    pub fn start(path: PathBuf, fit: (u32, u32)) -> Self {
        let (send, decoded) = flume::bounded(1);
        let file = path.clone();
        std::thread::spawn(move || send.send(source::open(&file, Some(fit), &Cancel::default())));
        Self { path, decoded }
    }
}

impl Viewer {
    /// Opens `path`, decoding it in the background unless it was decoded ahead.
    /// The previous image stays on screen until the new one is ready, so
    /// stepping through a folder doesn't flash.
    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.start_opening(&path, cx);
        if let Some(index) = self.nearby.iter().position(|n| n.path == path) {
            match &self.nearby[index].state {
                Ahead::Decoding(_) => {
                    // Already on its way: take it when it lands.
                    self.awaiting = Some(self.load_gen);
                    cx.notify();
                    return;
                }
                Ahead::Done(Ok(decoded)) if Stamp::of(&path).ok() != Some(decoded.source.stamp) => {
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
        self.waiting = Some(path);
        self.decode_next(cx);
        cx.notify();
    }

    /// Opens the file Still was started with.
    pub(super) fn open_prefetched(&mut self, Prefetched { path, decoded }: Prefetched, cx: &mut Context<Self>) {
        self.start_opening(&path, cx);
        self.decoding += 1;
        let generation = self.load_gen;
        cx.spawn(async move |this, cx| {
            let result = decoded.recv_async().await.unwrap_or_else(|_| Err(anyhow::anyhow!("The file can't be read.")));
            this.update(cx, |viewer, cx| viewer.decoded(path, generation, result, cx)).ok();
        })
        .detach();
    }

    /// Leaves the open image for `path` (which still has to be decoded).
    fn start_opening(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.keep_outgoing(path);
        self.title = file_name(path).into();
        self.path = Some(path.to_path_buf());
        self.status = Status::Loading;
        self.leave_picture(cx);
        if self.files.iter().all(|p| p != path) {
            self.list_folder(path, cx);
        }
    }

    /// Ends everything that belongs to the image open until now.
    fn leave_picture(&mut self, cx: &mut Context<Self>) {
        if self.settings.read(cx).page() == Page::Shortcuts {
            self.settings_open = false;
        }
        self.drag = None;
        self.crop = None;
        self.running = None;
        self.load_gen += 1;
        self.awaiting = None;
        self.waiting = None;
        self._rest = None;
        self.loading.cancel();
    }

    /// Shows an image that isn't in a file: a pasted one.
    pub(super) fn open_pasted(&mut self, decoded: Decoded, cx: &mut Context<Self>) {
        self.leave_picture(cx);
        self.path = None;
        self.files.clear();
        self._watch = None;
        self.set_doc(Some(Doc::new(None, decoded)));
        self.title = super::PASTED.into();
        self.status = Status::Ready;
        cx.notify();
    }

    /// Nothing open: the last image of the folder is gone.
    pub(super) fn close_image(&mut self, cx: &mut Context<Self>) {
        self.leave_picture(cx);
        self.path = None;
        self.files.clear();
        self._watch = None;
        self.set_doc(None);
        self.title = SharedString::default();
        self.status = Status::Idle;
        self.info_open = false;
        cx.notify();
    }

    /// A file that was being opened is decoded, or can't be.
    fn decoded(&mut self, path: PathBuf, generation: usize, result: Result<Decoded>, cx: &mut Context<Self>) {
        self.decoding -= 1;
        if self.load_gen == generation {
            self.finish_load(path, result, cx);
        } else if let Ok(decoded) = result {
            // Passed already, but closer to where the user is going than what
            // is on screen: with the arrow key held, the images fly by.
            if matches!(self.status, Status::Loading) && self.doc.as_ref().is_none_or(|d| !d.edited()) {
                self.set_doc(Some(Doc::new(Some(path), decoded)));
                cx.notify();
            }
        }
        self.decode_next(cx);
    }

    /// Shows a decoded file (or why it couldn't be), then decodes its neighbours.
    fn finish_load(&mut self, path: PathBuf, result: Result<Decoded>, cx: &mut Context<Self>) {
        match result {
            Ok(decoded) => {
                let (cut_short, parts) = (decoded.source.cut_short, decoded.source.parts);
                self.set_doc(Some(Doc::new(Some(path), decoded)));
                self.status = Status::Ready;
                if cut_short {
                    self.show_error("This file is cut short: the end of the picture is missing.", cx);
                } else if let Parts::Pages(pages) = parts {
                    self.show_osd(format!("Page 1 of {pages}"), cx);
                }
            }
            Err(err) => {
                self.set_doc(None);
                self.status = Status::Error(err.to_string());
            }
        }
        self.decode_next(cx);
        cx.notify();
    }

    /// Lets go of the whole image once it has been shown fitted for a while: a
    /// 50 MP photo takes 250 MB, a copy that fills the window about 12.
    /// Called every frame.
    pub(crate) fn rest_whole(&mut self, cx: &mut Context<Self>) {
        if !self.whole_idle() {
            self._rest = None;
        } else if self._rest.is_none() {
            self._rest = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REST).await;
                let now = this.update(cx, |viewer, _| Some((viewer.doc.as_ref()?.picture.clone(), viewer.screen?)));
                let Ok(Some((picture, fit))) = now else { return };
                // Of the right size already, unless the window's changed.
                let fitted = cx.background_executor().spawn(async move { picture.fitted(fit) }).await;
                this.update(cx, |viewer, cx| {
                    viewer._rest = None;
                    if viewer.whole_idle()
                        && viewer.screen == Some(fit)
                        && let Some(doc) = viewer.doc.as_mut().filter(|doc| doc.picture.same(&fitted))
                    {
                        viewer.retired.extend(doc.shed(&fitted, fit));
                        cx.notify();
                    }
                })
                .ok();
            }));
        }
    }

    /// Nothing under way needs more of the image than showing it fitted does.
    fn whole_idle(&self) -> bool {
        let fitted = self.zoom.is_none() && self.glide.is_none() && self.zoom_entry.is_none();
        let quiet = self.crop.is_none() && self.running.is_none() && !self.saving && self.ready();
        fitted && quiet && self.doc.as_ref().zip(self.screen).is_some_and(|(doc, fit)| doc.can_shed(fit))
    }

    fn set_doc(&mut self, doc: Option<Doc>) {
        if let Some(old) = self.doc.take() {
            // Kept nearby at screen size: those textures stay uploaded for when
            // it comes back.
            let kept = self.nearby_levels(&old.picture);
            self.retired.extend(old.picture.levels.into_iter().filter(|l| kept.iter().all(|k| !Arc::ptr_eq(k, l))));
        }
        self.doc = doc;
        self.crop = None;
        self.glide = None;
        self.zoom = None;
        self.pan = (0., 0.);
    }

    /// Before leaving the shown image for `next`, keeps it nearby if it is
    /// still what its file holds, so stepping back shows it at once.
    fn keep_outgoing(&mut self, next: &Path) {
        let Some(doc) = self.doc.as_ref() else { return };
        let Some(path) = doc.path.clone().filter(|p| p != next && self.path.as_ref() == Some(p)) else { return };
        if !doc.as_opened() || doc.playing.is_some() || !matches!(self.status, Status::Ready) {
            return;
        }
        if self.nearby.iter().any(|n| n.path == path) {
            return;
        }
        let picture = self.screen.map_or_else(|| doc.picture.clone(), |fit| doc.picture.trimmed(fit).0);
        let source = Arc::new(doc.source.without_data());
        self.nearby.push(Nearby { path, state: Ahead::Done(Ok(Decoded { source, picture })) });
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

    /// Starts the decode that matters most now, if there is room for one: the
    /// file being opened, then its neighbours, one at a time.
    pub(super) fn decode_next(&mut self, cx: &mut Context<Self>) {
        if self.decoding < DECODES {
            if let Some(path) = self.waiting.take() {
                self.loading = Cancel::default();
                let (generation, fit, cancel) = (self.load_gen, self.screen, self.loading.clone());
                let file = path.clone();
                let work = cx.background_executor().spawn(async move { source::open(&file, fit, &cancel) });
                self.decoding += 1;
                cx.spawn(async move |this, cx| {
                    let result = work.await;
                    this.update(cx, |viewer, cx| viewer.decoded(path, generation, result, cx)).ok();
                })
                .detach();
            }
        }
        if !matches!(self.status, Status::Loading) {
            self.decode_nearby(cx);
        }
    }

    /// Drops what is no longer a neighbour and starts decoding the next
    /// neighbour that isn't ready yet, unless something else is being decoded.
    fn decode_nearby(&mut self, cx: &mut Context<Self>) {
        let wanted = self.wanted_nearby();
        for entry in std::mem::take(&mut self.nearby) {
            if wanted.contains(&entry.path) {
                self.nearby.push(entry);
            } else {
                self.retire_nearby(entry);
            }
        }
        if self.decoding > 0 {
            return;
        }
        let Some(path) = wanted.into_iter().find(|path| self.nearby.iter().all(|n| &n.path != path)) else { return };
        let (file, fit, cancel) = (path.clone(), self.screen, Cancel::default());
        self.nearby.push(Nearby { path: path.clone(), state: Ahead::Decoding(cancel.clone()) });
        let work =
            cx.background_executor().spawn(async move { source::open_ahead(&file, fit, AHEAD_MAX_PIXELS, &cancel) });
        self.decoding += 1;
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |viewer, cx| viewer.decoded_ahead(path, result, cx)).ok();
        })
        .detach();
    }

    /// A decode ahead finished: show it if it is the file being opened, else keep it.
    fn decoded_ahead(&mut self, path: PathBuf, result: Option<Result<Decoded>>, cx: &mut Context<Self>) {
        self.decoding -= 1;
        let index = self.nearby.iter().position(|n| n.path == path && matches!(n.state, Ahead::Decoding(_)));
        if let Some(index) = index {
            let waited_for = self.awaiting == Some(self.load_gen) && self.path.as_ref() == Some(&path);
            match result {
                Some(result) if waited_for => {
                    self.nearby.remove(index);
                    self.awaiting = None;
                    return self.finish_load(path, result, cx);
                }
                // Too large to decode ahead.
                None if waited_for => {
                    self.nearby.remove(index);
                    self.awaiting = None;
                    self.waiting = Some(path);
                }
                Some(result) => self.nearby[index].state = Ahead::Done(result),
                None => self.nearby[index].state = Ahead::TooLarge,
            }
        }
        self.decode_next(cx);
    }

    /// The textures of `picture` that are kept nearby.
    fn nearby_levels(&self, picture: &Picture) -> Vec<Arc<RenderImage>> {
        let same = self.nearby.iter().find_map(|n| match &n.state {
            Ahead::Done(Ok(decoded)) if decoded.picture.same(picture) => Some(decoded.picture.levels.clone()),
            _ => None,
        });
        same.unwrap_or_default()
    }

    /// Lets go of a nearby image, freeing its textures if they were ever shown.
    fn retire_nearby(&mut self, entry: Nearby) {
        match entry.state {
            Ahead::Decoding(cancel) => cancel.cancel(),
            Ahead::Done(Ok(decoded)) => {
                if !self.doc.as_ref().is_some_and(|d| d.picture.same(&decoded.picture)) {
                    self.retired.extend(decoded.picture.levels);
                }
            }
            _ => {}
        }
    }

    /// Lists the images in `path`'s folder in the background (a big folder can
    /// take a while); until then the folder is just this one file. From then on
    /// the list follows the folder.
    pub(crate) fn list_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.files = vec![path.to_path_buf()];
        self.refresh_folder(path.to_path_buf(), cx);
        let Some(folder) = path.parent().map(Path::to_path_buf) else { return };
        self._watch = Some(cx.spawn(async move |this, cx| {
            // A folder's time changes when a name in it is added or removed.
            let stamp = |folder: PathBuf| async move { changed_at(&folder) };
            let mut last = cx.background_executor().spawn(stamp(folder.clone())).await;
            loop {
                cx.background_executor().timer(WATCH).await;
                let now = cx.background_executor().spawn(stamp(folder.clone())).await;
                if now == last {
                    continue;
                }
                last = now;
                let refreshed = this.update(cx, |viewer, cx| {
                    if let Some(path) = viewer.path.clone() {
                        viewer.refresh_folder(path, cx);
                    }
                });
                if refreshed.is_err() {
                    return;
                }
            }
        }));
    }

    fn refresh_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { document::siblings(&path) }
        });
        self._listing = Some(cx.spawn(async move |this, cx| {
            let files = task.await;
            this.update(cx, |viewer, cx| {
                let still_here = viewer.path.as_ref().is_some_and(|p| p.parent() == path.parent());
                if still_here && viewer.files != files && !files.is_empty() {
                    viewer.files = files;
                    viewer.decode_next(cx);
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

    /// The next (`1`) or previous (`-1`) image in the folder that is still
    /// there, wrapping around.
    pub(super) fn neighbour(&self, direction: isize) -> Option<PathBuf> {
        neighbour(&self.files, self.path.as_deref()?, direction, Path::exists)
    }

    /// Opens the next (`1`) or previous (`-1`) image in the folder.
    /// The next image is picked before asking about unsaved edits: saving them
    /// as a new file moves the window to that file and its fresh folder listing.
    pub(crate) fn step_file(&mut self, direction: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.neighbour(direction) else { return };
        self.leave_then(window, cx, move |viewer, _, cx| {
            viewer.direction = direction;
            viewer.open(path, cx);
        });
    }
}

fn changed_at(folder: &Path) -> Option<SystemTime> {
    std::fs::metadata(folder).and_then(|m| m.modified()).ok()
}

/// The file `direction` from `path` in `files`, skipping the ones not `there`.
/// `path` may itself be gone from the list: its place in the order is what counts.
fn neighbour(files: &[PathBuf], path: &Path, direction: isize, there: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let len = files.len() as isize;
    let place = files.iter().position(|p| p == path).map(|i| i as isize);
    // Between two files: the one after it is one step on already.
    let start = place.unwrap_or_else(|| {
        let after = document::place_of(files, path) as isize;
        if direction > 0 { after - 1 } else { after }
    });
    (1..=len)
        .map(|n| &files[(start + direction * n).rem_euclid(len) as usize])
        .find(|p| *p != path && there(p))
        .cloned()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::neighbour;

    #[test]
    fn stepping_skips_what_is_gone() {
        let files: Vec<PathBuf> = ["a1.png", "a2.png", "a3.png", "a10.png"].map(PathBuf::from).to_vec();
        let step = |from: &str, direction: isize, gone: &[&str]| {
            let there = |p: &Path| gone.iter().all(|g| p != Path::new(g));
            neighbour(&files, Path::new(from), direction, there).map(|p| p.to_string_lossy().into_owned())
        };
        assert_eq!(step("a2.png", 1, &[]).unwrap(), "a3.png");
        assert_eq!(step("a10.png", 1, &[]).unwrap(), "a1.png");
        assert_eq!(step("a2.png", 1, &["a3.png"]).unwrap(), "a10.png");
        assert_eq!(step("a1.png", -1, &["a10.png"]).unwrap(), "a3.png");
        assert_eq!(step("a2.png", 1, &["a1.png", "a3.png", "a10.png"]), None);
        // The open file was removed or renamed: on from where it was.
        assert_eq!(step("a4.png", 1, &[]).unwrap(), "a10.png");
        assert_eq!(step("a4.png", -1, &[]).unwrap(), "a3.png");
        assert_eq!(step("a11.png", 1, &[]).unwrap(), "a1.png");
        assert_eq!(neighbour(&[], Path::new("a.png"), 1, |_| true), None);
        assert_eq!(neighbour(&files[..1], &files[0], 1, |_| true), None);
    }
}
