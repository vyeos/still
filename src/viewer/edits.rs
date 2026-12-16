//! Rotate, flip, crop, undo and redo, run in the background one at a time, saving (over
//! the file or as a new one), and asking before unsaved edits are left behind.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::*;
use image::{DynamicImage, ImageFormat};

use super::{Step, Viewer, file_name};
use crate::document::{self, Edit, Picture, Turn};

/// How many crops keep the image from before them, for a quick undo (its
/// display textures are built again). Each costs the image, 3 to 4 bytes a
/// pixel for most photos; older crops undo by replaying.
const KEEP_BEFORE: usize = 2;

/// What to do once a save goes through (see [`Viewer::leave_then`]).
type AfterSave = Box<dyn FnOnce(&mut Viewer, &mut Window, &mut Context<Viewer>)>;

/// The "save your edits?" dialog is up: an image with unsaved edits is being
/// left, and `then` (open another, close the window…) waits for the answer.
pub struct Leaving {
    /// The file name the dialog asks about.
    pub name: SharedString,
    then: AfterSave,
}

/// The buttons of the unsaved-edits dialog.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LeaveAnswer {
    /// Write the edits over the file, then leave.
    Save,
    /// Write them to a new file, then leave.
    SaveAs,
    /// Leave without saving.
    Discard,
    /// Stay on the image.
    Cancel,
}

/// Pixel work done in the background, one job at a time, in order.
#[derive(Clone, Copy)]
pub enum Job {
    Apply(Edit),
    Undo,
    /// Applies the last undone edit again.
    Redo,
}

impl Viewer {
    pub(crate) fn busy(&self) -> bool {
        self.running.is_some() || !self.jobs.is_empty()
    }

    pub(crate) fn queue(&mut self, job: Job, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        self.jobs.push_back(job);
        self.run_next_job(cx);
    }

    /// Starts the next queued job unless one is running. Each job starts from the
    /// result of the one before it.
    ///
    /// The cheapest route is taken for each: a turn or flip moves the existing
    /// display textures' pixels instead of building new ones; undoing one turns
    /// back; undoing a crop builds textures for the image kept from before it.
    /// Only an old crop whose image was let go replays the edits from the
    /// original. Redo applies the edit again, the same way as the first time.
    ///
    /// Each job hands back, with its picture, the image as it was before the
    /// edit when it read it out (a crop always does; a turn only for the
    /// first edit, which needs it as the original).
    pub(crate) fn run_next_job(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Some(doc) = self.doc.as_ref() else {
            self.jobs.clear();
            return;
        };
        if doc.picture.partial {
            // Shown from its screen-size textures: the jobs run once the full
            // image is decoded (see `Viewer::upgrade`).
            return;
        }
        let Some(job) = self.jobs.pop_front() else { return };
        let generation = self.load_gen;
        let picture = doc.picture.clone();
        // The first edit also reads out the image as it is now, for undo to replay from.
        let keep_original = doc.original.is_none();
        let edit = match job {
            Job::Apply(edit) => Some(edit),
            Job::Undo => None,
            Job::Redo => {
                let Some(&edit) = doc.undone.last() else {
                    self.show_osd("Nothing to redo", cx);
                    return self.run_next_job(cx);
                };
                Some(edit)
            }
        };
        let work = match edit {
            Some(Edit::Turn(turn)) => cx.background_executor().spawn(async move {
                rayon::join(|| picture.turned(turn), || keep_original.then(|| picture.image()))
            }),
            Some(edit) => cx.background_executor().spawn(async move {
                let image = picture.image();
                (Picture::new(edit.apply(&image)), Some(image))
            }),
            None => {
                let Some(step) = doc.history.last() else {
                    self.show_osd("Nothing to undo", cx);
                    return self.run_next_job(cx);
                };
                match (step.edit, step.before.clone()) {
                    (Edit::Turn(turn), _) => {
                        cx.background_executor().spawn(async move { (picture.turned(turn.inverse()), None) })
                    }
                    (_, Some(before)) => cx.background_executor().spawn(async move { (Picture::new(before), None) }),
                    (_, None) => {
                        let original = doc.original.clone().expect("an edited image keeps its original");
                        let edits: Vec<Edit> = doc.history[..doc.history.len() - 1].iter().map(|s| s.edit).collect();
                        cx.background_executor()
                            .spawn(async move { (Picture::new(document::replay(&original, &edits)), None) })
                    }
                }
            }
        };
        self.running = Some(cx.spawn(async move |this, cx| {
            let (picture, prior) = work.await;
            this.update(cx, |viewer, cx| {
                viewer.running = None;
                if viewer.load_gen == generation {
                    viewer.finish_job(job, picture, prior, cx);
                }
                viewer.run_next_job(cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Shows a finished job's picture. `prior` is the image from before an
    /// edit, if the job read it out (see [`Viewer::run_next_job`]).
    fn finish_job(&mut self, job: Job, picture: Picture, prior: Option<Arc<DynamicImage>>, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_mut() else { return };
        let old = std::mem::replace(&mut doc.picture, picture);
        let before = (old.size().0 as f32, old.size().1 as f32);
        self.retired.extend(old.levels);
        let redone = match job {
            Job::Redo => doc.undone.pop(),
            // A new edit leaves nothing to redo.
            Job::Apply(_) => {
                doc.undone.clear();
                None
            }
            Job::Undo => None,
        };
        let applied = if let Job::Apply(edit) = job { Some(edit) } else { redone };
        let message = match applied {
            Some(edit) => {
                if doc.original.is_none() {
                    // The first edit: what it started from is the file's image.
                    // A crop shares it with the step's `before`.
                    doc.original = prior.clone();
                }
                let before = matches!(edit, Edit::Crop { .. }).then_some(prior).flatten();
                doc.history.push(Step { edit, before });
                // Keep the images from before the latest few crops only.
                let mut kept = 0;
                for step in doc.history.iter_mut().rev().filter(|s| s.before.is_some()) {
                    kept += 1;
                    if kept > KEEP_BEFORE {
                        step.before = None;
                    }
                }
                match edit {
                    _ if redone.is_some() => Some("Redo".to_string()),
                    Edit::Turn(_) => None,
                    Edit::Crop { w, h, .. } => Some(format!("Cropped to {w}×{h}")),
                }
            }
            None => {
                doc.undone.extend(doc.history.pop().map(|step| step.edit));
                if doc.history.is_empty() {
                    // Back to the file's pixels: `picture` is the original again.
                    doc.original = None;
                }
                Some("Undo".to_string())
            }
        };
        // Turning or flipping while cropping takes the crop rectangle along.
        if let (Some(crop), Some(Edit::Turn(turn))) = (self.crop.as_mut(), applied) {
            crop.rect = crop.rect.turned(turn, before);
            crop.portrait ^= turn.swaps_sides();
        }
        self.finish_glide();
        self.pan = (0., 0.);
        if let Some(message) = message {
            self.show_osd(message, cx);
        }
    }

    pub(crate) fn turn(&mut self, turn: Turn, cx: &mut Context<Self>) {
        self.queue(Job::Apply(Edit::Turn(turn)), cx);
    }

    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) {
        // Undo inside crop mode backs out of the crop first.
        if self.crop.is_some() {
            self.cancel_crop(cx);
            return;
        }
        self.queue(Job::Undo, cx);
    }

    pub(crate) fn redo(&mut self, cx: &mut Context<Self>) {
        // Not under an unfinished crop: the edit redone could be a crop itself.
        if self.crop.is_none() {
            self.queue(Job::Redo, cx);
        }
    }

    /// The open image has turns, flips or crops that aren't in any file yet.
    pub(crate) fn unsaved(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.edited())
    }

    /// Runs `then` (open another image, quit…) once the open image's edits are
    /// saved or let go. With unsaved edits it asks first, in Still's own dialog
    /// (see [`Viewer::answer_leave`]); `then` waits there until it is answered.
    pub(crate) fn leave_then(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if !self.unsaved() {
            return then(self, window, cx);
        }
        if self.leaving.is_some() {
            return;
        }
        let name = self.doc.as_ref().map(|d| file_name(&d.path)).unwrap_or_default();
        self.leaving = Some(Leaving { name: name.into(), then: Box::new(then) });
        // The dialog takes the keys: drop a half-typed zoom level, and make sure
        // focus is on the viewer (not the settings panel) so Enter and Esc reach it.
        self.zoom_entry = None;
        self.drag = None;
        window.focus(&self.focus_handle);
        cx.notify();
    }

    /// The unsaved-edits dialog was answered. Save and Save as run the waiting
    /// step only once the file is written; a failed or cancelled save keeps the
    /// image open. Don't save runs it straight away; Cancel drops it.
    pub(crate) fn answer_leave(&mut self, answer: LeaveAnswer, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Leaving { then, .. }) = self.leaving.take() else { return };
        cx.notify();
        match answer {
            LeaveAnswer::Save => self.save_over_then(window, cx, Some(then)),
            LeaveAnswer::SaveAs => self.save_as_then(window, cx, Some(then)),
            LeaveAnswer::Discard => then(self, window, cx),
            LeaveAnswer::Cancel => {}
        }
    }

    /// The window's close button (or Alt F4): closes at once without unsaved
    /// edits, otherwise asks and keeps the window open until answered.
    pub(crate) fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.unsaved() {
            return true;
        }
        self.leave_then(window, cx, |_, window, _| window.remove_window());
        false
    }

    /// Save (Ctrl S): writes the edits over the open file.
    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.unsaved() {
            if self.ready() {
                self.show_osd("No edits to save", cx);
            }
            return;
        }
        self.save_over_then(window, cx, None);
    }

    /// Save as (Ctrl Shift S): writes the image to a new file.
    pub(crate) fn save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_as_then(window, cx, None);
    }

    /// Writes the image over its own file, then runs `after` if that went
    /// through. A file Still can't write (an unknown extension) asks for a name.
    fn save_over_then(&mut self, window: &mut Window, cx: &mut Context<Self>, after: Option<AfterSave>) {
        if self.saving || self.busy() {
            return;
        }
        let Some(doc) = self.doc.as_ref() else { return };
        if !document::can_save(&doc.path) {
            return self.save_as_then(window, cx, after);
        }
        let (path, picture, generation) = (doc.path.clone(), doc.picture.clone(), self.load_gen);
        self.write(path, picture, generation, after, window, cx);
    }

    /// Asks for a new name (or the file itself, if picked), writes the image
    /// there, then runs `after` if the save went through.
    fn save_as_then(&mut self, window: &mut Window, cx: &mut Context<Self>, after: Option<AfterSave>) {
        if self.saving || self.busy() {
            return;
        }
        let Some(doc) = self.doc.as_ref() else { return };
        if doc.picture.partial {
            // Still decoding the full image, a moment after stepping to it.
            return;
        }
        let dir = doc.path.parent().map(Path::to_path_buf).unwrap_or_default();
        let stem = doc.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "image".into());
        let ext = doc.path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "png".into());
        let suggested = format!("{stem}-edited.{ext}");
        let picture = doc.picture.clone();
        let generation = self.load_gen;
        let target = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else { return };
            this.update_in(cx, |viewer, window, cx| viewer.write(path, picture, generation, after, window, cx)).ok();
        })
        .detach();
    }

    /// Writes `picture` to `path` in the background, then shows the file.
    fn write(
        &mut self,
        path: PathBuf,
        picture: Picture,
        generation: usize,
        after: Option<AfterSave>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        self.saving = true;
        cx.notify();
        let work = cx.background_executor().spawn({
            let (path, picture) = (path.clone(), picture.clone());
            async move { document::save(&picture.image(), &path) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |viewer, window, cx| {
                viewer.saving = false;
                match result {
                    Ok(bytes) => {
                        viewer.saved(path, picture, bytes, generation, cx);
                        if let Some(after) = after {
                            after(viewer, window, cx);
                        }
                    }
                    Err(err) => viewer.show_osd(format!("Couldn't save: {err}"), cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// After a save, the window shows the new file: its edits are now the original.
    fn saved(&mut self, path: PathBuf, picture: Picture, bytes: u64, generation: usize, cx: &mut Context<Self>) {
        self.show_osd(format!("Saved {}", file_name(&path)), cx);
        if self.load_gen != generation {
            return;
        }
        let Some(doc) = self.doc.as_mut() else { return };
        if !doc.picture.same(&picture) {
            // Edited again while saving: keep those edits, only note the new file.
            return;
        }
        doc.original = None;
        doc.history.clear();
        doc.undone.clear();
        doc.format = ImageFormat::from_path(&path).ok();
        doc.bytes = bytes;
        doc.path = path.clone();
        // A lossy format means the file holds slightly different pixels than the
        // screen: never keep this copy around as if it were the file's.
        doc.modified = None;
        self.title = file_name(&path).into();
        self.path = Some(path.clone());
        self.list_folder(&path, cx);
    }
}
