//! Printing the image on screen through the system's own print dialog.
//!
//! - Windows ([`system`] in windows.rs): the common print dialog, then the page
//!   drawn onto the printer.
//! - macOS (macos.rs): a print panel on the window.
//! - Linux (linux.rs): the desktop's print portal takes a one-page PDF; without
//!   a portal, the same PDF goes to a CUPS printer.
//!
//! Every system prints the same page: the image as shown, edits and all, as
//! large as fits, turned along with the longer side of the paper.

use anyhow::Result;
use image::{DynamicImage, RgbImage};

use crate::document::{self, Picture};

#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
mod pdf;
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "linux.rs")]
mod system;

pub use system::{Owner, print};

/// Pixels along the longer side of a page: 300 a sheet of A4's inch and more.
/// Finer than that a printer doesn't show, and would only take longer.
const FINE: f32 = 3600.;

/// What to print.
pub struct Job {
    /// For the queue: the file's name.
    pub title: String,
    pub pixels: RgbImage,
}

/// How it ended, when nothing went wrong.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Sent,
    Cancelled,
    /// There is no system dialog to ask with: these printers are there, the usual
    /// one first. Printing starts with [`print_on`].
    Choose(Vec<String>),
}

/// Prints on one of the printers an [`Outcome::Choose`] listed.
pub fn print_on(job: &Job, printer: &str) -> Result<()> {
    #[cfg(not(any(windows, target_os = "macos")))]
    return system::print_on(job, printer);
    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = (job, printer);
        unreachable!("this system has a print dialog")
    }
}

impl Job {
    /// The picture on white paper. Slow for a large one: not for the UI thread.
    pub fn new(title: String, picture: &Picture) -> Job {
        let (w, h) = picture.size();
        let level = picture.level_for((FINE * w as f32 / w.max(h).max(1) as f32).min(w as f32));
        let (w, h) = document::level_size(level);
        let bytes = level.as_bytes(0).expect("a texture has one frame");
        let on_white = |c: u8, alpha: u32| ((c as u32 * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        let rgb = bytes.as_chunks::<4>().0.iter().flat_map(|&[b, g, r, a]| [r, g, b].map(|c| on_white(c, a as u32)));
        Job { title, pixels: RgbImage::from_raw(w, h, rgb.collect()).expect("buffer matches its size") }
    }

    /// The same turned if it would be larger on a `page` that way.
    fn along(&self, page: (f64, f64)) -> std::borrow::Cow<'_, RgbImage> {
        let (w, h) = self.pixels.dimensions();
        if (w > h) == (page.0 > page.1) || w == h || page.0 == page.1 {
            return std::borrow::Cow::Borrowed(&self.pixels);
        }
        let turned = document::pose_image(&DynamicImage::ImageRgb8(self.pixels.clone()), document::Turn::Left.into());
        std::borrow::Cow::Owned(turned.into_rgb8())
    }
}

/// Where an image goes in an area, as large as fits and in the middle: x, y, width, height.
fn fitted(image: (u32, u32), area: (f64, f64)) -> (f64, f64, f64, f64) {
    let (iw, ih) = (image.0.max(1) as f64, image.1.max(1) as f64);
    let scale = (area.0 / iw).min(area.1 / ih);
    let (w, h) = (iw * scale, ih * scale);
    ((area.0 - w) / 2., (area.1 - h) / 2., w, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn a_page_has_the_picture_as_shown_on_white() {
        let image =
            RgbaImage::from_fn(8000, 40, |x, _| if x < 4000 { Rgba([200, 0, 0, 255]) } else { Rgba([0, 0, 200, 0]) });
        let picture =
            Picture::new(&DynamicImage::ImageRgba8(image)).edited(&[document::Edit::Turn(document::Turn::Right)]);
        let job = Job::new("a".into(), &picture);
        assert_eq!(job.pixels.dimensions(), (20, 4000), "no finer than a printer shows");
        assert_eq!(job.pixels.get_pixel(5, 100).0, [200, 0, 0]);
        assert_eq!(job.pixels.get_pixel(5, 3900).0, [255, 255, 255]);
        assert_eq!(job.along((200., 300.)).dimensions(), (20, 4000));
        assert_eq!(job.along((300., 200.)).dimensions(), (4000, 20));
    }

    #[test]
    fn it_fills_the_page_without_being_stretched() {
        assert_eq!(fitted((400, 200), (100., 100.)), (0., 25., 100., 50.));
        assert_eq!(fitted((10, 20), (100., 100.)), (25., 0., 50., 100.));
    }
}
