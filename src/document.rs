//! The open image: decoding, display textures, edits and saving. Nothing here
//! touches the UI, so all of it can run on a background thread.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use anyhow::{Context as _, Result, anyhow, bail};
use gpui::RenderImage;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{ColorType, DynamicImage, ImageBuffer, ImageDecoder, ImageFormat, ImageReader, Pixel, RgbaImage};
use rayon::prelude::*;

/// File extensions Still opens, and lists when stepping through a folder.
pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "bmp", "tif", "tiff", "ico"];

/// Longest side of the full-size display texture. GPU atlases top out at 16384 px,
/// and larger images are shown from a downscaled copy (the file keeps every pixel).
const MAX_TEXTURE: u32 = 8192;

/// Smaller display textures stop once their longest side would drop below this.
const MIN_LEVEL: u32 = 96;

/// The highest JPEG quality: every quantization step is 1 and color isn't
/// subsampled, so saving over a JPEG again and again barely changes it. Files
/// come out larger than at the usual 90 or so.
const JPEG_QUALITY: u8 = 100;

/// A quarter turn or a mirroring: every pixel is kept, only moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// 90° clockwise.
    Right,
    /// 90° counter-clockwise.
    Left,
    /// Left and right swapped.
    FlipH,
    /// Top and bottom swapped.
    FlipV,
}

impl Turn {
    /// The turn that puts everything back.
    pub fn inverse(self) -> Turn {
        match self {
            Turn::Right => Turn::Left,
            Turn::Left => Turn::Right,
            flip => flip,
        }
    }

    /// Whether width and height trade places.
    pub fn swaps_sides(self) -> bool {
        matches!(self, Turn::Right | Turn::Left)
    }
}

/// A lossless change to the image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Turn(Turn),
    Crop { x: u32, y: u32, w: u32, h: u32 },
}

impl Edit {
    pub fn apply(self, image: &DynamicImage) -> DynamicImage {
        match self {
            Edit::Turn(turn) => turn_image(image, turn),
            Edit::Crop { x, y, w, h } => image.crop_imm(x, y, w, h),
        }
    }
}

/// Turns or flips a `w`×`h` buffer of pixels of `channels` samples each,
/// split across cores by output rows. A quarter turn gives an `h`×`w` buffer.
fn turn_samples<T: Copy + Send + Sync>(src: &[T], w: usize, h: usize, channels: usize, turn: Turn) -> Vec<T> {
    let Some(&fill) = src.first() else { return Vec::new() };
    let mut out = vec![fill; src.len()];
    let stride = w * channels;
    let clockwise = match turn {
        Turn::Right => true,
        Turn::Left => false,
        Turn::FlipH => {
            out.par_chunks_mut(stride).zip(src.par_chunks(stride)).for_each(|(dst, src)| {
                for (d, s) in dst.chunks_exact_mut(channels).zip(src.chunks_exact(channels).rev()) {
                    d.copy_from_slice(s);
                }
            });
            return out;
        }
        Turn::FlipV => {
            out.par_chunks_mut(stride).zip(src.par_chunks(stride).rev()).for_each(|(dst, src)| dst.copy_from_slice(src));
            return out;
        }
    };
    let (out_w, row) = (h, h * channels);
    out.par_chunks_mut(row).enumerate().for_each(|(y, dst)| {
        for x in 0..out_w {
            // Clockwise, the left column becomes the top row; counter-clockwise, the right one.
            let (sx, sy) = if clockwise { (y, h - 1 - x) } else { (w - 1 - y, x) };
            let s = (sy * w + sx) * channels;
            dst[x * channels..(x + 1) * channels].copy_from_slice(&src[s..s + channels]);
        }
    });
    out
}

fn turn_buffer<P>(buffer: &ImageBuffer<P, Vec<P::Subpixel>>, turn: Turn) -> ImageBuffer<P, Vec<P::Subpixel>>
where
    P: Pixel + Send + Sync,
    P::Subpixel: Send + Sync,
{
    let (w, h) = buffer.dimensions();
    let channels = P::CHANNEL_COUNT as usize;
    let raw = turn_samples(buffer.as_raw(), w as usize, h as usize, channels, turn);
    let (w, h) = if turn.swaps_sides() { (h, w) } else { (w, h) };
    ImageBuffer::from_raw(w, h, raw).expect("a turn keeps the number of samples")
}

/// The whole image turned or flipped, in parallel for every pixel layout `image` has.
pub fn turn_image(image: &DynamicImage, turn: Turn) -> DynamicImage {
    use DynamicImage::*;
    match image {
        ImageLuma8(b) => ImageLuma8(turn_buffer(b, turn)),
        ImageLumaA8(b) => ImageLumaA8(turn_buffer(b, turn)),
        ImageRgb8(b) => ImageRgb8(turn_buffer(b, turn)),
        ImageRgba8(b) => ImageRgba8(turn_buffer(b, turn)),
        ImageLuma16(b) => ImageLuma16(turn_buffer(b, turn)),
        ImageLumaA16(b) => ImageLumaA16(turn_buffer(b, turn)),
        ImageRgb16(b) => ImageRgb16(turn_buffer(b, turn)),
        ImageRgba16(b) => ImageRgba16(turn_buffer(b, turn)),
        ImageRgb32F(b) => ImageRgb32F(turn_buffer(b, turn)),
        ImageRgba32F(b) => ImageRgba32F(turn_buffer(b, turn)),
        other => match turn {
            Turn::Right => other.rotate90(),
            Turn::Left => other.rotate270(),
            Turn::FlipH => other.fliph(),
            Turn::FlipV => other.flipv(),
        },
    }
}

/// An image ready to show: display textures from full size down in halves, so
/// a zoomed-out view samples a texture near its on-screen size instead of
/// skipping most of the pixels of a huge one.
///
/// The pixels themselves are kept apart from the textures only when the
/// full-size texture can't give them back exactly: 16-bit and float images,
/// and images larger than [`MAX_TEXTURE`]. For everything else (8-bit gray,
/// RGB and RGBA up to 8,192 px, nearly every photo) the full-size texture *is*
/// the image, and [`Picture::image`] reads it back when an edit or a save
/// needs it. That saves 3 to 4 bytes a pixel for every picture held.
#[derive(Clone)]
pub struct Picture {
    /// The pixels, when `levels[0]` can't stand in for them.
    source: Option<Arc<DynamicImage>>,
    pub levels: Vec<Arc<RenderImage>>,
    /// How the pixels are laid out, to read them back from `levels[0]`.
    color: ColorType,
    size: (u32, u32),
    /// Only the display textures up to screen size are kept (see
    /// [`Picture::trimmed`]): enough to show it fitted, not to edit or save it.
    pub partial: bool,
}

impl Picture {
    pub fn new(image: impl Into<Arc<DynamicImage>>) -> Self {
        let image = image.into();
        let levels = build_levels(&image);
        let exact = levels[0].size(0).width.0 as u32 == image.width() && texture_holds(image.color());
        Self {
            color: image.color(),
            size: (image.width(), image.height()),
            source: (!exact).then_some(image),
            levels,
            partial: false,
        }
    }

    /// The picture with only what showing it fitted into `fit` (device
    /// pixels) needs: the smallest texture at least as wide as it appears
    /// there, and those below it. The larger textures and any kept pixels are
    /// let go, and returned so textures already uploaded can be freed.
    /// Unchanged if it would need the full-size texture anyway.
    pub fn trimmed(&self, fit: (u32, u32)) -> (Picture, Vec<Arc<RenderImage>>) {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let shown = (fit.0 as f32).min(fit.1 as f32 * w / h);
        let first = self.levels.iter().rposition(|level| level.size(0).width.0 as f32 >= shown).unwrap_or(0);
        if first == 0 {
            return (self.clone(), Vec::new());
        }
        let picture = Picture { source: None, levels: self.levels[first..].to_vec(), partial: true, ..self.clone() };
        (picture, self.levels[..first].to_vec())
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The pixels, for edits and saving: the kept image, or the full-size
    /// texture read back into the image's own layout (exact, and a single
    /// parallel pass). Run it off the UI thread.
    pub fn image(&self) -> Arc<DynamicImage> {
        assert!(!self.partial, "a picture kept at screen size is decoded in full before its pixels are used");
        if let Some(source) = &self.source {
            return source.clone();
        }
        let level = &self.levels[0];
        let bytes = level.as_bytes(0).expect("a texture has one frame");
        Arc::new(from_bgra(bytes, self.size.0, self.size.1, self.color))
    }

    /// Whether two pictures are the same pixels: one is a clone of the other,
    /// or [trimmed](Picture::trimmed) from it (which keeps the smallest texture).
    pub fn same(&self, other: &Picture) -> bool {
        Arc::ptr_eq(self.levels.last().expect("a level"), other.levels.last().expect("a level"))
    }

    /// The picture turned or flipped. The display textures are turned as they
    /// are (an exact operation) instead of being built again from the turned
    /// image, and a kept image turns at the same time.
    pub fn turned(&self, turn: Turn) -> Picture {
        let (source, levels) = rayon::join(
            || self.source.as_ref().map(|image| Arc::new(turn_image(image, turn))),
            || {
                self.levels
                    .par_iter()
                    .map(|level| {
                        let size = level.size(0);
                        let (w, h) = (size.width.0 as usize, size.height.0 as usize);
                        let bytes = level.as_bytes(0).expect("a texture has one frame");
                        let raw = turn_samples(bytes, w, h, 4, turn);
                        let (w, h) = if turn.swaps_sides() { (h, w) } else { (w, h) };
                        to_texture(RgbaImage::from_raw(w as u32, h as u32, raw).expect("a turn keeps the size"))
                    })
                    .collect()
            },
        );
        let size = if turn.swaps_sides() { (self.size.1, self.size.0) } else { self.size };
        Picture { source, levels, color: self.color, size, partial: self.partial }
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
    /// When the file was last written, to tell whether a decoded copy is stale.
    pub modified: Option<SystemTime>,
}

/// When `path` was last written, if the system says.
pub fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Decodes an image ahead of time, unless it has more than `max_pixels`
/// (or its size can't be read): `None` leaves it for when it is opened.
pub fn decode_ahead(path: &Path, max_pixels: u64) -> Option<Result<Decoded>> {
    let (w, h) = ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_dimensions().ok()?;
    (w as u64 * h as u64 <= max_pixels).then(|| decode(path))
}

/// Reads an image, turned upright according to its EXIF orientation.
pub fn decode(path: &Path) -> Result<Decoded> {
    let metadata = std::fs::metadata(path).context("The file can't be read.")?;
    let (bytes, modified) = (metadata.len(), metadata.modified().ok());
    let mut reader = ImageReader::open(path)
        .context("The file can't be read.")?
        .with_guessed_format()
        .context("The file can't be read.")?;
    reader.no_limits();
    let format = reader.format();
    if format.is_none() {
        bail!("This isn't an image format Still knows.");
    }
    let mut decoder = reader.into_decoder().map_err(describe)?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(describe)?;
    image.apply_orientation(orientation);
    Ok(Decoded { picture: Picture::new(image), format, bytes, modified })
}

fn describe(err: image::ImageError) -> anyhow::Error {
    let (lead, detail) = match &err {
        image::ImageError::Unsupported(e) => ("Still can't decode this file", e.to_string()),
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
///
/// The image goes to a temporary file next to `path` first, then takes its
/// place, so saving over the open file never leaves it half written.
pub fn save(image: &DynamicImage, path: &Path) -> Result<u64> {
    let format = ImageFormat::from_path(path).map_err(|_| anyhow!("Pick a file name ending in .png, .jpg, .webp, .bmp, .tiff or .gif."))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "image".into());
    let temp = path.with_file_name(format!(".{name}.still-saving"));
    let written = encode(image, &temp, format)
        .and_then(|()| std::fs::rename(&temp, path).context("Can't replace the file."));
    if let Err(err) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(err);
    }
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

/// Whether [`save`] can write a file with this name's extension.
pub fn can_save(path: &Path) -> bool {
    matches!(
        ImageFormat::from_path(path),
        Ok(ImageFormat::Jpeg
            | ImageFormat::Png
            | ImageFormat::Tiff
            | ImageFormat::WebP
            | ImageFormat::Bmp
            | ImageFormat::Gif
            | ImageFormat::Ico)
    )
}

fn encode(image: &DynamicImage, path: &Path, format: ImageFormat) -> Result<()> {
    let has_alpha = image.color().has_alpha();
    match format {
        ImageFormat::Jpeg => {
            let file = std::fs::File::create(path).context("Can't write the file.")?;
            let mut writer = std::io::BufWriter::new(file);
            JpegEncoder::new_with_quality(&mut writer, JPEG_QUALITY).encode_image(&image.to_rgb8())?;
            std::io::Write::flush(&mut writer).context("Can't write the file.")?;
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
        other => bail!("Still can't save {} files.", format_name(other)),
    }
    Ok(())
}

/// Display textures: the image (capped at `MAX_TEXTURE`), then halves of it.
///
/// Every step works on BGRA, the order GPUI uploads, so no level needs a
/// channel swap of its own, and every step is split across cores by rows.
pub fn build_levels(image: &DynamicImage) -> Vec<Arc<RenderImage>> {
    let opaque = !image.color().has_alpha();
    let mut current = to_bgra(image);
    // Far past the cap, halve first (cheap and parallel) so the filtered resize
    // below works on at most twice the cap instead of the whole image.
    while current.width().max(current.height()) >= MAX_TEXTURE * 2 {
        current = halve(&current, opaque);
    }
    let longest = current.width().max(current.height());
    if longest > MAX_TEXTURE {
        let scale = MAX_TEXTURE as f32 / longest as f32;
        let (w, h) = ((current.width() as f32 * scale).round() as u32, (current.height() as f32 * scale).round() as u32);
        current = imageops::resize(&current, w.max(1), h.max(1), FilterType::Triangle);
    }
    let mut levels = Vec::new();
    loop {
        let next = (current.width().max(current.height()) / 2 >= MIN_LEVEL).then(|| halve(&current, opaque));
        levels.push(to_texture(current));
        match next {
            Some(next) => current = next,
            None => break,
        }
    }
    levels
}

/// The image as 8-bit BGRA with straight alpha, in one parallel pass for the
/// common layouts (8-bit RGB, RGBA, gray, gray with alpha).
fn to_bgra(image: &DynamicImage) -> RgbaImage {
    let (w, h) = (image.width(), image.height());
    let row = w as usize * 4;
    let mut out = vec![0u8; row * h as usize];
    if row == 0 {
        return RgbaImage::from_raw(w, h, out).expect("empty buffer");
    }
    // Copies each source row (`channels` bytes a pixel) into a BGRA row.
    fn convert(src: &[u8], channels: usize, out: &mut [u8], row: usize, pixel: fn(&[u8]) -> [u8; 4]) {
        out.par_chunks_mut(row).zip(src.par_chunks(row / 4 * channels)).for_each(|(dst, src)| {
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(channels)) {
                d.copy_from_slice(&pixel(s));
            }
        });
    }
    match image {
        DynamicImage::ImageRgb8(src) => convert(src.as_raw(), 3, &mut out, row, |s| [s[2], s[1], s[0], 255]),
        DynamicImage::ImageRgba8(src) => convert(src.as_raw(), 4, &mut out, row, |s| [s[2], s[1], s[0], s[3]]),
        DynamicImage::ImageLuma8(src) => convert(src.as_raw(), 1, &mut out, row, |s| [s[0], s[0], s[0], 255]),
        DynamicImage::ImageLumaA8(src) => convert(src.as_raw(), 2, &mut out, row, |s| [s[0], s[0], s[0], s[1]]),
        // 16-bit and float images: let `image` narrow them, then reorder.
        other => convert(other.to_rgba8().as_raw(), 4, &mut out, row, |s| [s[2], s[1], s[0], s[3]]),
    }
    RgbaImage::from_raw(w, h, out).expect("buffer matches its size")
}

/// Whether a BGRA texture holds every bit of an image in this layout.
fn texture_holds(color: ColorType) -> bool {
    matches!(color, ColorType::Rgb8 | ColorType::Rgba8 | ColorType::L8 | ColorType::La8)
}

/// The inverse of [`to_bgra`] for the layouts [`texture_holds`] accepts.
fn from_bgra(bgra: &[u8], w: u32, h: u32, color: ColorType) -> DynamicImage {
    fn convert(src: &[u8], w: u32, channels: usize, pixel: fn(&[u8], &mut [u8])) -> Vec<u8> {
        let row = w as usize * 4;
        let mut out = vec![0u8; src.len() / 4 * channels];
        if row == 0 {
            return out;
        }
        out.par_chunks_mut(w as usize * channels).zip(src.par_chunks(row)).for_each(|(dst, src)| {
            for (d, s) in dst.chunks_exact_mut(channels).zip(src.chunks_exact(4)) {
                pixel(s, d);
            }
        });
        out
    }
    let built = match color {
        ColorType::Rgb8 => ImageBuffer::from_raw(w, h, convert(bgra, w, 3, |s, d| d.copy_from_slice(&[s[2], s[1], s[0]])))
            .map(DynamicImage::ImageRgb8),
        ColorType::L8 => ImageBuffer::from_raw(w, h, convert(bgra, w, 1, |s, d| d[0] = s[0])).map(DynamicImage::ImageLuma8),
        ColorType::La8 => ImageBuffer::from_raw(w, h, convert(bgra, w, 2, |s, d| d.copy_from_slice(&[s[0], s[3]])))
            .map(DynamicImage::ImageLumaA8),
        _ => ImageBuffer::from_raw(w, h, convert(bgra, w, 4, |s, d| d.copy_from_slice(&[s[2], s[1], s[0], s[3]])))
            .map(DynamicImage::ImageRgba8),
    };
    built.expect("buffer matches its size")
}

/// Half size, each pixel the alpha-weighted mean of a 2x2 block. Works on any
/// 4-channel order with alpha last. `opaque` skips the weighting, which gives
/// the same result when every alpha is 255.
fn halve(src: &RgbaImage, opaque: bool) -> RgbaImage {
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let (w, h) = ((sw / 2).max(1), (sh / 2).max(1));
    let (raw, stride) = (src.as_raw().as_slice(), sw * 4);
    let mut out = vec![0u8; w * h * 4];
    out.par_chunks_mut(w * 4).enumerate().for_each(|(y, dst)| {
        let top = &raw[(y * 2).min(sh - 1) * stride..][..stride];
        let bottom = &raw[(y * 2 + 1).min(sh - 1) * stride..][..stride];
        for (x, d) in dst.chunks_exact_mut(4).enumerate() {
            let (x0, x1) = ((x * 2).min(sw - 1) * 4, (x * 2 + 1).min(sw - 1) * 4);
            let block = [&top[x0..x0 + 4], &top[x1..x1 + 4], &bottom[x0..x0 + 4], &bottom[x1..x1 + 4]];
            if opaque {
                for c in 0..3 {
                    d[c] = (block.iter().map(|p| p[c] as u32).sum::<u32>() / 4) as u8;
                }
                d[3] = 255;
                continue;
            }
            let a: u32 = block.iter().map(|p| p[3] as u32).sum();
            if a == 0 {
                d.fill(0);
                continue;
            }
            for c in 0..3 {
                d[c] = (block.iter().map(|p| p[c] as u32 * p[3] as u32).sum::<u32>() / a) as u8;
            }
            d[3] = (a / 4) as u8;
        }
    });
    RgbaImage::from_raw(w as u32, h as u32, out).expect("buffer matches its size")
}

/// GPUI textures are BGRA with straight alpha; `bgra` already is.
fn to_texture(bgra: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new([image::Frame::new(bgra)]))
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
    use image::Rgba;

    #[test]
    fn natural_order() {
        let mut names = vec!["img10.png", "img2.png", "img1.png", "a.png", "img02.png"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["a.png", "img1.png", "img2.png", "img02.png", "img10.png"]);
    }

    #[test]
    fn edits_change_size() {
        let image = DynamicImage::ImageRgba8(RgbaImage::new(40, 30));
        assert_eq!(Edit::Turn(Turn::Right).apply(&image).width(), 30);
        assert_eq!(Edit::Turn(Turn::FlipV).apply(&image).width(), 40);
        let cropped = Edit::Crop { x: 5, y: 5, w: 10, h: 20 }.apply(&image);
        assert_eq!((cropped.width(), cropped.height()), (10, 20));
        let replayed = replay(&image, &[Edit::Turn(Turn::Right), Edit::Crop { x: 0, y: 0, w: 30, h: 10 }]);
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
        assert_eq!(*halve(&src, false).get_pixel(0, 0), Rgba([200, 100, 0, 63]));
    }

    #[test]
    fn opaque_halving_matches_weighted() {
        let src = RgbaImage::from_fn(7, 5, |x, y| Rgba([(x * 37) as u8, (y * 51) as u8, (x * y * 13) as u8, 255]));
        assert_eq!(halve(&src, true), halve(&src, false));
        // Odd sizes repeat the last row and column.
        assert_eq!(halve(&src, true).dimensions(), (3, 2));
    }

    #[test]
    fn every_layout_becomes_bgra() {
        let rgb = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(3, 2, image::Rgb([10, 20, 30])));
        assert_eq!(to_bgra(&rgb).get_pixel(2, 1), &Rgba([30, 20, 10, 255]));
        let gray = DynamicImage::ImageLumaA8(image::GrayAlphaImage::from_pixel(2, 2, image::LumaA([90, 7])));
        assert_eq!(to_bgra(&gray).get_pixel(1, 1), &Rgba([90, 90, 90, 7]));
        let deep = DynamicImage::ImageRgb16(image::ImageBuffer::from_pixel(2, 2, image::Rgb([0xffffu16, 0, 0x8080])));
        assert_eq!(to_bgra(&deep).get_pixel(0, 0), &Rgba([0x80, 0, 0xff, 255]));
    }

    #[test]
    fn huge_images_are_capped() {
        let image = DynamicImage::ImageRgb8(image::RgbImage::new(MAX_TEXTURE * 2 + 10, 4));
        let picture = Picture::new(image);
        assert_eq!(picture.levels[0].size(0).width.0 as u32, MAX_TEXTURE);
    }

    #[test]
    fn turns_match_image_crate() {
        let rgb = DynamicImage::ImageRgb8(image::RgbImage::from_fn(5, 3, |x, y| image::Rgb([x as u8, y as u8, 7])));
        assert_eq!(turn_image(&rgb, Turn::Right), rgb.rotate90());
        assert_eq!(turn_image(&rgb, Turn::Left), rgb.rotate270());
        assert_eq!(turn_image(&rgb, Turn::FlipH), rgb.fliph());
        assert_eq!(turn_image(&rgb, Turn::FlipV), rgb.flipv());
        let deep = DynamicImage::ImageLumaA16(image::ImageBuffer::from_fn(4, 7, |x, y| image::LumaA([x as u16 * 999, y as u16])));
        assert_eq!(turn_image(&deep, Turn::Right), deep.rotate90());
        assert_eq!(turn_image(&deep, Turn::FlipH), deep.fliph());
        for turn in [Turn::Right, Turn::Left, Turn::FlipH, Turn::FlipV] {
            assert_eq!(turn_image(&turn_image(&deep, turn), turn.inverse()), deep);
        }
    }

    #[test]
    fn turned_picture_matches_a_rebuilt_one() {
        let image = DynamicImage::ImageRgba8(RgbaImage::from_fn(400, 200, |x, y| Rgba([x as u8, y as u8, (x ^ y) as u8, 255])));
        let picture = Picture::new(image.clone());
        for (turn, expected) in [(Turn::Right, image.rotate90()), (Turn::FlipH, image.fliph()), (Turn::FlipV, image.flipv())] {
            let (turned, rebuilt) = (picture.turned(turn), Picture::new(expected));
            assert_eq!(*turned.image(), *rebuilt.image());
            assert_eq!(turned.size(), rebuilt.size());
            assert_eq!(turned.levels.len(), rebuilt.levels.len());
            for (a, b) in turned.levels.iter().zip(&rebuilt.levels) {
                assert_eq!(a.size(0), b.size(0));
                assert_eq!(a.as_bytes(0), b.as_bytes(0));
            }
        }
    }

    #[test]
    fn pixels_read_back_from_the_texture_exactly() {
        let f = |x: u32, y: u32, k: u32| ((x * 31 + y * 17 + k * 59) % 256) as u8;
        let images = [
            DynamicImage::ImageRgb8(image::RgbImage::from_fn(9, 5, |x, y| image::Rgb([f(x, y, 0), f(x, y, 1), f(x, y, 2)]))),
            DynamicImage::ImageRgba8(RgbaImage::from_fn(9, 5, |x, y| Rgba([f(x, y, 0), f(x, y, 1), f(x, y, 2), f(x, y, 3)]))),
            DynamicImage::ImageLuma8(image::GrayImage::from_fn(9, 5, |x, y| image::Luma([f(x, y, 0)]))),
            DynamicImage::ImageLumaA8(image::GrayAlphaImage::from_fn(9, 5, |x, y| image::LumaA([f(x, y, 0), f(x, y, 1)]))),
        ];
        for image in images {
            let picture = Picture::new(image.clone());
            assert!(picture.source.is_none(), "{:?} should live in its texture", image.color());
            assert_eq!(*picture.image(), image);
            assert_eq!(*picture.turned(Turn::Left).image(), image.rotate270());
        }
        // Layouts a texture can't hold, and images past the cap, keep their pixels.
        let deep = DynamicImage::ImageRgb16(image::ImageBuffer::from_pixel(3, 2, image::Rgb([0x1234u16, 0, 9])));
        assert_eq!(*Picture::new(deep.clone()).image(), deep);
        let huge = DynamicImage::ImageLuma8(image::GrayImage::new(MAX_TEXTURE + 2, 2));
        let picture = Picture::new(huge);
        assert!(picture.source.is_some());
        assert_eq!(picture.size(), (MAX_TEXTURE + 2, 2));
    }

    #[test]
    fn trimming_keeps_what_fitting_on_screen_needs() {
        let picture = Picture::new(DynamicImage::ImageRgba8(RgbaImage::new(400, 200)));
        // Fitted into 150×1000 it shows 150 wide: the 200 px level and below stay.
        let (trimmed, dropped) = picture.trimmed((150, 1000));
        let widths = |p: &Picture| p.levels.iter().map(|l| l.size(0).width.0).collect::<Vec<_>>();
        assert_eq!(widths(&trimmed), [200, 100]);
        assert_eq!(dropped.len(), 1);
        assert!(trimmed.partial && trimmed.same(&picture));
        assert_eq!(trimmed.size(), (400, 200));
        // A window as large as the image keeps it whole.
        let (whole, dropped) = picture.trimmed((1000, 1000));
        assert!(!whole.partial && dropped.is_empty());
        assert_eq!(widths(&whole), [400, 200, 100]);
    }

    #[test]
    fn byte_sizes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2_516_582), "2.4 MB");
    }

    #[test]
    fn saving_over_a_file_replaces_it_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("still-save-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("photo.png");
        let first = DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 2, Rgba([255, 0, 0, 255])));
        save(&first, &path).unwrap();
        let turned = Edit::Turn(Turn::Right).apply(&first);
        let bytes = save(&turned, &path).unwrap();
        assert_eq!(bytes, std::fs::metadata(&path).unwrap().len());
        let back = image::open(&path).unwrap();
        assert_eq!((back.width(), back.height()), (2, 4));
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["photo.png"]);
        assert!(can_save(&path) && can_save(Path::new("a.JPG")) && !can_save(Path::new("a.txt")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
