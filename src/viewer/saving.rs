//! Saving, over the file or as a new one, and asking before unsaved edits are
//! left behind.
//!
//! A save writes the opened file's pixels with the edits as they are when it is
//! asked for (see [`crate::save`]). It doesn't wait for the picture on screen,
//! and edits made while it runs stay unsaved.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::*;

use super::ask::{Question, Role};
use super::{Viewer, file_name, short_name};
use crate::document::Edit;
use crate::save::{self, Refused, Replace};
use crate::source::{Format, Parts, Source, Stamp};
use crate::trash;

/// What to do once a save goes through (see [`Viewer::leave_then`]).
pub(super) type Then = Box<dyn FnOnce(&mut Viewer, &mut Window, &mut Context<Viewer>)>;

/// One save on its way to the disk.
struct Write {
    path: PathBuf,
    format: Format,
    source: Arc<Source>,
    edits: Vec<Edit>,
    frame: usize,
    replace: Replace,
    /// The finished file, once it is encoded: asking about something in between
    /// doesn't do that again.
    bytes: Option<Arc<Vec<u8>>>,
    generation: usize,
    then: Option<Then>,
}

impl Viewer {
    /// Runs `then` (open another image, quit…) once the open image's edits are
    /// saved or let go. With unsaved edits it asks first; a save under way is
    /// waited for.
    pub(crate) fn leave_then(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.saving {
            self.save_next = Some(Some(Box::new(|viewer, window, cx| viewer.leave_then(window, cx, then))));
            return;
        }
        if !self.unsaved() {
            return then(self, window, cx);
        }
        if self.question.is_some() {
            return;
        }
        let Some(doc) = self.doc.as_ref() else { return };
        // One of the answers runs it.
        let then: std::rc::Rc<std::cell::Cell<Option<Then>>> =
            std::rc::Rc::new(std::cell::Cell::new(Some(Box::new(then))));
        let (over, new, away) = (then.clone(), then.clone(), then);
        let title = match doc.path {
            Some(_) => format!("Save your edits to {}?", short_name(&doc.name())),
            None => "Save the pasted image?".to_string(),
        };
        let text = match doc.path {
            Some(_) => "Turns, flips and crops you don't save are lost.",
            None => "It isn't in a file yet, and is lost if you leave it.",
        };
        let mut question = Question::new(title, text).answer(Role::Loses, "Don't save", move |viewer, window, cx| {
            away.take().into_iter().for_each(|then| then(viewer, window, cx));
        });
        if doc.path.is_some() {
            question = question.answer(Role::Other, "Save as…", move |viewer, window, cx| {
                viewer.save_as_then(window, cx, new.take())
            });
        }
        question = question
            .answer(Role::Usual, "Save", move |viewer, window, cx| viewer.save_over_then(window, cx, over.take()));
        self.ask(question, cx);
    }

    /// The window's close button (or Alt F4): closes at once without unsaved
    /// edits, otherwise asks and keeps the window open until answered.
    pub(crate) fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.unsaved() && !self.saving {
            return true;
        }
        self.leave_then(window, cx, |_, window, _| window.remove_window());
        false
    }

    /// Save (Ctrl S): writes the edits over the open file.
    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        if !self.unsaved() {
            return self.show_osd("No edits to save", cx);
        }
        self.save_over_then(window, cx, None);
    }

    /// Save as (Ctrl Shift S): writes the image to a new file.
    pub(crate) fn save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ready() {
            self.save_as_then(window, cx, None);
        }
    }

    /// Writes the image over its own file, then runs `then` if that went
    /// through. What can't go into that file asks for a name instead.
    fn save_over_then(&mut self, window: &mut Window, cx: &mut Context<Self>, then: Option<Then>) {
        let Some(doc) = self.doc.as_ref() else { return };
        if self.saving {
            // After the one under way.
            self.save_next = Some(then);
            return;
        }
        let Some(path) = doc.path.clone() else { return self.save_as_then(window, cx, then) };
        if let Some(why) = self.cannot_save_over() {
            let question = Question::new("Save as a new file?", why).answer(
                Role::Usual,
                "Save as…",
                move |viewer, window, cx| viewer.save_as_then(window, cx, then),
            );
            return self.ask(question, cx);
        }
        self.write_to(path, then, window, cx);
    }

    /// Whether Save writes over the open file, and doesn't ask for a new name.
    pub(crate) fn can_save_over(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.path.is_some()) && self.cannot_save_over().is_none()
    }

    /// Why saving over the open file isn't offered, if it isn't: it would lose
    /// more than the edits change.
    fn cannot_save_over(&self) -> Option<String> {
        let doc = self.doc.as_ref()?;
        let name = doc.name();
        // Saved as something else since, it holds only what is shown.
        let parts = if doc.own { Parts::One } else { doc.source.parts };
        let only = match parts {
            Parts::One if doc.format.writable() => return None,
            Parts::One => {
                return Some(format!(
                    "Still can open {} files but not write them, so {name} stays as it is. Your edits go into a new file.",
                    doc.format.name()
                ));
            }
            Parts::Frames => "is an animation, and Still saves only the frame you see".to_string(),
            Parts::Pages(pages) => format!("has {pages} pages, and Still saves only the first"),
            Parts::Sizes(sizes) => format!("holds the icon in {sizes} sizes, and Still saves only the largest"),
        };
        Some(format!("{name} {only}. The file stays as it is; your edits go into a new one."))
    }

    /// Asks for a new name (or the file itself, if picked), writes the image
    /// there, then runs `then` if the save went through.
    fn save_as_then(&mut self, window: &mut Window, cx: &mut Context<Self>, then: Option<Then>) {
        let Some(doc) = self.doc.as_ref() else { return };
        let (folder, suggested) =
            suggest(doc.path.as_deref(), doc.format, doc.source.parts, doc.edited(), doc.source.color);
        let generation = self.load_gen;
        let target = cx.prompt_for_new_path(&folder, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let path = match target.await {
                Ok(Ok(Some(path))) => path,
                Ok(Err(err)) => {
                    this.update(cx, |viewer, cx| viewer.show_error(format!("Can't ask for a file name. {err}"), cx))
                        .ok();
                    return;
                }
                _ => return,
            };
            this.update_in(cx, |viewer, window, cx| {
                if viewer.load_gen != generation {
                    return;
                }
                let same = viewer.doc.as_ref().is_some_and(|d| d.path.as_deref().is_some_and(|p| same_file(p, &path)));
                if same && viewer.cannot_save_over().is_some() {
                    return viewer.save_over_then(window, cx, then);
                }
                viewer.write_to(path, then, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn write_to(&mut self, path: PathBuf, then: Option<Then>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_ref() else { return };
        let mut path = path;
        if path.extension().is_none() {
            // A name typed without an ending gets the usual one, unless that is taken.
            path.set_extension(ending(doc.format, doc.source.color.has_alpha()));
            if path.exists() {
                return self.show_error(
                    format!("{} is there already. Type the whole name to replace it.", file_name(&path)),
                    cx,
                );
            }
        }
        let Some(format) = Format::of_name(&path).filter(|f| f.writable()) else {
            return self.show_error("Pick a file name ending in .png, .jpg, .webp, .bmp, .tiff, .gif or .ico.", cx);
        };
        let over = doc.path.as_deref().is_some_and(|open| same_file(open, &path));
        let write = Write {
            path,
            format,
            source: doc.source.clone(),
            edits: doc.history.clone(),
            frame: doc.frame(),
            replace: if over { Replace { expected: Some(doc.stamp), for_good: doc.own } } else { Replace::default() },
            bytes: None,
            generation: self.load_gen,
            then,
        };
        self.write(write, window, cx);
    }

    /// Encodes and writes in the background, then shows the file, or asks
    /// about what is in the way.
    fn write(&mut self, mut write: Write, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return self.show_osd("Still saving", cx);
        }
        self.saving = true;
        cx.notify();
        let work = cx.background_executor().spawn({
            let (path, source, edits) = (write.path.clone(), write.source.clone(), write.edits.clone());
            let (frame, format, replace, bytes) = (write.frame, write.format, write.replace, write.bytes.clone());
            async move {
                // Better known before the work than after.
                if let Err(changed) = save::check(&path, replace) {
                    return (bytes, Err(changed));
                }
                let bytes = match bytes {
                    Some(bytes) => bytes,
                    None => match save::encode(&source, &edits, frame, format) {
                        Ok(bytes) => Arc::new(bytes),
                        Err(err) => return (None, Err(Refused::Failed(err))),
                    },
                };
                let written = save::put(&path, &bytes, replace);
                (Some(bytes), written)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let (bytes, result) = work.await;
            write.bytes = bytes;
            this.update_in(cx, |viewer, window, cx| {
                viewer.saving = false;
                let next = viewer.save_next.take();
                match result {
                    Ok(stamp) => {
                        let then = write.then.take();
                        viewer.saved(write, stamp, cx);
                        // Edits made meanwhile are asked about again.
                        then.into_iter().for_each(|then| viewer.leave_then(window, cx, then));
                        if let Some(then) = next {
                            viewer.save_again(then, window, cx);
                        }
                    }
                    Err(Refused::Failed(err)) => viewer.show_error(format!("Couldn't save. {err}"), cx),
                    Err(refused) => viewer.ask_to_replace(write, refused, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A save asked for during the last one. Without new edits there is only
    /// what was to follow it.
    pub(super) fn save_again(&mut self, then: Option<Then>, window: &mut Window, cx: &mut Context<Self>) {
        match then {
            Some(then) => then(self, window, cx),
            None if self.unsaved() => self.save_over_then(window, cx, None),
            None => {}
        }
    }

    fn ask_to_replace(&mut self, mut write: Write, refused: Refused, cx: &mut Context<Self>) {
        let name = file_name(&write.path);
        let question = match refused {
            Refused::Changed => {
                write.replace.expected = None;
                write.replace.for_good = false;
                Question::new(
                    format!("Replace {}?", short_name(&name)),
                    format!(
                        "Another program changed it since you opened it here. That version would go to the {}.",
                        trash::NAME
                    ),
                )
            }
            _ => {
                write.replace.for_good = true;
                Question::new(
                    format!("Replace {} for good?", short_name(&name)),
                    format!("{refused} The file as it was would be gone. Save as a new file to keep both."),
                )
            }
        };
        let (path, then) = (write.path.clone(), write.then.take());
        let then = std::rc::Rc::new(std::cell::Cell::new(then));
        let again = then.clone();
        let question = question
            .answer(Role::Loses, "Replace", move |viewer, window, cx| {
                write.then = again.take();
                debug_assert_eq!(path, write.path);
                viewer.write(write, window, cx);
            })
            .answer(Role::Usual, "Save as…", move |viewer, window, cx| viewer.save_as_then(window, cx, then.take()));
        self.ask(question, cx);
    }

    /// After a save, the window shows the new file. The edits stay, to be undone.
    fn saved(&mut self, write: Write, stamp: Stamp, cx: &mut Context<Self>) {
        self.show_osd(format!("Saved {}", file_name(&write.path)), cx);
        if self.load_gen != write.generation {
            return;
        }
        let Some(doc) = self.doc.as_mut() else { return };
        doc.saved = write.edits;
        // The bytes this save was made from: if it went over the file, they are
        // all there is to undo to.
        doc.source = write.source;
        (doc.format, doc.stamp, doc.own) = (write.format, stamp, true);
        let moved = doc.path.as_ref() != Some(&write.path);
        doc.path = Some(write.path.clone());
        self.title = file_name(&write.path).into();
        self.path = Some(write.path.clone());
        if moved {
            self.list_folder(&write.path, cx);
        }
    }
}

/// Whether two names are the same file.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b || a.canonicalize().is_ok_and(|a| b.canonicalize().is_ok_and(|b| a == b))
}

/// The usual ending of a new file: the format's own if Still can write it, else
/// JPEG, or PNG for what JPEG has no room for.
fn ending(format: Format, alpha: bool) -> &'static str {
    match format {
        Format::Png => "png",
        Format::Gif => "gif",
        Format::WebP => "webp",
        Format::Bmp => "bmp",
        Format::Tiff => "tiff",
        Format::Ico => "ico",
        Format::Avif | Format::Heic if alpha => "png",
        Format::Jpeg | Format::Avif | Format::Heic => "jpg",
    }
}

/// The folder and name Save as starts with.
fn suggest(
    path: Option<&Path>,
    format: Format,
    parts: Parts,
    edited: bool,
    color: image::ColorType,
) -> (PathBuf, String) {
    let Some(path) = path else {
        let home =
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
        let pictures = home.join("Pictures");
        return (if pictures.is_dir() { pictures } else { home }, format!("{}.png", super::PASTED));
    };
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "image".into());
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned());
    let ext = match ext {
        // One frame is a picture like any other, better off without GIF's 256 colors.
        _ if edited && parts == Parts::Frames => "png".to_string(),
        Some(ext) if format.writable() && Format::of_name(path) == Some(format) => ext,
        _ => ending(format, color.has_alpha()).to_string(),
    };
    (folder, format!("{stem}-edited.{ext}"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::suggest;
    use crate::source::{Format, Parts};
    use image::ColorType::{Rgb8, Rgba8};

    #[test]
    fn a_name_to_start_with() {
        let name =
            |path: &str, format, parts, edited, color| suggest(Some(Path::new(path)), format, parts, edited, color).1;
        assert_eq!(name("p/a.JPG", Format::Jpeg, Parts::One, true, Rgb8), "a-edited.JPG");
        assert_eq!(name("p/a.heic", Format::Heic, Parts::One, true, Rgb8), "a-edited.jpg");
        assert_eq!(name("p/a.avif", Format::Avif, Parts::One, true, Rgba8), "a-edited.png");
        assert_eq!(name("p/a.gif", Format::Gif, Parts::Frames, true, Rgba8), "a-edited.png");
        assert_eq!(name("p/a.gif", Format::Gif, Parts::Frames, false, Rgba8), "a-edited.gif");
        // Called one thing and being another: by what it is.
        assert_eq!(name("p/a.png", Format::Jpeg, Parts::One, true, Rgb8), "a-edited.jpg");
        assert_eq!(name("p/a", Format::Png, Parts::One, true, Rgb8), "a-edited.png");
        assert_eq!(suggest(None, Format::Png, Parts::One, true, Rgb8).1, "Pasted image.png");
    }
}
