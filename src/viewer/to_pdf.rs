//! Images to PDF: several image files as the pages of one document.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow};
use gpui::*;

use super::{Viewer, file_name};
use crate::document::{self, Picture};
use crate::pdf::{FINE, Images};
use crate::save::{self, Replace};
use crate::source::{self, Cancel};

/// Makes the open image's picture, edits and all.
type Edited = (PathBuf, Box<dyn FnOnce() -> Result<Picture> + Send>);

impl Viewer {
    /// Images to PDF (Ctrl Shift P): asks for the images, then for the
    /// document's name, and writes it. The files stay as they are.
    pub(crate) fn images_to_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return self.show_osd("Still saving", cx);
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let mut images = match picked.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => paths,
                Ok(Err(err)) => {
                    this.update(cx, |viewer, cx| viewer.show_error(format!("Can't ask for files. {err}"), cx)).ok();
                    return;
                }
                _ => return,
            };
            // Dialogs give them in no order to rely on.
            document::sort_by_name(&mut images);
            let (folder, name) = suggest(&images[0]);
            let Ok(target) = cx.update(|_, cx| cx.prompt_for_new_path(&folder, Some(&name))) else { return };
            match target.await {
                Ok(Ok(Some(path))) => {
                    this.update_in(cx, |viewer, window, cx| viewer.write_pdf(images, path, window, cx)).ok();
                }
                Ok(Err(err)) => {
                    this.update(cx, |viewer, cx| viewer.show_error(format!("Can't ask for a file name. {err}"), cx))
                        .ok();
                }
                _ => {}
            }
        })
        .detach();
    }

    fn write_pdf(&mut self, images: Vec<PathBuf>, given: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return self.show_osd("Still saving", cx);
        }
        let path = with_pdf_ending(given.clone());
        if path != given && path.exists() {
            // The dialog asked about the name it was given, not this one.
            let name = file_name(&path);
            return self.show_error(format!("{name} is there already. Type the whole name to replace it."), cx);
        }
        // The open image goes in as it is shown.
        let edited: Option<Edited> = self
            .doc
            .as_ref()
            .filter(|doc| doc.edited())
            .and_then(|doc| Some((doc.path.clone()?, Box::new(doc.whole_picture()) as Box<_>)));
        // Closing the window waits for this, as it does for a save.
        self.saving = true;
        let count = images.len();
        self.show_osd(progress(1, count), cx);
        let (tell, told) = flume::unbounded();
        let work = cx.background_executor().spawn({
            let path = path.clone();
            async move {
                let pdf = make(&images, edited, |page| _ = tell.send(page))?;
                save::put(&path, &pdf, Replace::default()).map_err(|refused| anyhow!("{refused}"))
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(page) = told.recv_async().await {
                this.update(cx, |viewer, cx| viewer.show_osd(progress(page, count), cx)).ok();
            }
            let result = work.await;
            this.update_in(cx, |viewer, window, cx| {
                viewer.saving = false;
                match result {
                    Ok(_) => {
                        let pages = if count == 1 { "1 page".to_string() } else { format!("{count} pages") };
                        viewer.show_osd(format!("Saved {} · {pages}", file_name(&path)), cx);
                    }
                    Err(err) => viewer.show_error(format!("Couldn't make the PDF. {err}"), cx),
                }
                if let Some(then) = viewer.save_next.take() {
                    viewer.save_again(then, window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

fn progress(page: usize, count: usize) -> String {
    format!("Making the PDF, page {page} of {count}")
}

/// The document, a page for each image in turn. One image is decoded at a time,
/// so many of them take no more memory than one, and their JPEGs.
fn make(images: &[PathBuf], mut edited: Option<Edited>, on_page: impl Fn(usize)) -> Result<Vec<u8>> {
    let mut pdf = Images::new();
    for (i, path) in images.iter().enumerate() {
        on_page(i + 1);
        let picture = match edited.take_if(|(open, _)| open == path) {
            Some((_, picture)) => picture(),
            None => source::open(path, Some((FINE, FINE)), &Cancel::default()).map(|decoded| decoded.picture),
        };
        picture.and_then(|picture| pdf.add(&picture)).with_context(|| file_name(path)).map_err(|err| anyhow!("{err:#}"))?;
    }
    Ok(pdf.finish())
}

/// The folder and name to start with: beside the first image, and called like it.
fn suggest(first: &Path) -> (PathBuf, String) {
    let stem = first.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "images".into());
    (first.parent().map(Path::to_path_buf).unwrap_or_default(), format!("{stem}.pdf"))
}

/// The document is a PDF whatever name the dialog was given.
fn with_pdf_ending(path: PathBuf) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return path;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".pdf");
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    // Not everything above: GPUI has a `test` of its own.
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    use super::{Edited, file_name, make, suggest, with_pdf_ending};
    use crate::document::{self, Picture};
    use crate::pdf::tests::check_index;
    use crate::save;
    use crate::source::Format;
    use crate::source::tests::{encoded, photo};

    #[test]
    fn files_become_pages_in_order() {
        let dir = save::tests::folder("to-pdf");
        let write = |name: &str, format, size: (u32, u32)| {
            let path = dir.join(name);
            std::fs::write(&path, encoded(&photo(size.0, size.1), format)).unwrap();
            path
        };
        let mut paths = vec![
            write("page 10.png", Format::Png, (40, 20)),
            write("page 2.jpg", Format::Jpeg, (20, 40)),
            write("Page 1.png", Format::Png, (30, 30)),
        ];
        document::sort_by_name(&mut paths);
        let names: Vec<String> = paths.iter().map(|p| file_name(p)).collect();
        assert_eq!(names, ["Page 1.png", "page 2.jpg", "page 10.png"]);

        // The open one, turned but not saved, goes in turned.
        let turned = Picture::new(&photo(40, 20));
        let edited: Edited = (paths[0].clone(), Box::new(move || Ok(turned)));
        let told = RefCell::new(Vec::new());
        let pdf = make(&paths, Some(edited), |page| told.borrow_mut().push(page)).unwrap();
        assert_eq!(told.into_inner(), [1, 2, 3]);
        assert_eq!(check_index(&pdf), 11);
        let text = String::from_utf8_lossy(&pdf);
        let at = |size: &str| text.find(size).unwrap_or_else(|| panic!("no {size}"));
        assert!(at("/Width 40 /Height 20") < at("/Width 20 /Height 40"));
        assert!(!text.contains("/Width 30 /Height 30"));

        // One that can't be read is named, and nothing is made.
        let bad = dir.join("notes.txt");
        std::fs::write(&bad, "words").unwrap();
        let err = make(&[paths[0].clone(), bad], None, |_| {}).unwrap_err().to_string();
        assert!(err.starts_with("notes.txt: "), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_name_to_start_with_and_its_ending() {
        assert_eq!(suggest(Path::new("/a/IMG_1.jpg")), (PathBuf::from("/a"), "IMG_1.pdf".to_string()));
        assert_eq!(with_pdf_ending("/a/work".into()), PathBuf::from("/a/work.pdf"));
        assert_eq!(with_pdf_ending("/a/week 1.2".into()), PathBuf::from("/a/week 1.2.pdf"));
        assert_eq!(with_pdf_ending("/a/work.PDF".into()), PathBuf::from("/a/work.PDF"));
    }
}
