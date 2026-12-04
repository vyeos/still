//! Opening files and stepping through the images in their folder.

use std::path::{Path, PathBuf};

use gpui::*;

use super::{Doc, Status, Viewer, file_name};
use crate::document;

impl Viewer {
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

    pub(crate) fn prompt_open(&mut self, cx: &mut Context<Self>) {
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

    pub(crate) fn file_index(&self) -> Option<usize> {
        let path = self.current_path()?;
        self.files.iter().position(|p| p == path)
    }

    /// Opens the next (`1`) or previous (`-1`) image in the folder, wrapping around.
    pub(crate) fn step_file(&mut self, direction: isize, cx: &mut Context<Self>) {
        if self.files.len() < 2 {
            return;
        }
        let Some(index) = self.file_index() else { return };
        let len = self.files.len() as isize;
        let next = (index as isize + direction).rem_euclid(len) as usize;
        let path = self.files[next].clone();
        self.open(path, cx);
    }
}
