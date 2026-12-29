//! The image to and from elsewhere: the clipboard, the printer, the trash.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::*;

use super::ask::{Question, Role};
use super::{Viewer, file_name, short_name};
use crate::clipboard::{self, Pasted};
use crate::print::{self, Job, Outcome, Owner};
use crate::source::{Decoded, Source};
use crate::trash;

/// Deleted files that can be brought back with Undo.
const REMEMBERED: usize = 100;

impl Viewer {
    /// Copy (Ctrl C): the image as shown, edits and all.
    pub(crate) fn copy_image(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_ref().filter(|_| self.ready()) else { return };
        let picture = doc.whole_picture();
        let work = cx.background_executor().spawn(async move { clipboard::copy(&picture()?.image()) });
        self.show_osd("Copying…", cx);
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |viewer, cx| match result {
                Ok(()) => viewer.show_osd("Copied", cx),
                Err(err) => viewer.show_error(err.to_string(), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Paste (Ctrl V): opens the image, or the image file, in the clipboard.
    pub(crate) fn paste_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let work = cx.background_executor().spawn(async move {
            Ok(match clipboard::paste()? {
                Pasted::File(path) => Err(path),
                Pasted::Image(bytes) => {
                    let source = Arc::new(Source::from_bytes(bytes)?);
                    Ok(Decoded { picture: source.whole()?, source })
                }
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result: anyhow::Result<Result<Decoded, PathBuf>> = work.await;
            this.update_in(cx, |viewer, window, cx| match result {
                Ok(Err(path)) => viewer.open_checked(path, window, cx),
                Ok(Ok(decoded)) => viewer.leave_then(window, cx, move |viewer, _, cx| viewer.open_pasted(decoded, cx)),
                Err(err) => viewer.show_error(err.to_string(), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Print (Ctrl P): the image as shown, on one page.
    pub(crate) fn print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_ref().filter(|_| self.ready()) else { return };
        let (title, picture, owner) = (doc.name(), doc.whole_picture(), Owner::of(window));
        let page = cx.background_executor().spawn(async move { anyhow::Ok(Job::new(title, &picture()?)) });
        self.show_osd("Printing…", cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = async {
                let job = page.await?;
                let outcome = print::print(&job, owner).await?;
                anyhow::Ok((job, outcome))
            };
            let result = result.await;
            this.update(cx, |viewer, cx| match result {
                Ok((_, Outcome::Sent)) => viewer.show_osd("Sent to the printer", cx),
                Ok((_, Outcome::Cancelled)) => {}
                Ok((job, Outcome::Choose(printers))) => viewer.ask_for_printer(Arc::new(job), printers, cx),
                Err(err) => viewer.show_error(err.to_string(), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Without a print dialog of the system's: one answer for each printer.
    fn ask_for_printer(&mut self, job: Arc<Job>, printers: Vec<String>, cx: &mut Context<Self>) {
        let mut question = Question::new(format!("Print {}?", job.title), "On one page, as large as it fits.");
        for (i, printer) in printers.into_iter().take(6).enumerate() {
            let job = job.clone();
            let role = if i == 0 { Role::Usual } else { Role::Other };
            question = question.answer(role, printer.clone(), move |_, _, cx| {
                let work = cx.background_executor().spawn(async move { print::print_on(&job, &printer) });
                cx.spawn(async move |this, cx| {
                    let result = work.await;
                    this.update(cx, |viewer, cx| match result {
                        Ok(()) => viewer.show_osd("Sent to the printer", cx),
                        Err(err) => viewer.show_error(err.to_string(), cx),
                    })
                    .ok();
                })
                .detach();
            });
        }
        self.ask(question, cx);
    }

    /// Delete: moves the open file to the Recycle Bin or Trash and shows the
    /// next. Undo brings it back.
    pub(crate) fn delete_file(&mut self, cx: &mut Context<Self>) {
        // The file shown, not one still being opened.
        if self.saving || matches!(self.status, super::Status::Loading) {
            return;
        }
        let Some(path) = self.path.clone() else {
            if self.doc.is_some() {
                self.show_osd("This image isn't in a file", cx);
            }
            return;
        };
        if self.unsaved() {
            let question = Question::new(
                format!("Delete {}?", short_name(&file_name(&path))),
                format!("The file goes to the {}. Your edits aren't saved, and are lost.", trash::NAME),
            )
            .answer(Role::Loses, "Delete", move |viewer, _, cx| viewer.send_to_trash(path, cx));
            return self.ask(question, cx);
        }
        self.send_to_trash(path, cx);
    }

    fn send_to_trash(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let work = cx.background_executor().spawn({
            let path = path.clone();
            async move { trash::delete(&path) }
        });
        let generation = self.load_gen;
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |viewer, cx| match result {
                Ok(trashed) => {
                    viewer.deleted.push(trashed);
                    if viewer.deleted.len() > REMEMBERED {
                        viewer.deleted.remove(0);
                    }
                    viewer.after_delete(path, generation, cx);
                    let undo = super::keys::UNDO_KEYS;
                    viewer.show_note(format!("Moved to the {}. {undo} brings it back.", trash::NAME), cx);
                }
                Err(err) => {
                    let question = Question::new(
                        format!("Delete {} for good?", short_name(&file_name(&path))),
                        format!("{err} It can't be brought back."),
                    )
                    .answer(Role::Loses, "Delete for good", move |viewer, _, cx| {
                        match std::fs::remove_file(&path) {
                            Ok(()) => {
                                viewer.after_delete(path, generation, cx);
                                viewer.show_osd("Deleted", cx);
                            }
                            Err(err) => viewer.show_error(format!("Couldn't delete it: {err}"), cx),
                        }
                    });
                    viewer.ask(question, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// The file is gone: on to the next in the direction of travel.
    fn after_delete(&mut self, path: PathBuf, generation: usize, cx: &mut Context<Self>) {
        let next = (self.load_gen == generation).then(|| self.neighbour(self.direction));
        self.files.retain(|p| *p != path);
        match next {
            Some(Some(next)) => self.open(next, cx),
            Some(None) => self.close_image(cx),
            // Another image was opened meanwhile.
            None => cx.notify(),
        }
    }

    /// Undo with no edits left: the last deleted file comes back. Returns
    /// whether there was one.
    pub(super) fn bring_back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.unsaved() {
            return false;
        }
        let Some(trashed) = self.deleted.pop() else { return false };
        let work = cx.background_executor().spawn(async move {
            let result = trashed.restore();
            (trashed, result)
        });
        cx.spawn(async move |this, cx| {
            let (trashed, result) = work.await;
            this.update(cx, |viewer, cx| match result {
                Ok(()) => {
                    let path = trashed.path;
                    viewer.show_osd(format!("{} is back", file_name(&path)), cx);
                    if viewer.unsaved() {
                        return;
                    }
                    let same_folder = viewer.files.first().is_some_and(|f| f.parent() == path.parent());
                    if same_folder && !viewer.files.contains(&path) {
                        let place = crate::document::place_of(&viewer.files, &path);
                        viewer.files.insert(place, path.clone());
                    }
                    viewer.open(path, cx);
                }
                Err(err) => viewer.show_error(err.to_string(), cx),
            })
            .ok();
        })
        .detach();
        true
    }
}
