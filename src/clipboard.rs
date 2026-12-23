//! Images through the clipboard, both ways. GPUI's own clipboard takes only text
//! on Linux, so this has its own.
//!
//! None of it is quick for a large image: not for the UI thread.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Result, anyhow, bail};
use arboard::{Clipboard, Error, ImageData};
use image::{DynamicImage, ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

/// Kept open: on Linux what was copied lives only as long as this.
static BOARD: Mutex<Option<Clipboard>> = Mutex::new(None);

fn with<T>(work: impl FnOnce(&mut Clipboard) -> Result<T, Error>) -> Result<T, Error> {
    let mut board = BOARD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let open = match board.as_mut() {
        Some(open) => open,
        None => board.insert(Clipboard::new()?),
    };
    work(open)
}

pub fn copy(image: &DynamicImage) -> Result<()> {
    let rgba = image.to_rgba8();
    let (width, height) = (rgba.width() as usize, rgba.height() as usize);
    with(|board| board.set_image(ImageData { width, height, bytes: rgba.into_raw().into() }))
        .map_err(|err| anyhow!("Can't copy the image: {err}"))
}

/// What a paste brings.
#[derive(Debug)]
pub enum Pasted {
    /// A copied file, or the path of one as text.
    File(PathBuf),
    /// An image as the bytes of a PNG file.
    Image(Vec<u8>),
}

pub fn paste() -> Result<Pasted> {
    if let Some(path) = with(|board| board.get().file_list()).ok().and_then(|files| files.into_iter().next()) {
        return Ok(Pasted::File(path));
    }
    if let Ok(image) = with(|board| board.get_image()) {
        return as_png(image).map(Pasted::Image);
    }
    let text = with(|board| board.get_text()).unwrap_or_default();
    match file_in(&text) {
        Some(path) => Ok(Pasted::File(path)),
        None => bail!("There's no image to paste."),
    }
}

/// The file a line of text names, if there is one.
fn file_in(text: &str) -> Option<PathBuf> {
    let line = text.trim().trim_matches('"');
    if line.is_empty() || line.contains('\n') {
        return None;
    }
    let path = crate::platform::file_url_to_path(line).unwrap_or_else(|| line.into());
    (path.is_absolute() && path.is_file()).then_some(path)
}

fn as_png(image: ImageData) -> Result<Vec<u8>> {
    let mut rgba = image.bytes.into_owned();
    let pixels = rgba.as_chunks_mut::<4>().0;
    // Some programs leave the transparency out, which reads as all of it.
    if pixels.iter().all(|p| p[3] == 0) {
        pixels.iter_mut().for_each(|p| p[3] = 255);
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(&rgba, image.width as u32, image.height as u32, ExtendedColorType::Rgba8)?;
    Ok(png)
}

/// Hands what was copied to the system before Still ends, where it can.
pub fn close() {
    if let Ok(mut board) = BOARD.lock() {
        board.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Source;

    #[test]
    fn text_that_names_a_file() {
        let dir = crate::save::tests::folder("paste");
        let path = dir.join("a b.png");
        std::fs::write(&path, b"x").unwrap();
        assert_eq!(file_in(&format!(" \"{}\"\n", path.display())), Some(path.clone()));
        #[cfg(unix)]
        assert_eq!(file_in(&format!("file://{}/a%20b.png", dir.display())), Some(path.clone()));
        assert_eq!(file_in("just words"), None);
        assert_eq!(file_in(&dir.display().to_string()), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_transparency_is_none() {
        let image = ImageData { width: 2, height: 1, bytes: vec![1, 2, 3, 0, 4, 5, 6, 0].into() };
        let source = Source::from_bytes(as_png(image).unwrap()).unwrap();
        assert_eq!(source.pixels().unwrap().as_bytes(), [1, 2, 3, 255, 4, 5, 6, 255]);
    }

    /// Through the system's clipboard. A machine without a screen has none.
    #[test]
    fn copied_and_pasted() {
        if cfg!(target_os = "linux") && std::env::var_os("DISPLAY").is_none() {
            eprintln!("no display: the clipboard wasn't tried");
            return;
        }
        let image = crate::source::tests::photo(30, 20);
        copy(&image).unwrap();
        let Pasted::Image(png) = paste().unwrap() else { panic!("not an image") };
        let back = Source::from_bytes(png).unwrap().pixels().unwrap();
        assert_eq!(back.to_rgb8(), image.to_rgb8());
        close();
    }
}
