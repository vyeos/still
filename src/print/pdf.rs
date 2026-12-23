//! A PDF of one page with one image on it: what Linux's printing takes.

use anyhow::Result;
use image::codecs::jpeg::JpegEncoder;

use super::{Job, fitted};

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
    let points = |mm: f64| mm * 72. / 25.4;
    let [left, top, right, bottom] = paper.margins;
    let free = (paper.size.0 - left - right, paper.size.1 - top - bottom);
    let free = if free.0 > 10. && free.1 > 10. { free } else { paper.size };
    let image = job.along(free);
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 95).encode_image(image.as_ref())?;
    let (x, y, w, h) = fitted(image.dimensions(), free);
    // PDF counts from the bottom.
    let place = [w, 0., 0., h, x + left, paper.size.1 - top - y - h];
    let place: Vec<String> = place
        .iter()
        .enumerate()
        .map(|(i, v)| format!("{:.3}", if i == 1 || i == 2 { 0. } else { points(*v) }))
        .collect();
    let content = format!("q {} cm /Im Do Q", place.join(" "));

    let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut starts = Vec::new();
    let mut object = |head: String, stream: Option<&[u8]>| {
        starts.push(out.len());
        out.extend(format!("{} 0 obj\n{head}", starts.len()).as_bytes());
        if let Some(stream) = stream {
            out.extend(b"\nstream\n");
            out.extend(stream);
            out.extend(b"\nendstream");
        }
        out.extend(b"\nendobj\n");
    };
    let (pw, ph) = (points(paper.size.0), points(paper.size.1));
    object("<< /Type /Catalog /Pages 2 0 R >>".into(), None);
    object("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(), None);
    object(
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.3} {ph:.3}] /Contents 4 0 R \
             /Resources << /XObject << /Im 5 0 R >> >> >>"
        ),
        None,
    );
    object(format!("<< /Length {} >>", content.len()), Some(content.as_bytes()));
    object(
        format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 \
             /Filter /DCTDecode /Length {} >>",
            image.width(),
            image.height(),
            jpeg.len()
        ),
        Some(&jpeg),
    );
    let index = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", starts.len() + 1).as_bytes());
    starts.iter().for_each(|at| out.extend(format!("{at:010} 00000 n \n").as_bytes()));
    out.extend(
        format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{index}\n%%EOF\n", starts.len() + 1).as_bytes(),
    );
    Ok(out)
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
        // Every object is where the index says.
        let index: usize = text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert!(pdf[index..].starts_with(b"xref"));
        let lines = String::from_utf8_lossy(&pdf[index..]).into_owned();
        for (i, line) in lines.lines().skip(3).take(5).enumerate() {
            let at: usize = line[..10].parse().unwrap();
            assert!(pdf[at..].starts_with(format!("{} 0 obj", i + 1).as_bytes()));
        }
        let wide = Paper { size: (297., 210.), ..Paper::default() };
        assert!(String::from_utf8_lossy(&page(&job, wide).unwrap()).contains("/Width 60 /Height 30"));
    }
}
