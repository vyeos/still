//! The open file: its bytes, and how to get pixels out of them.
//!
//! A [`Source`] keeps the file as it was read, still compressed. Pixels come out
//! of it in three ways: a quick picture just large enough for the window (a JPEG
//! by decoding fewer of each block's frequencies, a large PNG, TIFF or BMP by
//! halving it as it is read, see [`crate::rows`]), the whole picture for zooming
//! in, and the untouched pixels a save starts from. Nothing here touches the UI.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use anyhow::{Context as _, Result, anyhow, bail};
use image::{ColorType, DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::{DecoderOptions, JpegScale};
use zune_jpeg::JpegDecoder;

use crate::color::{self, ToSrgb};
use crate::document::{self, Picture, Pose};
use crate::rows::Rows;
use crate::{avif, exif, heic, heif};

/// From this many pixels on, a PNG, TIFF or BMP is only made as large as the
/// window needs. Smaller ones are quick to have whole, ready to zoom in on.
const LARGE: u64 = 12_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Gif,
    WebP,
    Bmp,
    Tiff,
    Ico,
    Avif,
    Heic,
}

impl Format {
    /// What the file is by its first bytes, whatever it is called.
    pub fn guess(bytes: &[u8]) -> Option<Format> {
        if bytes.get(4..8) == Some(b"ftyp") {
            // The main brand, then the ones the file is also readable as.
            let end = u32::from_be_bytes(*bytes.first_chunk()?).clamp(16, 256) as usize;
            let brands = || bytes[8..end.min(bytes.len())].chunks_exact(4);
            return if brands().any(|b| b == b"avif" || b == b"avis") {
                Some(Format::Avif)
            } else {
                brands()
                    .any(|b| matches!(b, b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"mif1" | b"msf1"))
                    .then_some(Format::Heic)
            };
        }
        Some(match image::guess_format(bytes).ok()? {
            ImageFormat::Png => Format::Png,
            ImageFormat::Jpeg => Format::Jpeg,
            ImageFormat::Gif => Format::Gif,
            ImageFormat::WebP => Format::WebP,
            ImageFormat::Bmp => Format::Bmp,
            ImageFormat::Tiff => Format::Tiff,
            ImageFormat::Ico => Format::Ico,
            _ => return None,
        })
    }

    /// The format a file name's ending asks for.
    pub fn of_name(path: &Path) -> Option<Format> {
        Some(match path.extension()?.to_string_lossy().to_ascii_lowercase().as_str() {
            "png" | "apng" => Format::Png,
            "jpg" | "jpeg" | "jpe" | "jfif" => Format::Jpeg,
            "gif" => Format::Gif,
            "webp" => Format::WebP,
            "bmp" => Format::Bmp,
            "tif" | "tiff" => Format::Tiff,
            "ico" => Format::Ico,
            "avif" => Format::Avif,
            "heic" | "heif" | "hif" => Format::Heic,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Jpeg => "JPEG",
            Format::Gif => "GIF",
            Format::WebP => "WEBP",
            Format::Bmp => "BMP",
            Format::Tiff => "TIFF",
            Format::Ico => "ICO",
            Format::Avif => "AVIF",
            Format::Heic => "HEIC",
        }
    }

    /// Whether Still can write it.
    pub fn writable(self) -> bool {
        !matches!(self, Format::Avif | Format::Heic)
    }

    pub fn for_image(self) -> Option<ImageFormat> {
        Some(match self {
            Format::Png => ImageFormat::Png,
            Format::Jpeg => ImageFormat::Jpeg,
            Format::Gif => ImageFormat::Gif,
            Format::WebP => ImageFormat::WebP,
            Format::Bmp => ImageFormat::Bmp,
            Format::Tiff => ImageFormat::Tiff,
            Format::Ico => ImageFormat::Ico,
            Format::Avif | Format::Heic => return None,
        })
    }
}

/// What a file holds besides the picture shown. Saving over one that holds more
/// than one picture would lose the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parts {
    One,
    /// An animation.
    Frames,
    /// A TIFF with this many pages.
    Pages(usize),
    /// An icon in this many sizes.
    Sizes(usize),
}

/// A file as it was at some moment, to notice that another program changed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    modified: Option<SystemTime>,
    pub len: u64,
}

impl Stamp {
    pub fn of(path: &Path) -> std::io::Result<Stamp> {
        let metadata = std::fs::metadata(path)?;
        Ok(Stamp { modified: metadata.modified().ok(), len: metadata.len() })
    }
}

/// A decode no one waits for any more. It can't be stopped in the middle of the
/// pixels, but it doesn't start on them.
#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    fn check(&self) -> Result<()> {
        if self.0.load(Ordering::Relaxed) { bail!("No longer needed.") } else { Ok(()) }
    }
}

/// What reading a file ends in: the file, and a picture to show.
#[derive(Clone)]
pub struct Decoded {
    pub source: Arc<Source>,
    pub picture: Picture,
}

pub struct Source {
    /// `None` for a pasted image.
    path: Option<PathBuf>,
    pub stamp: Stamp,
    /// The file's bytes. Let go for images kept nearby, and read again when needed.
    data: OnceLock<Arc<Vec<u8>>>,
    /// Pixels that had to be decoded to learn about the file, for the first who asks.
    ready: Mutex<Option<DynamicImage>>,
    pub format: Format,
    /// Width and height as shown (upright).
    pub size: (u32, u32),
    pub color: ColorType,
    /// How the stored pixels turn upright.
    pub pose: Pose,
    pub icc: Option<Vec<u8>>,
    pub exif: Option<Vec<u8>>,
    pub parts: Parts,
    /// The end of the file is missing; the rest of the picture shows gray.
    pub cut_short: bool,
}

/// Reads `path` and decodes it: large enough to fill `fit` (device pixels) where
/// a smaller decode saves work, else whole.
pub fn open(path: &Path, fit: Option<(u32, u32)>, cancel: &Cancel) -> Result<Decoded> {
    cancel.check()?;
    let source = Source::read(path)?;
    cancel.check()?;
    source.decoded(fit)
}

/// The same ahead of time, unless the image has more than `max_pixels` and can't
/// be decoded small: `None` leaves it for when it is opened.
pub fn open_ahead(path: &Path, fit: Option<(u32, u32)>, max_pixels: u64, cancel: &Cancel) -> Option<Result<Decoded>> {
    let large = |(w, h): (u32, u32)| w as u64 * h as u64 > max_pixels;
    let read = cancel.check().and_then(|()| {
        // Stamped before it is read: a change from here on counts as one.
        let stamp = Stamp::of(path).map_err(unreadable)?;
        let bytes = std::fs::read(path).map_err(unreadable)?;
        // Of these a source only knows the size once the pixels are decoded.
        let slow = matches!(Format::guess(&bytes), Some(Format::Avif | Format::Heic));
        if slow && heif::stored_size(&bytes).is_some_and(large) {
            return Ok(None);
        }
        Source::of_file(path, stamp, bytes).map(Some)
    });
    let source = match read {
        Ok(source) => source?,
        Err(err) => return Some(Err(err)),
    };
    if large(source.size) && source.small_scale(fit).is_none() && source.halvings(fit).is_none() {
        return None;
    }
    if let Err(err) = cancel.check() {
        return Some(Err(err));
    }
    Some(source.decoded(fit).map(|mut decoded| {
        // Kept for later: only what showing it fitted needs.
        if let Some(fit) = fit {
            decoded.picture = decoded.picture.trimmed(fit);
        }
        decoded.source = Arc::new(decoded.source.without_data());
        decoded
    }))
}

impl Source {
    pub fn read(path: &Path) -> Result<Source> {
        // Stamped before it is read: a change from here on counts as one.
        let stamp = Stamp::of(path).map_err(unreadable)?;
        let bytes = std::fs::read(path).map_err(unreadable)?;
        Source::of_file(path, stamp, bytes)
    }

    fn of_file(path: &Path, stamp: Stamp, bytes: Vec<u8>) -> Result<Source> {
        let mut source = Source::from_bytes(bytes)?;
        source.path = Some(path.to_path_buf());
        source.stamp = stamp;
        Ok(source)
    }

    /// An image without a file (a pasted one), or the bytes of one.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Source> {
        if bytes.is_empty() {
            bail!("The file is empty.");
        }
        let format = Format::guess(&bytes).ok_or_else(|| anyhow!("This isn't an image format Still knows."))?;
        let stamp = Stamp { modified: None, len: bytes.len() as u64 };
        let mut source = Source {
            path: None,
            stamp,
            data: OnceLock::new(),
            ready: Mutex::default(),
            format,
            size: (0, 0),
            color: ColorType::Rgb8,
            pose: Pose::UPRIGHT,
            icc: None,
            exif: None,
            parts: Parts::One,
            cut_short: false,
        };
        match format {
            Format::Avif | Format::Heic => {
                let found = if format == Format::Avif { avif::decode(&bytes)? } else { heic::decode(&bytes)? };
                source.size = found.pose.size((found.image.width(), found.image.height()));
                source.color = found.image.color();
                (source.pose, source.icc, source.exif) = (found.pose, found.icc, found.exif);
                source.ready = Mutex::new(Some(found.image));
            }
            _ => {
                let mut decoder = decoder(&bytes, format)?;
                source.pose = decoder.orientation().map(Pose::from).unwrap_or_default();
                source.size = source.pose.size(decoder.dimensions());
                source.color = decoder.color_type();
                source.icc = decoder.icc_profile().ok().flatten();
                source.exif = match format {
                    Format::Tiff => {
                        source.icc = exif::tiff_profile(&bytes).or(source.icc.take());
                        exif::from_tiff(&bytes)
                    }
                    _ => decoder.exif_metadata().ok().flatten(),
                };
            }
        }
        source.parts = parts(&bytes, format);
        source.cut_short = format == Format::Jpeg && !jpeg_ends(&bytes);
        source.data = OnceLock::from(Arc::new(bytes));
        Ok(source)
    }

    /// The same without the file's bytes, which are read again when needed.
    pub fn without_data(&self) -> Source {
        Source {
            path: self.path.clone(),
            data: if self.path.is_some() { OnceLock::new() } else { self.data.clone() },
            ready: Mutex::default(),
            icc: self.icc.clone(),
            exif: self.exif.clone(),
            ..*self
        }
    }

    /// The bytes of the file that are in memory now.
    pub fn held(&self) -> usize {
        self.data.get().map_or(0, |data| data.len())
    }

    /// Whether the pixels take long to decode.
    pub fn slow(&self) -> bool {
        matches!(self.format, Format::Avif | Format::Heic)
    }

    /// The file's bytes, as they were when it was opened: an error once another
    /// program changed it.
    pub fn data(&self) -> Result<Arc<Vec<u8>>> {
        if let Some(data) = self.data.get() {
            return Ok(data.clone());
        }
        let path = self.path.as_deref().expect("a source without a file keeps its bytes");
        let same = || Stamp::of(path).is_ok_and(|now| now == self.stamp);
        let bytes = std::fs::read(path).map_err(unreadable)?;
        if !same() || bytes.len() as u64 != self.stamp.len {
            bail!("The file was changed by another program. Open it again.");
        }
        Ok(self.data.get_or_init(|| Arc::new(bytes)).clone())
    }

    fn decoded(self, fit: Option<(u32, u32)>) -> Result<Decoded> {
        let small = match self.small_scale(fit) {
            Some(scale) => self.jpeg(Some(scale)).ok(),
            None => self.halvings(fit).and_then(|halvings| self.by_rows(halvings).ok()),
        };
        let picture = small.map_or_else(|| self.whole(), Ok)?;
        let picture = fit.map_or_else(|| picture.clone(), |fit| picture.fitted(fit));
        Ok(Decoded { source: Arc::new(self), picture })
    }

    /// The smallest scale a JPEG can be decoded at that still fills `fit`.
    fn small_scale(&self, fit: Option<(u32, u32)>) -> Option<JpegScale> {
        let fit =
            fit.filter(|_| self.format == Format::Jpeg && matches!(self.color, ColorType::Rgb8 | ColorType::L8))?;
        let shown = document::shown_width(self.size, fit);
        let width = |scale: JpegScale| self.size.0 as f32 * scale.numerator() as f32 / scale.denominator() as f32;
        // Past half the size, decoding everything is as quick.
        [JpegScale::Eighth, JpegScale::Quarter, JpegScale::ThreeEighths, JpegScale::Half]
            .into_iter()
            .find(|s| width(*s) >= shown)
    }

    /// How often a large PNG, TIFF or BMP can be halved while it is read and
    /// still fill `fit`, if at all.
    fn halvings(&self, fit: Option<(u32, u32)>) -> Option<u32> {
        let large = self.size.0 as u64 * self.size.1 as u64 >= LARGE;
        let shown = document::shown_width(self.size, fit.filter(|_| large && self.parts != Parts::Frames)?);
        let halvings = (1..=8).rev().find(|n| (self.size.0 >> n) as f32 >= shown)?;
        let data = self.data().ok()?;
        self.rows(&data).map(|_| halvings)
    }

    fn rows<'a>(&self, data: &'a [u8]) -> Option<Rows<'a>> {
        // Turning the size a second time gives the one stored.
        Rows::new(data, self.format, self.pose.size(self.size), self.color)
    }

    /// A PNG, TIFF or BMP without ever having all of its own pixels in memory.
    fn by_rows(&self, halvings: u32) -> Result<Picture> {
        let data = self.data()?;
        let rows = self.rows(&data).context("not a kind that is read by rows")?;
        let to_srgb = self.to_srgb(self.color);
        let bgra = rows.read(halvings, |band| {
            if let Some(to_srgb) = &to_srgb {
                to_srgb.bgra(band);
            }
        })?;
        Ok(self.upright(bgra, self.color, halvings > 0))
    }

    /// The whole picture, ready to show: upright and in the screen's colors.
    pub fn whole(&self) -> Result<Picture> {
        let direct = match self.format {
            Format::Jpeg => self.jpeg(None),
            Format::Png | Format::Tiff | Format::Bmp => self.by_rows(0),
            _ => Err(anyhow!("only as pixels")),
        };
        if let Ok(picture) = direct {
            return Ok(picture);
        }
        let image = self.pixels()?;
        let bgra = document::to_bgra(&image);
        let color = image.color();
        drop(image);
        Ok(self.shown(bgra, color, false))
    }

    /// A frame of the animation, ready to show.
    pub fn frame(&self, image: DynamicImage) -> Picture {
        self.shown(document::to_bgra(&image), image.color(), false)
    }

    fn to_srgb(&self, color: ColorType) -> Option<ToSrgb> {
        self.icc.as_deref().filter(|icc| color::fits(icc, !color.has_color())).and_then(ToSrgb::new)
    }

    /// Pixels as stored, made ready to show.
    fn shown(&self, mut bgra: RgbaImage, color: ColorType, scaled: bool) -> Picture {
        if let Some(to_srgb) = self.to_srgb(color) {
            to_srgb.bgra(&mut bgra);
        }
        self.upright(bgra, color, scaled)
    }

    /// Pixels in the screen's colors, turned the way they are shown.
    fn upright(&self, mut bgra: RgbaImage, color: ColorType, scaled: bool) -> Picture {
        if self.pose != Pose::UPRIGHT {
            let turned = document::pose_image(&DynamicImage::ImageRgba8(bgra), self.pose);
            let DynamicImage::ImageRgba8(turned) = turned else { unreachable!("a turn keeps the layout") };
            bgra = turned;
        }
        if scaled { Picture::scaled(bgra, color, self.size) } else { Picture::from_bgra(bgra, color) }
    }

    /// A JPEG straight into the order GPUI uploads, at a fraction of its size
    /// with `scale`. Fails for the rare kinds (CMYK) `pixels` handles.
    fn jpeg(&self, scale: Option<JpegScale>) -> Result<Picture> {
        let data = self.data()?;
        let gray = self.color == ColorType::L8;
        let options = DecoderOptions::default()
            .set_max_width(u16::MAX as usize)
            .set_max_height(u16::MAX as usize)
            .jpeg_set_out_colorspace(if gray { ColorSpace::Luma } else { ColorSpace::BGRA });
        let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data.as_slice()), options);
        decoder.decode_headers()?;
        let input = decoder.input_colorspace().context("no color space")?;
        if !matches!(input, ColorSpace::YCbCr | ColorSpace::RGB | ColorSpace::Luma) {
            bail!("not a kind this decodes");
        }
        let (size, out) = match scale {
            Some(scale) => {
                let mut out = vec![0; decoder.scaled_output_buffer_size(scale).context("too large")?];
                decoder.decode_scaled_into(scale, &mut out)?;
                (decoder.scaled_dimensions(scale).context("no size")?, out)
            }
            None => {
                let mut out = vec![0; decoder.output_buffer_size().context("too large")?];
                decoder.decode_into(&mut out)?;
                (decoder.dimensions().context("no size")?, out)
            }
        };
        let (w, h) = (size.0 as u32, size.1 as u32);
        let bgra = if gray {
            document::to_bgra(&DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, out).context("wrong size")?))
        } else {
            RgbaImage::from_raw(w, h, out).context("wrong size")?
        };
        Ok(self.shown(bgra, self.color, scale.is_some()))
    }

    /// The pixels exactly as the file has them: not turned upright, colors in its
    /// own space, up to 16 bits a channel. What a save starts from.
    pub fn pixels(&self) -> Result<DynamicImage> {
        if let Some(image) = self.ready.lock().unwrap().take() {
            return Ok(image);
        }
        let data = self.data()?;
        match self.format {
            Format::Avif => Ok(avif::decode(&data)?.image),
            Format::Heic => Ok(heic::decode(&data)?.image),
            format => DynamicImage::from_decoder(decoder(&data, format)?).map_err(describe),
        }
    }
}

fn decoder(bytes: &[u8], format: Format) -> Result<impl ImageDecoder + '_> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format.for_image().expect("a format `image` reads"));
    reader.no_limits();
    reader.into_decoder().map_err(describe)
}

fn unreadable(err: std::io::Error) -> anyhow::Error {
    match err.kind() {
        std::io::ErrorKind::NotFound => anyhow!("The file isn't there any more."),
        std::io::ErrorKind::PermissionDenied => anyhow!("You don't have permission to read this file."),
        _ => anyhow!("The file can't be read: {err}."),
    }
}

fn describe(err: image::ImageError) -> anyhow::Error {
    let cut_short = {
        let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(&err);
        let mut found = false;
        while let Some(err) = cause {
            found |=
                err.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof);
            let text = err.to_string().to_ascii_lowercase();
            found |= text.contains("unexpected end of")
                || text.contains("unexpected eof")
                || text.contains("failed to fill whole buffer");
            cause = err.source();
        }
        found
    };
    if cut_short {
        return anyhow!(
            "The file is cut short: the end of it is missing. It may not have finished downloading or copying."
        );
    }
    let (lead, detail) = match &err {
        image::ImageError::Unsupported(e) => ("Still can't decode this file", e.to_string()),
        image::ImageError::Decoding(e) => ("The file looks damaged", e.to_string()),
        image::ImageError::IoError(e) => ("The file can't be read", e.to_string()),
        other => return anyhow!("{other}"),
    };
    let detail = detail.trim_end_matches('.');
    anyhow!("{lead}: {detail}.")
}

fn parts(bytes: &[u8], format: Format) -> Parts {
    let animated = match format {
        Format::Gif => gif_moves(bytes),
        // Its animation control comes before the pixels.
        Format::Png => png_chunks(bytes).take_while(|kind| *kind != b"IDAT").any(|kind| kind == b"acTL"),
        Format::WebP => bytes.get(12..16) == Some(b"VP8X") && bytes.get(20).is_some_and(|flags| flags & 2 != 0),
        _ => false,
    };
    match format {
        _ if animated => Parts::Frames,
        Format::Tiff => match exif::tiff_pages(bytes) {
            1 => Parts::One,
            pages => Parts::Pages(pages),
        },
        Format::Ico => match bytes.get(4..6).map(|n| u16::from_le_bytes([n[0], n[1]])) {
            Some(sizes @ 2..) => Parts::Sizes(sizes as usize),
            _ => Parts::One,
        },
        _ => Parts::One,
    }
}

fn png_chunks(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut at = 8usize;
    std::iter::from_fn(move || {
        let len = u32::from_be_bytes(*bytes.get(at..)?.first_chunk()?) as usize;
        let kind = bytes.get(at + 4..at + 8)?;
        at = at.checked_add(len)?.checked_add(12)?;
        Some(kind)
    })
}

/// Whether a GIF has a second picture in it.
fn gif_moves(bytes: &[u8]) -> bool {
    let table = |flags: u8| if flags & 0x80 != 0 { 3usize << ((flags & 7) + 1) } else { 0 };
    let blocks = |mut at: usize| {
        while let Some(&len) = bytes.get(at) {
            at += 1 + len as usize;
            if len == 0 {
                return Some(at);
            }
        }
        None
    };
    let Some(&flags) = bytes.get(10) else { return false };
    let (mut at, mut pictures) = (13 + table(flags), 0);
    loop {
        let next = match bytes.get(at) {
            Some(0x21) => blocks(at + 2),
            Some(0x2c) => {
                pictures += 1;
                if pictures == 2 {
                    return true;
                }
                bytes.get(at + 9).and_then(|&flags| blocks(at + 10 + table(flags) + 1))
            }
            _ => None,
        };
        let Some(next) = next else { return false };
        at = next;
    }
}

/// Whether a JPEG goes on to its end marker.
fn jpeg_ends(bytes: &[u8]) -> bool {
    if bytes.trim_ascii_end().ends_with(&[0xff, 0xd9]) {
        return true;
    }
    // Something may follow the end (a motion photo's video): walk to it.
    let mut at = 2;
    while let Some(&[mark, kind]) = bytes.get(at..at + 2).and_then(|b| b.first_chunk()) {
        if mark != 0xff || matches!(kind, 0 | 0xff | 0xd0..=0xd8) {
            // Inside the pixels: on to the next marker.
            match bytes[at + 1..].iter().position(|b| *b == 0xff) {
                Some(skip) => at += 1 + skip,
                None => return false,
            }
            continue;
        }
        if kind == 0xd9 {
            return true;
        }
        let Some(&len) = bytes.get(at + 2..).and_then(|b| b.first_chunk()) else { return false };
        at += 2 + u16::from_be_bytes(len) as usize;
    }
    false
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::document::{Edit, Turn, replay};
    use image::{Rgb, RgbImage};

    /// A picture where every corner and edge differs, smooth enough for JPEG.
    pub fn photo(w: u32, h: u32) -> DynamicImage {
        let at = |v: u32, of: u32| (v * 255 / of.max(1)) as u8;
        DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| Rgb([at(x, w), at(y, h), 255 - at(x + y, w + h)])))
    }

    pub fn encoded(image: &DynamicImage, format: Format) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, format.for_image().unwrap()).unwrap();
        out.into_inner()
    }

    /// A GIF of `count` solid frames, 40 ms each, in a color of its own.
    pub fn animation(count: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(&mut out, 30);
        for i in 0..count {
            let frame = RgbaImage::from_pixel(12, 8, image::Rgba([(i * 50) as u8, 0, 200, 255]));
            encoder
                .encode_frame(image::Frame::from_parts(frame, 0, 0, image::Delay::from_numer_denom_ms(40, 1)))
                .unwrap();
        }
        drop(encoder);
        out
    }

    fn near(a: &DynamicImage, b: &DynamicImage, off: u8) {
        assert_eq!((a.width(), a.height()), (b.width(), b.height()));
        let q = b.to_rgb8();
        for (x, y, p) in a.to_rgb8().enumerate_pixels() {
            let q = q.get_pixel(x, y);
            assert!(p.0.iter().zip(q.0).all(|(a, b)| a.abs_diff(b) <= off), "{x},{y}: {p:?} and {q:?}");
        }
    }

    #[test]
    fn formats_are_told_by_their_bytes() {
        let image = photo(40, 30);
        for format in [Format::Png, Format::Jpeg, Format::Gif, Format::WebP, Format::Bmp, Format::Tiff] {
            let source = Source::from_bytes(encoded(&image, format)).unwrap();
            assert_eq!((source.format, source.size, source.parts), (format, (40, 30), Parts::One), "{format:?}");
            assert!(!source.cut_short);
            assert_eq!(source.whole().unwrap().size(), (40, 30));
        }
        assert_eq!(Format::guess(b"\0\0\0\x18ftypheic\0\0\0\0mif1heic"), Some(Format::Heic));
        assert_eq!(Format::guess(b"\0\0\0\x18ftypmif1\0\0\0\0avifmif1"), Some(Format::Avif));
        assert_eq!(Format::guess(b"\0\0\0\x18ftypisom\0\0\0\0mp42"), None);
        assert!(Source::from_bytes(b"just text, not a picture".to_vec()).is_err());
        assert!(Source::from_bytes(Vec::new()).is_err());
    }

    #[test]
    fn small_jpegs_match_the_whole() {
        for gray in [false, true] {
            let image = photo(1600, 1000);
            let image = if gray { DynamicImage::ImageLuma8(image.to_luma8()) } else { image };
            let source = Source::from_bytes(encoded(&image, Format::Jpeg)).unwrap();
            let small = source.small_scale(Some((390, 5000))).unwrap();
            assert_eq!(small, JpegScale::Quarter);
            let small = source.jpeg(Some(small)).unwrap();
            assert!(small.partial);
            assert_eq!((small.size(), document::level_size(&small.levels[0])), ((1600, 1000), (400, 250)));
            let whole = source.whole().unwrap();
            assert!(!whole.partial);
            near(&small.image(), &from_level(&whole, 400.), 8);
            // The window needs all of it: no use in a smaller one.
            assert!(source.small_scale(Some((1500, 1000))).is_none());
        }
    }

    #[test]
    fn large_files_are_halved_as_they_are_read() {
        let image = photo(4801, 3000);
        for format in [Format::Png, Format::Tiff, Format::Bmp] {
            let source = Source::from_bytes(encoded(&image, format)).unwrap();
            assert_eq!(source.halvings(Some((1100, 5000))), Some(2), "{format:?}");
            assert!(source.halvings(Some((4000, 5000))).is_none(), "the window needs more than half");
            assert!(source.halvings(None).is_none());
            let whole = source.whole().unwrap();
            assert!(!whole.partial);
            assert_eq!(whole.image(), image);
            let small = source.by_rows(2).unwrap();
            assert!(small.partial);
            assert_eq!((small.size(), document::level_size(&small.levels[0])), ((4801, 3000), (1200, 750)));
            assert!(small.levels[0].as_bytes(0) == whole.levels[2].as_bytes(0));
            let decoded = source.decoded(Some((1100, 5000))).unwrap();
            assert!(decoded.picture.partial);
        }
        // Small ones are there whole.
        let source = Source::from_bytes(encoded(&photo(1600, 1000), Format::Png)).unwrap();
        assert!(source.halvings(Some((100, 100))).is_none());
    }

    #[test]
    fn a_large_heic_is_not_decoded_to_learn_its_size() {
        let dir = crate::save::tests::folder("heic-ahead");
        let path = dir.join("a.avif");
        // Says it is a picture of 64×48, and has no pixels: decoding it fails.
        let mut bytes = include_bytes!("../tests/data/colors.avif").to_vec();
        let pixels = bytes.windows(4).position(|w| w == b"mdat").unwrap() + 4;
        bytes[pixels..].fill(0);
        std::fs::write(&path, bytes).unwrap();
        let ahead = |max| open_ahead(&path, Some((10, 10)), max, &Cancel::default());
        assert!(ahead(64 * 48 - 1).is_none());
        let decoded = ahead(64 * 48).expect("one that is small enough is decoded");
        // macOS's decoder makes a picture of it all the same.
        if !cfg!(target_os = "macos") {
            assert!(decoded.is_err());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn from_level(picture: &Picture, width: f32) -> DynamicImage {
        let level = picture.level_for(width);
        let (w, h) = document::level_size(level);
        let bgra = RgbaImage::from_raw(w, h, level.as_bytes(0).unwrap().to_vec()).unwrap();
        // `to_bgra` swaps red and blue, whichever way they were.
        DynamicImage::ImageRgba8(document::to_bgra(&DynamicImage::ImageRgba8(bgra)))
    }

    #[test]
    fn a_camera_held_sideways_shows_upright() {
        use image::ImageEncoder;
        let image = photo(640, 400);
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100);
        encoder.set_exif_metadata(exif::tests::sample(true, 6)).unwrap();
        encoder.encode_image(&image.to_rgb8()).unwrap();
        let source = Source::from_bytes(bytes).unwrap();
        assert_eq!((source.size, source.pose), ((400, 640), Turn::Right.into()));
        let upright = replay(image, Turn::Right.into(), &[]);
        near(&source.whole().unwrap().image(), &upright, 12);
        let small = source.jpeg(source.small_scale(Some((100, 160)))).unwrap();
        assert_eq!((small.size(), document::level_size(&small.levels[0])), ((400, 640), (100, 160)));
        // Edits are made to the picture as shown.
        let edited = source.whole().unwrap().edited(&[Edit::Turn(Turn::Left)]);
        near(&edited.image(), &source.pixels().unwrap(), 12);
    }

    #[test]
    fn more_than_one_picture_is_noticed() {
        assert_eq!(Source::from_bytes(animation(3)).unwrap().parts, Parts::Frames);
        assert_eq!(Source::from_bytes(animation(1)).unwrap().parts, Parts::One);
        let mut pages = Cursor::new(Vec::new());
        let mut tiff = tiff::encoder::TiffEncoder::new(&mut pages).unwrap();
        for _ in 0..3 {
            tiff.write_image::<tiff::encoder::colortype::Gray8>(4, 2, &[7; 8]).unwrap();
        }
        drop(tiff);
        assert_eq!(Source::from_bytes(pages.into_inner()).unwrap().parts, Parts::Pages(3));
    }

    #[test]
    fn a_cut_short_file_says_so() {
        let image = photo(400, 300);
        let mut jpeg = encoded(&image, Format::Jpeg);
        let whole = jpeg.len();
        // Something after the end is not a missing end.
        jpeg.extend(b"a motion photo's video \xff\x01\x02");
        assert!(!Source::from_bytes(jpeg.clone()).unwrap().cut_short);
        jpeg.truncate(whole / 2);
        let source = Source::from_bytes(jpeg).unwrap();
        assert!(source.cut_short);
        // What is there still shows.
        assert_eq!(source.whole().unwrap().size(), (400, 300));
        for format in [Format::Png, Format::Bmp, Format::Tiff] {
            let mut bytes = encoded(&image, format);
            bytes.truncate(bytes.len() / 2);
            let err = Source::from_bytes(bytes).and_then(|s| s.whole().map(|_| ())).unwrap_err();
            assert!(err.to_string().contains("cut short"), "{format:?}: {err}");
        }
    }

    #[test]
    fn bytes_let_go_are_read_again_unless_the_file_changed() {
        let dir = crate::save::tests::folder("reread");
        let path = dir.join("a.png");
        std::fs::write(&path, encoded(&photo(8, 6), Format::Png)).unwrap();
        let decoded = open_ahead(&path, Some((100, 100)), 1000, &Cancel::default()).unwrap().unwrap();
        assert!(decoded.source.data.get().is_none());
        assert_eq!(decoded.source.pixels().unwrap().width(), 8);
        let again = decoded.source.without_data();
        std::fs::write(&path, encoded(&photo(80, 60), Format::Png)).unwrap();
        assert!(again.data().unwrap_err().to_string().contains("changed"));
        assert!(open_ahead(&path, Some((100, 100)), 1000, &Cancel::default()).is_none(), "over the limit");
        let stopped = Cancel::default();
        stopped.cancel();
        assert!(open(&path, None, &stopped).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
