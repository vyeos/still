//! AVIF, decoded by Still itself: the AV1 decoder is written in Rust and built in.
//! The kinds it doesn't know (large pictures made of tiles) go to the system's.

use anyhow::{Result, anyhow, bail};
use avif_decode::{Decoder, Image};
use image::{DynamicImage, ImageBuffer};

use crate::heic;
use crate::heif::{self, Found};

pub fn decode(bytes: &[u8]) -> Result<Found> {
    match own(bytes) {
        Ok(image) => {
            let heif::Notes { pose, icc, exif } = heif::notes(bytes);
            Ok(Found { image, pose, icc, exif })
        }
        Err(err) => heic::decode(bytes).map_err(|_| anyhow!("Still can't decode this AVIF file: {err}.")),
    }
}

fn own(bytes: &[u8]) -> Result<DynamicImage> {
    if !heif::complete(bytes) {
        bail!("it is cut short");
    }
    // Each comes out as one block, without gaps between the rows.
    macro_rules! image {
        ($pixels:expr, $layout:ident) => {{
            let (w, h) = ($pixels.width() as u32, $pixels.height() as u32);
            let samples = bytemuck::cast_slice($pixels.buf()).to_vec();
            ImageBuffer::from_raw(w, h, samples).map(DynamicImage::$layout)
        }};
    }
    let built = match Decoder::from_avif(bytes)?.to_image()? {
        Image::Rgb8(pixels) => image!(pixels, ImageRgb8),
        Image::Rgba8(pixels) => image!(pixels, ImageRgba8),
        Image::Gray8(pixels) => image!(pixels, ImageLuma8),
        Image::Rgb16(pixels) => image!(pixels, ImageRgb16),
        Image::Rgba16(pixels) => image!(pixels, ImageRgba16),
        Image::Gray16(pixels) => image!(pixels, ImageLuma16),
    };
    built.ok_or_else(|| anyhow!("its size is wrong"))
}

#[cfg(test)]
mod tests {
    use crate::source::{Format, Source};

    #[test]
    fn still_decodes_avif_itself() {
        for (file, deep) in [
            (&include_bytes!("../tests/data/colors.avif")[..], false),
            (include_bytes!("../tests/data/colors-10-bit.avif"), true),
        ] {
            let image = super::own(file).unwrap();
            assert_eq!((image.width(), image.height()), (64, 48));
            assert_eq!(image.color().bytes_per_pixel() > 4, deep);
            // Red, green, blue and white quarters.
            let rgb = image.to_rgb8();
            for (x, y, color) in
                [(10, 10, [255, 0, 0]), (50, 10, [0, 255, 0]), (10, 40, [0, 0, 255]), (50, 40, [255; 3])]
            {
                let found = rgb.get_pixel(x, y).0;
                assert!(found.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 12), "{x},{y}: {found:?}");
            }
            let source = Source::from_bytes(file.to_vec()).unwrap();
            assert_eq!((source.format, source.size), (Format::Avif, (64, 48)));
            assert!(!source.whole().unwrap().partial);
        }
        let mut cut = include_bytes!("../tests/data/colors.avif").to_vec();
        cut.truncate(cut.len() / 2);
        assert!(super::own(&cut).unwrap_err().to_string().contains("cut short"));
        assert!(Source::from_bytes(cut).is_err());
    }
}
