//! The open image: decoding, display textures, edits and saving. Nothing here
//! touches the UI, so all of it can run on a background thread.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow, bail};
use gpui::RenderImage;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgba, RgbaImage};

/// File extensions Glint opens, and lists when stepping through a folder.
pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "bmp", "tif", "tiff", "ico"];

/// Longest side of the full-size display texture. GPU atlases top out at 16384 px,
/// and larger images are shown from a downscaled copy (the file keeps every pixel).
const MAX_TEXTURE: u32 = 8192;

/// Smaller display textures stop once their longest side would drop below this.
const MIN_LEVEL: u32 = 96;

const JPEG_QUALITY: u8 = 92;

/// A lossless change to the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    RotateCw,
    RotateCcw,
    Crop { x: u32, y: u32, w: u32, h: u32 },
}

impl Edit {
    pub fn apply(self, image: &DynamicImage) -> DynamicImage {
        match self {
            Edit::RotateCw => image.rotate90(),
            Edit::RotateCcw => image.rotate270(),
            Edit::Crop { x, y, w, h } => image.crop_imm(x, y, w, h),
        }
    }
}

/// An image ready to show: the pixels, plus display textures from full size down
/// in halves, so a zoomed-out view samples a texture near its on-screen size
/// instead of skipping most of the pixels of a huge one.
#[derive(Clone)]
pub struct Picture {
    pub image: Arc<DynamicImage>,
    pub levels: Vec<Arc<RenderImage>>,
}

impl Picture {
    pub fn new(image: DynamicImage) -> Self {
        let levels = build_levels(&image);
        Self { image: Arc::new(image), levels }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.image.width(), self.image.height())
    }

    /// The smallest texture still at least `device_width` pixels wide.
    pub fn level_for(&self, device_width: f32) -> &Arc<RenderImage> {
        self.levels
            .iter()
            .rev()
            .find(|level| level.size(0).width.0 as f32 >= device_width)
            .unwrap_or(&self.levels[0])
    }
}

/// What `decode` found on disk.
pub struct Decoded {
    pub picture: Picture,
    pub format: Option<ImageFormat>,
    pub bytes: u64,
}

/// Reads an image, turned upright according to its EXIF orientation.
pub fn decode(path: &Path) -> Result<Decoded> {
    let bytes = std::fs::metadata(path).with_context(|| "The file can't be read.".to_string())?.len();
    let mut reader = ImageReader::open(path)
        .context("The file can't be read.")?
        .with_guessed_format()
        .context("The file can't be read.")?;
    reader.no_limits();
    let format = reader.format();
    if format.is_none() {
        bail!("This isn't an image format Glint knows.");
    }
    let mut decoder = reader.into_decoder().map_err(describe)?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(describe)?;
    image.apply_orientation(orientation);
    Ok(Decoded { picture: Picture::new(image), format, bytes })
}

fn describe(err: image::ImageError) -> anyhow::Error {
    let (lead, detail) = match &err {
        image::ImageError::Unsupported(e) => ("Glint can't decode this file", e.to_string()),
        image::ImageError::Decoding(e) => ("The file looks damaged", e.to_string()),
        image::ImageError::IoError(e) => ("The file can't be read", e.to_string()),
        other => return anyhow!("{other}"),
    };
    let detail = detail.trim_end_matches('.');
    anyhow!("{lead}: {detail}.")
}

/// Re-applies `edits` to `original` (used by undo).
pub fn replay(original: &DynamicImage, edits: &[Edit]) -> DynamicImage {
    let mut image = original.clone();
    for edit in edits {
        image = edit.apply(&image);
    }
    image
}

/// Writes `image` in the format its extension names. JPEG drops transparency;
/// formats limited to 8 bits per channel get 8 bits.
pub fn save(image: &DynamicImage, path: &Path) -> Result<u64> {
    let format = ImageFormat::from_path(path).map_err(|_| anyhow!("Pick a file name ending in .png, .jpg, .webp, .bmp, .tiff or .gif."))?;
    let has_alpha = image.color().has_alpha();
    match format {
        ImageFormat::Jpeg => {
            let file = std::fs::File::create(path).context("Can't write the file.")?;
            let mut writer = std::io::BufWriter::new(file);
            JpegEncoder::new_with_quality(&mut writer, JPEG_QUALITY).encode_image(&image.to_rgb8())?;
        }
        ImageFormat::Png | ImageFormat::Tiff => image.save_with_format(path, format)?,
        ImageFormat::WebP | ImageFormat::Bmp | ImageFormat::Gif | ImageFormat::Ico => {
            let image = if has_alpha || format == ImageFormat::Gif || format == ImageFormat::Ico {
                DynamicImage::ImageRgba8(image.to_rgba8())
            } else {
                DynamicImage::ImageRgb8(image.to_rgb8())
            };
            image.save_with_format(path, format)?;
        }
        other => bail!("Glint can't save {} files.", format_name(other)),
    }
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

/// Display textures: the image (capped at `MAX_TEXTURE`), then halves of it.
pub fn build_levels(image: &DynamicImage) -> Vec<Arc<RenderImage>> {
    let mut current = image.to_rgba8();
    let longest = current.width().max(current.height());
    if longest > MAX_TEXTURE {
        let scale = MAX_TEXTURE as f32 / longest as f32;
        let (w, h) = ((current.width() as f32 * scale).round() as u32, (current.height() as f32 * scale).round() as u32);
        current = imageops::resize(&current, w.max(1), h.max(1), FilterType::Triangle);
    }
    let mut levels = Vec::new();
    loop {
        let next = (current.width().max(current.height()) / 2 >= MIN_LEVEL).then(|| halve(&current));
        levels.push(to_texture(current));
        match next {
            Some(next) => current = next,
            None => break,
        }
    }
    levels
}

/// Half size, each pixel the alpha-weighted mean of a 2x2 block.
fn halve(src: &RgbaImage) -> RgbaImage {
    let (w, h) = ((src.width() / 2).max(1), (src.height() / 2).max(1));
    let (sw, sh) = (src.width(), src.height());
    RgbaImage::from_fn(w, h, |x, y| {
        let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let Rgba([pr, pg, pb, pa]) = *src.get_pixel((x * 2 + dx).min(sw - 1), (y * 2 + dy).min(sh - 1));
            let pa = pa as u32;
            r += pr as u32 * pa;
            g += pg as u32 * pa;
            b += pb as u32 * pa;
            a += pa;
        }
        if a == 0 {
            Rgba([0, 0, 0, 0])
        } else {
            Rgba([(r / a) as u8, (g / a) as u8, (b / a) as u8, (a / 4) as u8])
        }
    })
}

/// GPUI textures are BGRA with straight alpha.
fn to_texture(mut rgba: RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(rgba)]))
}

/// Images in the same folder as `path`, in natural order ("2.png" before "10.png").
pub fn siblings(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else { return vec![path.to_path_buf()] };
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![path.to_path_buf()] };
    let mut files: Vec<PathBuf> =
        entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_file() && is_image(p)).collect();
    if !files.iter().any(|p| p == path) {
        files.push(path.to_path_buf());
    }
    files.sort_by(|a, b| natural_cmp(&name_key(a), &name_key(b)));
    files
}

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|known| known.eq_ignore_ascii_case(e)))
}

fn name_key(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Compares strings with runs of digits ordered by value.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        it.next();
                    }
                    digits
                };
                let (da, db) = (take(&mut a), take(&mut b));
                let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                let order = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb)).then_with(|| da.len().cmp(&db.len()));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

pub fn format_name(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "PNG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Gif => "GIF",
        ImageFormat::WebP => "WEBP",
        ImageFormat::Bmp => "BMP",
        ImageFormat::Tiff => "TIFF",
        ImageFormat::Ico => "ICO",
        _ => "IMAGE",
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024. && unit < UNITS.len() - 1 {
        value /= 1024.;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {}", UNITS[unit]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut names = vec!["img10.png", "img2.png", "img1.png", "a.png", "img02.png"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["a.png", "img1.png", "img2.png", "img02.png", "img10.png"]);
    }

    #[test]
    fn edits_change_size() {
        let image = DynamicImage::ImageRgba8(RgbaImage::new(40, 30));
        assert_eq!(Edit::RotateCw.apply(&image).width(), 30);
        let cropped = Edit::Crop { x: 5, y: 5, w: 10, h: 20 }.apply(&image);
        assert_eq!((cropped.width(), cropped.height()), (10, 20));
        let replayed = replay(&image, &[Edit::RotateCw, Edit::Crop { x: 0, y: 0, w: 30, h: 10 }]);
        assert_eq!((replayed.width(), replayed.height()), (30, 10));
    }

    #[test]
    fn levels_halve_and_swap_channels() {
        let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(400, 200, Rgba([10, 20, 30, 255])));
        let picture = Picture::new(image);
        let sizes: Vec<_> = picture.levels.iter().map(|l| l.size(0).width.0).collect();
        assert_eq!(sizes, [400, 200, 100]);
        assert_eq!(&picture.levels[2].as_bytes(0).unwrap()[..4], &[30, 20, 10, 255]);
        assert_eq!(picture.level_for(150.).size(0).width.0, 200);
        assert_eq!(picture.level_for(1000.).size(0).width.0, 400);
    }

    #[test]
    fn halving_ignores_transparent_color() {
        let mut src = RgbaImage::new(2, 2);
        src.put_pixel(0, 0, Rgba([200, 100, 0, 255]));
        assert_eq!(*halve(&src).get_pixel(0, 0), Rgba([200, 100, 0, 63]));
    }

    #[test]
    fn byte_sizes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2_516_582), "2.4 MB");
    }
}
