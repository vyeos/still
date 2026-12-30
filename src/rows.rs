//! Large PNG, TIFF and BMP files, a band of rows at a time.
//!
//! Decoding one whole takes its pixels twice over: as the file has them, and as
//! what is shown. Read in bands, each becomes what is shown (halved a few times
//! where the window needs no more) before the next is read, so only the result
//! and one band are ever there. The result is the same to the pixel.
//!
//! Only the kinds that come in rows: an interlaced PNG, a TIFF in tiles or planes
//! and a compressed BMP are left to [`crate::source`], which decodes them whole.

use std::io::Cursor;

use anyhow::{Context as _, Result, bail, ensure};
use image::{ColorType, DynamicImage, ImageBuffer, RgbaImage};
use tiff::decoder::{ChunkType, Decoder, DecodingResult, Limits};
use tiff::tags::Tag;

use crate::document::{halve, to_bgra};
use crate::source::Format;

/// About how much of the file's pixels are unpacked at once.
const BAND: usize = 4 << 20;

/// A file whose rows can be read one after the other.
pub struct Rows<'a> {
    /// As stored, not turned.
    size: (u32, u32),
    color: ColorType,
    from: From<'a>,
}

enum From<'a> {
    Png(Box<png::Reader<Cursor<&'a [u8]>>>),
    /// And how many strips there are.
    Tiff(Box<Decoder<Cursor<&'a [u8]>>>, u32),
    /// The strips of an uncompressed one, often a single one with all of it.
    Strips(Vec<&'a [u8]>),
    Bmp(Bmp<'a>),
}

/// An uncompressed BMP: rows of blue, green, red, and perhaps an unused byte.
struct Bmp<'a> {
    pixels: &'a [u8],
    channels: usize,
    /// The usual order: the last row comes first.
    upwards: bool,
}

impl<'a> Rows<'a> {
    /// `None` for the kinds this doesn't read. `size` and `color` are what the
    /// file's decoder says it has.
    pub fn new(data: &'a [u8], format: Format, size: (u32, u32), color: ColorType) -> Option<Self> {
        let from = match format {
            Format::Png => {
                let limits = png::Limits { bytes: usize::MAX };
                let mut decoder = png::Decoder::new_with_limits(Cursor::new(data), limits);
                decoder.set_transformations(png::Transformations::EXPAND);
                let reader = decoder.read_info().ok()?;
                let row = size.0 as usize * color.bytes_per_pixel() as usize;
                let plain = !reader.info().interlaced && reader.output_line_size(size.0) == Some(row);
                From::Png(Box::new(plain.then_some(reader)?))
            }
            Format::Tiff => {
                let mut decoder = Decoder::new(Cursor::new(data)).ok()?.with_limits(Limits::unlimited());
                let stored = match decoder.colortype().ok()? {
                    tiff::ColorType::Gray(8) => ColorType::L8,
                    tiff::ColorType::Gray(16) => ColorType::L16,
                    tiff::ColorType::GrayA(8) => ColorType::La8,
                    tiff::ColorType::GrayA(16) => ColorType::La16,
                    tiff::ColorType::RGB(8) => ColorType::Rgb8,
                    tiff::ColorType::RGB(16) => ColorType::Rgb16,
                    tiff::ColorType::RGBA(8) => ColorType::Rgba8,
                    tiff::ColorType::RGBA(16) => ColorType::Rgba16,
                    _ => return None,
                };
                let planar = decoder.find_tag_unsigned::<u16>(Tag::PlanarConfiguration).ok()?.unwrap_or(1) != 1;
                if stored != color || planar || decoder.get_chunk_type() != ChunkType::Strip {
                    return None;
                }
                let strips = decoder.strip_count().ok()?;
                match plain_strips(data, &mut decoder, strips, color) {
                    Some(strips) => From::Strips(strips),
                    None => From::Tiff(Box::new(decoder), strips),
                }
            }
            Format::Bmp => From::Bmp(Bmp::new(data, size, color)?),
            _ => return None,
        };
        Some(Self { size, color, from })
    }

    /// The picture as BGRA, halved `halvings` times. `finish` gets every band of
    /// it at full size first, to change its colors.
    pub fn read(self, halvings: u32, finish: impl Fn(&mut [u8])) -> Result<RgbaImage> {
        let (w, h) = self.size;
        let row = w as usize * self.color.bytes_per_pixel() as usize;
        ensure!(row > 0 && h > 0, "it has no pixels");
        let rows = (BAND / row).max(1).next_multiple_of(1 << halvings);
        let (out_w, out_h) = ((w >> halvings).max(1), (h >> halvings).max(1));
        let mut bands = Bands {
            width: w,
            row,
            color: self.color,
            halvings,
            finish,
            waiting: Vec::new(),
            full: row * rows.min(h as usize),
            out: Vec::with_capacity(out_w as usize * out_h as usize * 4),
        };
        match self.from {
            From::Png(mut reader) => {
                let deep = bytes_a_sample(self.color) == 2;
                let mut line = vec![0; row];
                while reader.read_row(&mut line)?.is_some() {
                    if deep {
                        // Stored with the high byte first.
                        line.as_chunks_mut::<2>().0.iter_mut().for_each(|s| *s = u16::from_be_bytes(*s).to_ne_bytes());
                    }
                    bands.add(&line)?;
                }
            }
            From::Tiff(mut decoder, strips) => {
                for strip in 0..strips {
                    match decoder.read_chunk(strip)? {
                        DecodingResult::U8(samples) => bands.add(&samples)?,
                        DecodingResult::U16(samples) => bands.add(bytemuck::cast_slice(&samples))?,
                        _ => bail!("not a kind this decodes"),
                    }
                }
            }
            From::Strips(strips) => strips.into_iter().try_for_each(|strip| bands.add(strip))?,
            From::Bmp(bmp) => bmp.read(w as usize, h as usize, |line| bands.add(line))?,
        }
        bands.close()?;
        ensure!(bands.out.len() == out_w as usize * out_h as usize * 4, "some of its rows are missing");
        RgbaImage::from_raw(out_w, out_h, bands.out).context("wrong size")
    }
}

/// Where a TIFF has its pixels just as they are needed: `None` if they are packed,
/// deeper than 8 bits, or stored some other way than usual.
fn plain_strips<'a>(
    data: &'a [u8],
    decoder: &mut Decoder<Cursor<&'a [u8]>>,
    strips: u32,
    color: ColorType,
) -> Option<Vec<&'a [u8]>> {
    let mut is = |tag, usual: u16, wanted: &[u16]| {
        decoder.find_tag_unsigned::<u16>(tag).is_ok_and(|value| wanted.contains(&value.unwrap_or(usual)))
    };
    // Black is zero, or red, green and blue.
    let plain = is(Tag::Compression, 1, &[1])
        && is(Tag::Predictor, 1, &[1])
        && is(Tag::FillOrder, 1, &[1])
        && is(Tag::PhotometricInterpretation, 0, &[1, 2]);
    if !plain || bytes_a_sample(color) != 1 {
        return None;
    }
    let offsets = decoder.get_tag_u64_vec(Tag::StripOffsets).ok()?;
    let strip = |(strip, offset): (u32, u64)| {
        let (w, h) = decoder.chunk_data_dimensions(strip);
        let start = usize::try_from(offset).ok()?;
        data.get(start..)?.get(..w as usize * h as usize * color.bytes_per_pixel() as usize)
    };
    (offsets.len() == strips as usize).then(|| (0..strips).zip(offsets).map(strip).collect())?
}

fn bytes_a_sample(color: ColorType) -> u8 {
    color.bytes_per_pixel() / color.channel_count()
}

struct Bands<F> {
    width: u32,
    /// Bytes in a row, as the file has it.
    row: usize,
    color: ColorType,
    halvings: u32,
    finish: F,
    /// Rows for the next band, which is made once there are `full` bytes.
    waiting: Vec<u8>,
    full: usize,
    out: Vec<u8>,
}

impl<F: Fn(&mut [u8])> Bands<F> {
    fn add(&mut self, mut rows: &[u8]) -> Result<()> {
        while !rows.is_empty() {
            if self.waiting.capacity() == 0 {
                self.waiting.reserve_exact(self.full);
            }
            let (now, later) = rows.split_at(rows.len().min(self.full - self.waiting.len()));
            self.waiting.extend_from_slice(now);
            rows = later;
            if self.waiting.len() == self.full {
                self.close()?;
            }
        }
        Ok(())
    }

    /// Makes a band of the rows there are.
    fn close(&mut self) -> Result<()> {
        let rows = (self.waiting.len() / self.row) as u32;
        // Halving leaves the odd ones at the end out.
        if rows >> self.halvings == 0 {
            return Ok(());
        }
        let band = image_of(self.width, rows, self.color, std::mem::take(&mut self.waiting)).context("wrong size")?;
        let mut bgra = to_bgra(&band);
        drop(band);
        (self.finish)(&mut bgra);
        for _ in 0..self.halvings {
            bgra = halve(&bgra, !self.color.has_alpha());
        }
        self.out.extend_from_slice(&bgra);
        Ok(())
    }
}

/// Samples in the machine's own order as an image.
fn image_of(w: u32, h: u32, color: ColorType, bytes: Vec<u8>) -> Option<DynamicImage> {
    let deep = |bytes: Vec<u8>| bytemuck::pod_collect_to_vec::<u8, u16>(&bytes);
    match color {
        ColorType::L8 => ImageBuffer::from_raw(w, h, bytes).map(DynamicImage::ImageLuma8),
        ColorType::La8 => ImageBuffer::from_raw(w, h, bytes).map(DynamicImage::ImageLumaA8),
        ColorType::Rgb8 => ImageBuffer::from_raw(w, h, bytes).map(DynamicImage::ImageRgb8),
        ColorType::Rgba8 => ImageBuffer::from_raw(w, h, bytes).map(DynamicImage::ImageRgba8),
        ColorType::L16 => ImageBuffer::from_raw(w, h, deep(bytes)).map(DynamicImage::ImageLuma16),
        ColorType::La16 => ImageBuffer::from_raw(w, h, deep(bytes)).map(DynamicImage::ImageLumaA16),
        ColorType::Rgb16 => ImageBuffer::from_raw(w, h, deep(bytes)).map(DynamicImage::ImageRgb16),
        ColorType::Rgba16 => ImageBuffer::from_raw(w, h, deep(bytes)).map(DynamicImage::ImageRgba16),
        _ => None,
    }
}

impl<'a> Bmp<'a> {
    fn new(data: &'a [u8], (w, h): (u32, u32), color: ColorType) -> Option<Self> {
        let number = |at: usize| Some(u32::from_le_bytes(*data.get(at..)?.first_chunk()?));
        let (header, width, height) = (number(14)?, number(18)? as i32, number(22)? as i32);
        let (bits, packing) = (number(28)? & 0xffff, number(30)?);
        let known = header >= 40 && packing == 0 && matches!(bits, 24 | 32) && color == ColorType::Rgb8;
        if !known || (width.unsigned_abs(), height.unsigned_abs()) != (w, h) || width < 0 {
            return None;
        }
        Some(Self { pixels: data.get(number(10)? as usize..)?, channels: bits as usize / 8, upwards: height > 0 })
    }

    fn read(&self, w: usize, h: usize, mut each: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        // Every row starts at a multiple of four bytes.
        let stride = (w * self.channels).next_multiple_of(4);
        let mut line = vec![0; w * 3];
        for y in 0..h {
            let at = if self.upwards { h - 1 - y } else { y } * stride;
            let stored = self.pixels.get(at..at + w * self.channels).context("the end of it is missing")?;
            for (d, s) in line.as_chunks_mut::<3>().0.iter_mut().zip(stored.chunks_exact(self.channels)) {
                *d = [s[2], s[1], s[0]];
            }
            each(&line)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Picture, level_size};
    use crate::source::Source;
    use crate::source::tests::{encoded, photo};

    /// Every kind of pixels a file may have, of a size no halving fits.
    fn layouts() -> Vec<DynamicImage> {
        let image = photo(703, 1201);
        let mut clear = image.to_rgba8();
        clear.enumerate_pixels_mut().for_each(|(x, y, p)| p[3] = (x + y) as u8);
        let clear = DynamicImage::ImageRgba8(clear);
        vec![
            DynamicImage::ImageLuma8(image.to_luma8()),
            DynamicImage::ImageLumaA8(clear.to_luma_alpha8()),
            DynamicImage::ImageLuma16(image.to_luma16()),
            DynamicImage::ImageRgb16(image.to_rgb16()),
            DynamicImage::ImageRgba16(clear.to_rgba16()),
            clear,
            image,
        ]
    }

    #[test]
    fn bands_make_the_same_picture_as_the_whole() {
        let mut read = 0;
        for format in [Format::Png, Format::Tiff, Format::Bmp] {
            for image in layouts() {
                let mut out = Cursor::new(Vec::new());
                if image.write_to(&mut out, format.for_image().unwrap()).is_err() {
                    continue;
                }
                let bytes = out.into_inner();
                let color = Source::from_bytes(bytes.clone()).unwrap().color;
                let whole = Picture::new(&image::load_from_memory(&bytes).unwrap());
                for halvings in 0..4 {
                    let Some(rows) = Rows::new(&bytes, format, (703, 1201), color) else {
                        continue;
                    };
                    read += 1;
                    let made = rows.read(halvings, |_| ()).unwrap();
                    let level = &whole.levels[halvings as usize];
                    assert_eq!(made.dimensions(), level_size(level), "{format:?} {color:?} {halvings}");
                    assert!(made.as_raw() == level.as_bytes(0).unwrap(), "{format:?} {color:?} {halvings}");
                }
            }
        }
        // Seven kinds of PNG, at least gray and color as TIFF, color as BMP.
        assert!(read >= (7 + 2 + 1) * 4, "{read}");
    }

    #[test]
    fn an_uncompressed_tiff_is_read_where_it_is() {
        use tiff::encoder::{Compression, TiffEncoder, colortype::RGB8};
        let image = photo(300, 200).to_rgb8();
        for (packing, plain) in [(Compression::Uncompressed, true), (Compression::Lzw, false)] {
            let mut out = Cursor::new(Vec::new());
            let mut file = TiffEncoder::new(&mut out).unwrap().with_compression(packing);
            let mut page = file.new_image::<RGB8>(300, 200).unwrap();
            page.rows_per_strip(64).unwrap();
            page.write_data(&image).unwrap();
            let bytes = out.into_inner();
            let rows = Rows::new(&bytes, Format::Tiff, (300, 200), ColorType::Rgb8).unwrap();
            assert_eq!(matches!(&rows.from, From::Strips(strips) if strips.len() == 4), plain);
            assert_eq!(rows.read(0, |_| ()).unwrap(), to_bgra(&DynamicImage::ImageRgb8(image.clone())));
        }
    }

    #[test]
    fn colors_are_changed_before_halving() {
        let bytes = encoded(&photo(64, 48), Format::Png);
        let rows = Rows::new(&bytes, Format::Png, (64, 48), ColorType::Rgb8).unwrap();
        let made = rows.read(1, |band| band.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[0] = 9)).unwrap();
        assert!(made.pixels().all(|p| p[0] == 9));
    }

    #[test]
    fn a_missing_end_is_an_error() {
        for format in [Format::Png, Format::Tiff, Format::Bmp] {
            let mut bytes = encoded(&photo(300, 200), format);
            bytes.truncate(bytes.len() / 2);
            // A TIFF's index is at its end: without it there is nothing to start on.
            if let Some(rows) = Rows::new(&bytes, format, (300, 200), ColorType::Rgb8) {
                assert!(rows.read(0, |_| ()).is_err(), "{format:?}");
            }
        }
    }

    #[test]
    fn what_has_no_rows_is_left_alone() {
        let jpeg = encoded(&photo(40, 30), Format::Jpeg);
        assert!(Rows::new(&jpeg, Format::Jpeg, (40, 30), ColorType::Rgb8).is_none());
        // Another size or color than the file's own.
        let bmp = encoded(&photo(40, 30), Format::Bmp);
        assert!(Rows::new(&bmp, Format::Bmp, (30, 40), ColorType::Rgb8).is_none());
        assert!(Rows::new(&bmp, Format::Bmp, (40, 30), ColorType::Rgba8).is_none());
    }
}
