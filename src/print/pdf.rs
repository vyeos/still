//! A PDF of one page with one image on it: what Linux's printing takes.

use anyhow::Result;

use super::Job;
use crate::pdf::{POINTS, Page, Pdf, fitted, jpeg};

/// A sheet of paper in millimeters, as it is held to read it.
#[derive(Clone, Copy, Debug)]
pub struct Paper {
    pub size: (f64, f64),
    /// Left, top, right, bottom.
    pub margins: [f64; 4],
}

impl Default for Paper {
    /// A4, with the margin nearly every printer needs.
    fn default() -> Self {
        Paper { size: (210., 297.), margins: [6.; 4] }
    }
}

/// The job as a PDF file for `paper`.
pub fn page(job: &Job, paper: Paper) -> Result<Vec<u8>> {
    let points = |mm: f64| mm * POINTS;
    let [left, top, right, bottom] = paper.margins;
    let free = (paper.size.0 - left - right, paper.size.1 - top - bottom);
    let free = if free.0 > 10. && free.1 > 10. { free } else { paper.size };
    let image = job.along(free);
    let (x, y, w, h) = fitted(image.dimensions(), free);
    let mut pdf = Pdf::new();
    pdf.add(&Page {
        paper: (points(paper.size.0), points(paper.size.1)),
        // PDF counts from the bottom.
        place: [x + left, paper.size.1 - top - y - h, w, h].map(points),
        pixels: image.dimensions(),
        jpeg: jpeg(&image, 95)?,
    });
    Ok(pdf.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn a_sound_file_with_the_picture_inside_its_margins() {
        let job = Job { title: "a".into(), pixels: RgbImage::from_pixel(60, 30, Rgb([200, 30, 30])) };
        let pdf = page(&job, Paper::default()).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        // A wide picture is turned on upright paper.
        assert!(text.contains("/Width 30 /Height 60"));
        assert!(text.contains("/MediaBox [0 0 595.276 841.890]"));
        assert_eq!(crate::pdf::tests::check_index(&pdf), 5);
        let wide = Paper { size: (297., 210.), ..Paper::default() };
        assert!(String::from_utf8_lossy(&page(&job, wide).unwrap()).contains("/Width 60 /Height 30"));
    }
}
