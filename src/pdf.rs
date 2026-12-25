//! Writing a PDF with one JPEG on each page: several images as one document
//! ([`Images`]), and what Linux's printing takes (`print/pdf.rs`).

use anyhow::Result;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, RgbImage};

use crate::document::{self, Picture};

/// Points in a millimeter.
pub const POINTS: f64 = 72. / 25.4;
/// A4, upright, in points.
const A4: (f64, f64) = (210. * POINTS, 297. * POINTS);
/// Pixels along the longer side of an image in a document: some 200 to the inch
/// on A4. Handwriting reads well at that, and a dozen photos stay small enough
/// to send.
pub const FINE: u32 = 2400;
const QUALITY: u8 = 85;

/// A sheet with one image on it. All in points, counted from the bottom left.
pub struct Page {
    pub paper: (f64, f64),
    /// Left, bottom, width and height.
    pub place: [f64; 4],
    pub pixels: (u32, u32),
    pub jpeg: Vec<u8>,
}

/// A PDF being put together, a page at a time.
pub struct Pdf {
    out: Vec<u8>,
    /// Where each object starts, the first two (written last) left out.
    starts: Vec<usize>,
}

/// Objects of a page: itself, what is drawn on it, and the image.
const EACH: usize = 3;

impl Pdf {
    pub fn new() -> Pdf {
        Pdf { out: b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec(), starts: Vec::new() }
    }

    pub fn add(&mut self, page: &Page) {
        let id = self.starts.len() + 3;
        let (content, image) = (id + 1, id + 2);
        let (pw, ph) = page.paper;
        let [x, y, w, h] = page.place;
        let draw = format!("q {w:.3} 0 0 {h:.3} {x:.3} {y:.3} cm /Im Do Q");
        self.object(
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.3} {ph:.3}] /Contents {content} 0 R \
                 /Resources << /XObject << /Im {image} 0 R >> >> >>"
            ),
            None,
        );
        self.object(&format!("<< /Length {} >>", draw.len()), Some(draw.as_bytes()));
        self.object(
            &format!(
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 \
                 /Filter /DCTDecode /Length {} >>",
                page.pixels.0,
                page.pixels.1,
                page.jpeg.len()
            ),
            Some(&page.jpeg),
        );
    }

    fn object(&mut self, head: &str, stream: Option<&[u8]>) {
        self.starts.push(self.out.len());
        let id = self.starts.len() + 2;
        self.put(id, head, stream);
    }

    fn put(&mut self, id: usize, head: &str, stream: Option<&[u8]>) {
        self.out.extend(format!("{id} 0 obj\n{head}").as_bytes());
        if let Some(stream) = stream {
            self.out.extend(b"\nstream\n");
            self.out.extend(stream);
            self.out.extend(b"\nendstream");
        }
        self.out.extend(b"\nendobj\n");
    }

    /// The finished file.
    pub fn finish(mut self) -> Vec<u8> {
        let pages = self.starts.len() / EACH;
        let catalog = self.out.len();
        self.put(1, "<< /Type /Catalog /Pages 2 0 R >>", None);
        let tree = self.out.len();
        let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 3 + i * EACH)).collect();
        self.put(2, &format!("<< /Type /Pages /Kids [{}] /Count {pages} >>", kids.join(" ")), None);

        let index = self.out.len();
        let count = self.starts.len() + 3;
        self.out.extend(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
        for at in [catalog, tree].iter().chain(&self.starts) {
            self.out.extend(format!("{at:010} 00000 n \n").as_bytes());
        }
        self.out
            .extend(format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{index}\n%%EOF\n").as_bytes());
        self.out
    }
}

/// Several images as one document: each on an A4 page of its own, as large as
/// fits, the paper turned the way the image is.
pub struct Images(Pdf);

impl Images {
    pub fn new() -> Images {
        Images(Pdf::new())
    }

    /// Adds the picture as the next page. Only its JPEG is kept.
    pub fn add(&mut self, picture: &Picture) -> Result<()> {
        let pixels = shrunk(on_white(picture, FINE as f32));
        let (w, h) = pixels.dimensions();
        let paper = if w > h { (A4.1, A4.0) } else { A4 };
        let (x, y, width, height) = fitted((w, h), paper);
        let page = Page { paper, place: [x, y, width, height], pixels: (w, h), jpeg: jpeg(&pixels, QUALITY)? };
        self.0.add(&page);
        Ok(())
    }

    pub fn finish(self) -> Vec<u8> {
        self.0.finish()
    }
}

/// The picture on white paper, `fine` pixels along the longer side or up to
/// twice that, where it has as many. Slow for a large one: not for the UI thread.
pub fn on_white(picture: &Picture, fine: f32) -> RgbImage {
    let (w, h) = picture.size();
    let level = picture.level_for((fine * w as f32 / w.max(h).max(1) as f32).min(w as f32));
    let (w, h) = document::level_size(level);
    let bytes = level.as_bytes(0).expect("a texture has one frame");
    let on_white = |c: u8, alpha: u32| ((c as u32 * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
    let rgb = bytes.as_chunks::<4>().0.iter().flat_map(|&[b, g, r, a]| [r, g, b].map(|c| on_white(c, a as u32)));
    RgbImage::from_raw(w, h, rgb.collect()).expect("buffer matches its size")
}

/// No larger than [`FINE`].
fn shrunk(image: RgbImage) -> RgbImage {
    if image.width().max(image.height()) <= FINE {
        return image;
    }
    DynamicImage::ImageRgb8(image).resize(FINE, FINE, FilterType::Triangle).into_rgb8()
}

pub fn jpeg(image: &RgbImage, quality: u8) -> Result<Vec<u8>> {
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(image)?;
    Ok(jpeg)
}

/// Where an image goes in an area, as large as fits and in the middle: x, y, width, height.
pub fn fitted(image: (u32, u32), area: (f64, f64)) -> (f64, f64, f64, f64) {
    let (iw, ih) = (image.0.max(1) as f64, image.1.max(1) as f64);
    let scale = (area.0 / iw).min(area.1 / ih);
    let (w, h) = (iw * scale, ih * scale);
    ((area.0 - w) / 2., (area.1 - h) / 2., w, h)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use image::Rgb;

    /// Every object is where the index at the end says; how many there are.
    pub fn check_index(pdf: &[u8]) -> usize {
        let text = String::from_utf8_lossy(&pdf[pdf.len() - 40..]).into_owned();
        let index: usize = text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert!(pdf[index..].starts_with(b"xref"));
        let lines = String::from_utf8_lossy(&pdf[index..]).into_owned();
        let objects: Vec<&str> = lines.lines().skip(3).take_while(|line| line.ends_with(" n ")).collect();
        for (i, line) in objects.iter().enumerate() {
            let at: usize = line[..10].parse().unwrap();
            assert!(pdf[at..].starts_with(format!("{} 0 obj", i + 1).as_bytes()), "object {}", i + 1);
        }
        objects.len()
    }

    fn picture(w: u32, h: u32) -> Picture {
        Picture::new(&DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, Rgb([200, 30, 30]))))
    }

    #[test]
    fn each_image_has_a_page_turned_its_way() {
        let mut images = Images::new();
        images.add(&picture(30, 60)).unwrap();
        images.add(&picture(60, 30)).unwrap();
        images.add(&picture(40, 40)).unwrap();
        let pdf = images.finish();
        assert_eq!(check_index(&pdf), 2 + 3 * EACH);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Kids [3 0 R 6 0 R 9 0 R] /Count 3"));
        let papers: Vec<&str> =
            text.match_indices("/MediaBox [0 0 ").map(|(at, m)| &text[at + m.len()..at + m.len() + 15]).collect();
        assert_eq!(papers, ["595.276 841.890", "841.890 595.276", "595.276 841.890"]);
        // As wide as the paper, and in the middle of it.
        assert!(text.contains("q 595.276 0 0 595.276 0.000 123.307 cm"));
    }

    #[test]
    fn a_large_photo_is_made_smaller_and_a_small_one_left() {
        assert_eq!(shrunk(on_white(&picture(6000, 3000), FINE as f32)).dimensions(), (2400, 1200));
        assert_eq!(shrunk(on_white(&picture(90, 700), FINE as f32)).dimensions(), (90, 700));
    }

    #[test]
    fn it_fills_the_page_without_being_stretched() {
        assert_eq!(fitted((400, 200), (100., 100.)), (0., 25., 100., 50.));
        assert_eq!(fitted((200, 400), (100., 100.)), (25., 0., 50., 100.));
    }
}
