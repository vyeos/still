//! Rotate, crop and undo, run in the background one at a time, and saving a copy.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::*;
use image::{DynamicImage, ImageFormat};

use super::{Viewer, file_name};
use crate::document::{self, Edit, Picture};

/// Pixel work done in the background, one job at a time, in order.
#[derive(Clone, Copy)]
pub enum Job {
    Apply(Edit),
    Undo,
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

    pub(crate) fn rotate(&mut self, clockwise: bool, cx: &mut Context<Self>) {
        self.queue(Job::Apply(if clockwise { Edit::RotateCw } else { Edit::RotateCcw }), cx);
    }

    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) {
        // Undo inside crop mode backs out of the crop first.
        if self.crop.is_some() {
            self.cancel_crop(cx);
            return;
        }
        self.queue(Job::Undo, cx);
    }

    /// Saves the edited image under a new name (or over the file, if picked).
    pub(crate) fn prompt_save(&mut self, cx: &mut Context<Self>) {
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
        // A lossy format means the file holds slightly different pixels than the
        // screen: never keep this copy around as if it were the file's.
        doc.modified = None;
        self.title = file_name(&path).into();
        self.path = Some(path.clone());
        self.list_folder(&path, cx);
    }
}
