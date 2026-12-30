//! The picture on screen: display textures, turning and cropping them, and the
//! list of images in a folder. Nothing here touches the UI, so all of it can
//! run on a background thread.
//!
//! Reading a file is in [`crate::source`], writing one in [`crate::save`].

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::RenderImage;
use image::{ColorType, DynamicImage, ImageBuffer, Pixel, RgbaImage};
use rayon::prelude::*;

/// File extensions Still opens, and lists when stepping through a folder.
pub const EXTENSIONS: &[&str] = &[
    "png", "apng", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "bmp", "tif", "tiff", "ico", "avif", "heic", "heif",
    "hif",
];

/// Longest side of a texture uploaded whole. Larger ones are only shown a tile
/// at a time (see `crate::ui::stage`): one upload of a 48-megapixel photo holds
/// the window up for a fifth of a second.
pub const MAX_WHOLE: u32 = 4096;

/// Smaller display textures stop once their longest side would drop below this.
const MIN_LEVEL: u32 = 96;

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

/// Any number of turns and flips as one: which way round the pixels are.
///
/// The pixel at (x, y) comes from (x, y) in the image before, or (y, x) with
/// `swap`, counted from the right with `flip_x` and from the bottom with
/// `flip_y` (the sides of the image before).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pose {
    pub swap: bool,
    pub flip_x: bool,
    pub flip_y: bool,
}

impl Pose {
    pub const UPRIGHT: Pose = Pose { swap: false, flip_x: false, flip_y: false };

    /// This pose, then `next` on top of it.
    pub fn then(self, next: Pose) -> Pose {
        let (x, y) = if self.swap { (next.flip_y, next.flip_x) } else { (next.flip_x, next.flip_y) };
        Pose { swap: self.swap ^ next.swap, flip_x: self.flip_x ^ x, flip_y: self.flip_y ^ y }
    }

    pub fn of(turns: impl IntoIterator<Item = Turn>) -> Pose {
        turns.into_iter().fold(Pose::UPRIGHT, |pose, turn| pose.then(turn.into()))
    }

    /// The size of a `size` image once turned.
    pub fn size(self, (w, h): (u32, u32)) -> (u32, u32) {
        if self.swap { (h, w) } else { (w, h) }
    }
}

impl From<Turn> for Pose {
    fn from(turn: Turn) -> Pose {
        match turn {
            Turn::Right => Pose { swap: true, flip_x: false, flip_y: true },
            Turn::Left => Pose { swap: true, flip_x: true, flip_y: false },
            Turn::FlipH => Pose { swap: false, flip_x: true, flip_y: false },
            Turn::FlipV => Pose { swap: false, flip_x: false, flip_y: true },
        }
    }
}

impl From<image::metadata::Orientation> for Pose {
    fn from(orientation: image::metadata::Orientation) -> Pose {
        use image::metadata::Orientation::*;
        match orientation {
            NoTransforms => Pose::UPRIGHT,
            Rotate90 => Pose::of([Turn::Right]),
            Rotate180 => Pose::of([Turn::FlipH, Turn::FlipV]),
            Rotate270 => Pose::of([Turn::Left]),
            FlipHorizontal => Pose::of([Turn::FlipH]),
            FlipVertical => Pose::of([Turn::FlipV]),
            Rotate90FlipH => Pose::of([Turn::Right, Turn::FlipH]),
            Rotate270FlipH => Pose::of([Turn::Left, Turn::FlipH]),
        }
    }
}

/// A run of edits with the turns between two crops as one pose, so each pixel
/// moves once however often the image was turned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Pose(Pose),
    Crop { x: u32, y: u32, w: u32, h: u32 },
}

/// `edits`, starting from an image that is still to be posed as `first`.
pub fn moves(first: Pose, edits: &[Edit]) -> Vec<Move> {
    let mut all = Vec::new();
    let mut pose = first;
    for edit in edits {
        match *edit {
            Edit::Turn(turn) => pose = pose.then(turn.into()),
            Edit::Crop { x, y, w, h } => {
                if pose != Pose::UPRIGHT {
                    all.push(Move::Pose(std::mem::take(&mut pose)));
                }
                all.push(Move::Crop { x, y, w, h });
            }
        }
    }
    if pose != Pose::UPRIGHT {
        all.push(Move::Pose(pose));
    }
    all
}

/// The image posed as `first`, then with `edits` made to it.
pub fn replay(image: DynamicImage, first: Pose, edits: &[Edit]) -> DynamicImage {
    moves(first, edits).into_iter().fold(image, |image, step| match step {
        Move::Pose(pose) => pose_image(&image, pose),
        Move::Crop { x, y, w, h } => image.crop_imm(x, y, w, h),
    })
}

/// The turns that lead from one run of edits to another, when only turns do:
/// what they share stays, turns only the first has are turned back.
pub fn turns_between(from: &[Edit], to: &[Edit]) -> Option<Vec<Turn>> {
    let shared = from.iter().zip(to).take_while(|(a, b)| a == b).count();
    let turn = |edit: &Edit| match edit {
        Edit::Turn(turn) => Some(*turn),
        Edit::Crop { .. } => None,
    };
    let back = from[shared..].iter().rev().map(|e| turn(e).map(Turn::inverse));
    back.chain(to[shared..].iter().map(turn)).collect()
}

/// Side of the blocks a quarter turn works in: small enough that the rows it
/// reads and the ones it writes stay in the cache.
const BLOCK: usize = 32;

/// `w`×`h` pixels of `N` samples each, posed, split across cores by rows.
fn pose_samples<T: Copy + Send + Sync, const N: usize>(src: &[T], w: usize, h: usize, pose: Pose) -> Vec<T> {
    let Some(&fill) = src.first() else { return Vec::new() };
    let mut out = vec![fill; src.len()];
    let pixels = src.as_chunks::<N>().0;
    if !pose.swap {
        out.par_chunks_mut(w * N).enumerate().for_each(|(y, dst)| {
            let row = &pixels[if pose.flip_y { h - 1 - y } else { y } * w..][..w];
            let dst = dst.as_chunks_mut::<N>().0;
            if pose.flip_x {
                dst.iter_mut().zip(row.iter().rev()).for_each(|(d, s)| *d = *s);
            } else {
                dst.copy_from_slice(row);
            }
        });
        return out;
    }
    // A quarter turn: each output row is `h` wide and reads a column.
    out.par_chunks_mut(h * N * BLOCK).enumerate().for_each(|(block, dst)| {
        let dst = dst.as_chunks_mut::<N>().0;
        let (first, rows) = (block * BLOCK, dst.len() / h);
        for from in (0..h).step_by(BLOCK) {
            for x in from..(from + BLOCK).min(h) {
                let line = &pixels[if pose.flip_y { h - 1 - x } else { x } * w..][..w];
                if pose.flip_x {
                    for (row, s) in line[w - first - rows..w - first].iter().rev().enumerate() {
                        dst[row * h + x] = *s;
                    }
                } else {
                    for (row, s) in line[first..first + rows].iter().enumerate() {
                        dst[row * h + x] = *s;
                    }
                }
            }
        }
    });
    out
}

fn pose_buffer<P>(buffer: &ImageBuffer<P, Vec<P::Subpixel>>, pose: Pose) -> ImageBuffer<P, Vec<P::Subpixel>>
where
    P: Pixel + Send + Sync,
    P::Subpixel: Send + Sync,
{
    let (w, h) = buffer.dimensions();
    let (raw, cols, rows) = (buffer.as_raw(), w as usize, h as usize);
    let raw = match P::CHANNEL_COUNT {
        1 => pose_samples::<_, 1>(raw, cols, rows, pose),
        2 => pose_samples::<_, 2>(raw, cols, rows, pose),
        3 => pose_samples::<_, 3>(raw, cols, rows, pose),
        _ => pose_samples::<_, 4>(raw, cols, rows, pose),
    };
    let (w, h) = pose.size((w, h));
    ImageBuffer::from_raw(w, h, raw).expect("a turn keeps the number of samples")
}

/// The whole image posed, in parallel for every pixel layout `image` has.
pub fn pose_image(image: &DynamicImage, pose: Pose) -> DynamicImage {
    use DynamicImage::*;
    match image {
        ImageLuma8(b) => ImageLuma8(pose_buffer(b, pose)),
        ImageLumaA8(b) => ImageLumaA8(pose_buffer(b, pose)),
        ImageRgb8(b) => ImageRgb8(pose_buffer(b, pose)),
        ImageRgba8(b) => ImageRgba8(pose_buffer(b, pose)),
        ImageLuma16(b) => ImageLuma16(pose_buffer(b, pose)),
        ImageLumaA16(b) => ImageLumaA16(pose_buffer(b, pose)),
        ImageRgb16(b) => ImageRgb16(pose_buffer(b, pose)),
        ImageRgba16(b) => ImageRgba16(pose_buffer(b, pose)),
        ImageRgb32F(b) => ImageRgb32F(pose_buffer(b, pose)),
        ImageRgba32F(b) => ImageRgba32F(pose_buffer(b, pose)),
        // Layouts `image` may add: none it decodes to today.
        other => ImageRgba16(pose_buffer(&other.to_rgba16(), pose)),
    }
}

/// An image ready to show: display textures from full size down in halves, so
/// a zoomed-out view samples a texture near its on-screen size instead of
/// skipping most of the pixels of a huge one.
///
/// They are 8 bits a channel and in the screen's color space (sRGB). What the
/// file holds beyond that is not here: saving starts from the file's own bytes
/// (see [`crate::source::Source`]).
#[derive(Clone)]
pub struct Picture {
    pub levels: Vec<Arc<RenderImage>>,
    /// How the pixels were laid out, to read them back from `levels[0]`.
    color: ColorType,
    size: (u32, u32),
    /// The full-size texture isn't here: enough to show it fitted, not to zoom
    /// in on or crop.
    pub partial: bool,
}

impl Picture {
    #[cfg(test)]
    pub fn new(image: &DynamicImage) -> Self {
        Self::from_bgra(to_bgra(image), image.color())
    }

    /// From 8-bit BGRA with straight alpha, the order GPUI uploads. `color` is
    /// the layout the pixels came in.
    pub fn from_bgra(bgra: RgbaImage, color: ColorType) -> Self {
        let size = bgra.dimensions();
        Self { levels: build_levels(bgra, !color.has_alpha()), color, size, partial: false }
    }

    /// From an image decoded at a fraction of its `size`.
    pub fn scaled(bgra: RgbaImage, color: ColorType, size: (u32, u32)) -> Self {
        Self { size, partial: true, ..Self::from_bgra(bgra, color) }
    }

    /// The picture with a texture of exactly the size it has when fitted into
    /// `fit` (device pixels): each of its pixels is one of the screen's, which
    /// is as sharp as it gets, and a larger one needn't go to the graphics card.
    /// Takes a few milliseconds; unchanged if there is one already, or if
    /// nothing larger is there to make it from.
    pub fn fitted(&self, fit: (u32, u32)) -> Picture {
        let (w, h) = fitted_size(self.size, fit);
        let Some(from) = self.larger_than(w) else { return self.clone() };
        let level = &self.levels[from];
        let bytes = level.as_bytes(0).expect("a texture has one frame");
        let resized = resize(bytes, level_size(level), (w, h), !self.color.has_alpha());
        let mut levels = self.levels.clone();
        levels.insert(from + 1, to_texture(resized));
        Picture { levels, ..self.clone() }
    }

    /// The texture to make one `width` wide from, if there is none of that
    /// width: the smallest larger one.
    fn larger_than(&self, width: u32) -> Option<usize> {
        let from = self.levels.iter().rposition(|level| level_size(level).0 >= width)?;
        (level_size(&self.levels[from]).0 > width).then_some(from)
    }

    /// The picture with only what showing it fitted into `fit` (device
    /// pixels) needs: the smallest texture at least as wide as it appears
    /// there, and smaller ones for a smaller window. Unchanged if it would need
    /// the full-size texture anyway.
    pub fn trimmed(&self, fit: (u32, u32)) -> Picture {
        let shown = fitted_size(self.size, fit).0;
        let first = self.levels.iter().rposition(|level| level_size(level).0 >= shown).unwrap_or(0);
        if first == 0 {
            return self.clone();
        }
        // One hardly smaller than the first is no use. The last always stays: see `same`.
        let (width, last) = (level_size(&self.levels[first]).0, self.levels.len() - 1);
        let useful = |i: usize| i == first || i == last || level_size(&self.levels[i]).0 * 4 <= width * 3;
        let levels = (first..=last).filter(|&i| useful(i)).map(|i| self.levels[i].clone()).collect();
        Picture { levels, partial: true, ..self.clone() }
    }

    /// Whether showing it fitted into `fit` could do with less than is here.
    pub fn too_much_for(&self, fit: (u32, u32)) -> bool {
        let shown = fitted_size(self.size, fit).0;
        level_size(&self.levels[0]).0 > shown
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Whether parts of it may be see-through.
    pub fn has_alpha(&self) -> bool {
        self.color.has_alpha()
    }

    /// What it takes in memory.
    pub fn bytes(&self) -> usize {
        self.levels.iter().map(|l| l.as_bytes(0).map_or(0, <[u8]>::len)).sum()
    }

    /// The pixels as shown, read back from the full-size texture into the
    /// image's own layout in one parallel pass. For copying and printing.
    pub fn image(&self) -> DynamicImage {
        let level = &self.levels[0];
        let (w, h) = level_size(level);
        from_bgra(level.as_bytes(0).expect("a texture has one frame"), w, h, self.color)
    }

    /// Whether two pictures are the same pixels: one is a clone of the other,
    /// or [trimmed](Picture::trimmed) from it (which keeps the smallest texture).
    pub fn same(&self, other: &Picture) -> bool {
        Arc::ptr_eq(self.levels.last().expect("a level"), other.levels.last().expect("a level"))
    }

    /// The picture turned or flipped. The display textures are turned as they
    /// are (an exact operation) instead of being built again.
    pub fn posed(&self, pose: Pose) -> Picture {
        if pose == Pose::UPRIGHT {
            return self.clone();
        }
        let turn = |level: &Arc<RenderImage>| {
            let (w, h) = level_size(level);
            let bytes = level.as_bytes(0).expect("a texture has one frame");
            let raw = pose_samples::<_, 4>(bytes, w as usize, h as usize, pose);
            let (w, h) = pose.size((w, h));
            to_texture(RgbaImage::from_raw(w, h, raw).expect("a turn keeps the size"))
        };
        // One after the other: each is split across all cores by itself.
        Picture { levels: self.levels.iter().map(turn).collect(), size: pose.size(self.size), ..self.clone() }
    }

    /// The same for a whole picture no longer needed as it was. Of a large one
    /// every copy counts: the smaller textures go first and are made again, and
    /// the full-size one goes as soon as it is turned.
    pub fn turned_over(mut self, pose: Pose) -> Picture {
        if self.partial || pose == Pose::UPRIGHT {
            return self.posed(pose);
        }
        self.levels.truncate(1);
        let level = self.levels.remove(0);
        let (w, h) = level_size(&level);
        let raw =
            pose_samples::<_, 4>(level.as_bytes(0).expect("a texture has one frame"), w as usize, h as usize, pose);
        drop(level);
        let (w, h) = pose.size((w, h));
        Self::from_bgra(RgbaImage::from_raw(w, h, raw).expect("a turn keeps the size"), self.color)
    }

    /// The part of a whole picture inside the rectangle.
    fn cropped(&self, x: u32, y: u32, w: u32, h: u32) -> Picture {
        debug_assert!(!self.partial, "a picture is decoded in full before it is cropped");
        let level = &self.levels[0];
        let stride = level_size(level).0 as usize * 4;
        let bytes = level.as_bytes(0).expect("a texture has one frame");
        let mut raw = vec![0u8; w as usize * h as usize * 4];
        raw.par_chunks_mut(w as usize * 4).enumerate().for_each(|(row, dst)| {
            dst.copy_from_slice(&bytes[(y as usize + row) * stride + x as usize * 4..][..dst.len()]);
        });
        Self::from_bgra(RgbaImage::from_raw(w, h, raw).expect("buffer matches its size"), self.color)
    }

    /// The picture with `edits` made to it. A crop needs a whole picture.
    pub fn edited(&self, edits: &[Edit]) -> Picture {
        moves(Pose::UPRIGHT, edits).into_iter().fold(self.clone(), |picture, step| match step {
            Move::Pose(pose) => picture.posed(pose),
            Move::Crop { x, y, w, h } => picture.cropped(x, y, w, h),
        })
    }

    /// The smallest texture still at least `device_width` pixels wide, the
    /// largest there is when none is.
    pub fn level_for(&self, device_width: f32) -> &Arc<RenderImage> {
        self.levels.iter().rev().find(|level| level.size(0).width.0 as f32 >= device_width).unwrap_or(&self.levels[0])
    }
}

/// How wide an image of `size` is when it is fitted into `fit`.
pub fn shown_width(size: (u32, u32), fit: (u32, u32)) -> f32 {
    (fit.0 as f32).min(fit.1 as f32 * size.0 as f32 / size.1.max(1) as f32)
}

/// The device pixels an image of `size` covers when it is fitted into `fit`,
/// which never enlarges it.
fn fitted_size(size: (u32, u32), fit: (u32, u32)) -> (u32, u32) {
    let w = shown_width(size, fit).min(size.0 as f32);
    let h = w * size.1 as f32 / size.0.max(1) as f32;
    // A hair over a whole number is only rounding.
    let whole = |side: f32| ((side - 0.01).ceil() as u32).max(1);
    (whole(w), whole(h))
}

pub fn level_size(level: &RenderImage) -> (u32, u32) {
    let size = level.size(0);
    (size.width.0 as u32, size.height.0 as u32)
}

/// Display textures: the image, then halves of it.
///
/// Every step works on BGRA, the order GPUI uploads, so no level needs a
/// channel swap of its own, and every step is split across cores by rows.
fn build_levels(bgra: RgbaImage, opaque: bool) -> Vec<Arc<RenderImage>> {
    let mut levels = Vec::new();
    let mut current = bgra;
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
pub fn to_bgra(image: &DynamicImage) -> RgbaImage {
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

/// The inverse of [`to_bgra`], exact for the 8-bit layouts; deeper ones come back
/// as 8-bit RGB or RGBA.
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
        ColorType::Rgb8 => {
            ImageBuffer::from_raw(w, h, convert(bgra, w, 3, |s, d| d.copy_from_slice(&[s[2], s[1], s[0]])))
                .map(DynamicImage::ImageRgb8)
        }
        ColorType::L8 => {
            ImageBuffer::from_raw(w, h, convert(bgra, w, 1, |s, d| d[0] = s[0])).map(DynamicImage::ImageLuma8)
        }
        ColorType::La8 => ImageBuffer::from_raw(w, h, convert(bgra, w, 2, |s, d| d.copy_from_slice(&[s[0], s[3]])))
            .map(DynamicImage::ImageLumaA8),
        other if !other.has_alpha() => return from_bgra(bgra, w, h, ColorType::Rgb8),
        _ => ImageBuffer::from_raw(w, h, convert(bgra, w, 4, |s, d| d.copy_from_slice(&[s[2], s[1], s[0], s[3]])))
            .map(DynamicImage::ImageRgba8),
    };
    built.expect("buffer matches its size")
}

/// Half size, each pixel the alpha-weighted mean of a 2x2 block. Works on any
/// 4-channel order with alpha last. `opaque` skips the weighting, which gives
/// the same result when every alpha is 255.
pub fn halve(src: &RgbaImage, opaque: bool) -> RgbaImage {
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let (w, h) = ((sw / 2).max(1), (sh / 2).max(1));
    let pixels = src.as_raw().as_chunks::<4>().0;
    let mut out = vec![0u8; w * h * 4];
    out.par_chunks_mut(w * 4).enumerate().for_each(|(y, dst)| {
        let dst = dst.as_chunks_mut::<4>().0;
        let top = &pixels[(y * 2).min(sh - 1) * sw..][..sw];
        let bottom = &pixels[(y * 2 + 1).min(sh - 1) * sw..][..sw];
        if opaque && sw > 1 {
            // Two channels at a time in one 32-bit number, with room for the sums.
            const PAIR: u32 = 0x00ff_00ff;
            for ((d, t), b) in dst.iter_mut().zip(top.as_chunks::<2>().0).zip(bottom.as_chunks::<2>().0) {
                let block = [t[0], t[1], b[0], b[1]].map(u32::from_le_bytes);
                let low: u32 = block.iter().map(|p| p & PAIR).sum();
                let high: u32 = block.iter().map(|p| (p >> 8) & PAIR).sum();
                *d = ((low >> 2) & PAIR | ((high >> 2) & PAIR) << 8).to_le_bytes();
            }
            return;
        }
        for (x, d) in dst.iter_mut().enumerate() {
            let (x0, x1) = ((x * 2).min(sw - 1), (x * 2 + 1).min(sw - 1));
            let block = [top[x0], top[x1], bottom[x0], bottom[x1]];
            let a: u32 = block.iter().map(|p| p[3] as u32).sum();
            if a == 0 {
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

/// The pixels at another, smaller size, each the mean of the ones it covers
/// weighted by a Catmull-Rom curve, which keeps edges crisp. 4 channels with
/// alpha last; `opaque` when every alpha is 255.
fn resize(src: &[u8], (sw, sh): (u32, u32), (w, h): (u32, u32), opaque: bool) -> RgbaImage {
    /// For each new pixel along a side: the first old one it takes from, and the
    /// weight of that one and those after it.
    fn weights(from: u32, to: u32) -> Vec<(usize, Vec<f32>)> {
        let scale = from as f32 / to as f32;
        let wide = scale.max(1.);
        let curve = |x: f32| match x.abs() {
            x if x < 1. => (1.5 * x - 2.5) * x * x + 1.,
            x if x < 2. => ((-0.5 * x + 2.5) * x - 4.) * x + 2.,
            _ => 0.,
        };
        let one = |i: u32| {
            let center = (i as f32 + 0.5) * scale - 0.5;
            let first = (center - 2. * wide).ceil().max(0.) as usize;
            let last = ((center + 2. * wide).floor() as usize).min(from as usize - 1);
            let mut weights: Vec<f32> = (first..=last).map(|at| curve((at as f32 - center) / wide)).collect();
            let sum: f32 = weights.iter().sum();
            weights.iter_mut().for_each(|w| *w /= sum);
            (first, weights)
        };
        (0..to).map(one).collect()
    }
    let (across, down) = (weights(sw, w), weights(sh, h));
    let stride = sw as usize * 4;
    let mut out = vec![0u8; w as usize * h as usize * 4];
    out.par_chunks_mut(w as usize * 4).zip(&down).for_each_init(
        || vec![0f32; stride],
        |row, (dst, (first, weights))| {
            row.fill(0.);
            for (src, weight) in src[first * stride..].chunks_exact(stride).zip(weights) {
                if opaque {
                    row.iter_mut().zip(src).for_each(|(sum, s)| *sum += *s as f32 * weight);
                } else {
                    // A see-through pixel's color counts for less.
                    for (sum, s) in row.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                        let alpha = s[3] as f32 * weight;
                        (0..3).for_each(|c| sum[c] += s[c] as f32 * alpha / 255.);
                        sum[3] += alpha;
                    }
                }
            }
            for (dst, (first, weights)) in dst.as_chunks_mut::<4>().0.iter_mut().zip(&across) {
                let mut sum = [0f32; 4];
                for (pixel, weight) in row.as_chunks::<4>().0[*first..].iter().zip(weights) {
                    sum.iter_mut().zip(pixel).for_each(|(sum, s)| *sum += s * weight);
                }
                if !opaque && sum[3] > 0. {
                    let alpha = 255. / sum[3];
                    sum[..3].iter_mut().for_each(|s| *s *= alpha);
                }
                // `as` keeps what is out of range at 0 and 255.
                *dst = sum.map(|s| (s + 0.5) as u8);
            }
        },
    );
    RgbaImage::from_raw(w, h, out).expect("buffer matches its size")
}

/// GPUI textures are BGRA with straight alpha; `bgra` already is.
pub fn to_texture(bgra: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new([image::Frame::new(bgra)]))
}

/// Images in the same folder as `path`, in natural order ("2.png" before
/// "10.png"), and `path` itself whatever it is called, as long as it is there.
pub fn siblings(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else { return vec![path.to_path_buf()] };
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![path.to_path_buf()] };
    let mut files: Vec<(String, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .map(|e| (e.path(), e.file_type()))
        // Only a link has to be followed to know what it is.
        .filter(|(p, kind)| {
            is_image(p) && kind.as_ref().is_ok_and(|kind| kind.is_file() || (kind.is_symlink() && p.is_file()))
        })
        .map(|(p, _)| (name_key(&p), p))
        .collect();
    if !files.iter().any(|(_, p)| p == path) && path.is_file() {
        files.push((name_key(path), path.to_path_buf()));
    }
    files.sort_by(|(a, _), (b, _)| natural_cmp(a, b));
    files.into_iter().map(|(_, p)| p).collect()
}

/// Sorts files by name the way [`siblings`] does.
pub fn sort_by_name(files: &mut [PathBuf]) {
    files.sort_by(|a, b| natural_cmp(&name_key(a), &name_key(b)).then_with(|| a.cmp(b)));
}

/// Where in the sorted `files` a file called `path` would go.
pub fn place_of(files: &[PathBuf], path: &Path) -> usize {
    let key = name_key(path);
    files.partition_point(|p| natural_cmp(&name_key(p), &key) == Ordering::Less)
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
    fn byte_sizes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2_516_582), "2.4 MB");
    }

    fn picture_of(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgba8(RgbaImage::from_fn(w, h, |x, y| Rgba([x as u8, y as u8, (x ^ y) as u8, 255])))
    }

    const TURNS: [Turn; 4] = [Turn::Right, Turn::Left, Turn::FlipH, Turn::FlipV];

    #[test]
    fn edits_change_size() {
        let image = picture_of(40, 30);
        let size = |edits: &[Edit]| {
            let image = replay(image.clone(), Pose::UPRIGHT, edits);
            (image.width(), image.height())
        };
        assert_eq!(size(&[Edit::Turn(Turn::Right)]), (30, 40));
        assert_eq!(size(&[Edit::Turn(Turn::FlipV)]), (40, 30));
        assert_eq!(size(&[Edit::Crop { x: 5, y: 5, w: 10, h: 20 }]), (10, 20));
        assert_eq!(size(&[Edit::Turn(Turn::Right), Edit::Crop { x: 0, y: 0, w: 30, h: 10 }]), (30, 10));
    }

    #[test]
    fn turns_match_image_crate() {
        let rgb = DynamicImage::ImageRgb8(image::RgbImage::from_fn(75, 67, |x, y| image::Rgb([x as u8, y as u8, 7])));
        let deep = DynamicImage::ImageLumaA16(image::ImageBuffer::from_fn(33, 70, |x, y| {
            image::LumaA([x as u16 * 999, y as u16])
        }));
        for image in [rgb, deep] {
            assert_eq!(pose_image(&image, Turn::Right.into()), image.rotate90());
            assert_eq!(pose_image(&image, Turn::Left.into()), image.rotate270());
            assert_eq!(pose_image(&image, Turn::FlipH.into()), image.fliph());
            assert_eq!(pose_image(&image, Turn::FlipV.into()), image.flipv());
        }
    }

    #[test]
    fn many_turns_are_one_move() {
        let image = picture_of(37, 50);
        for (a, b, c) in
            TURNS.iter().flat_map(|a| TURNS.iter().flat_map(move |b| TURNS.iter().map(move |c| (*a, *b, *c))))
        {
            let one_by_one = [a, b, c].iter().fold(image.clone(), |image, turn| pose_image(&image, (*turn).into()));
            let pose = Pose::of([a, b, c]);
            assert_eq!(pose_image(&image, pose), one_by_one, "{a:?} {b:?} {c:?}");
            assert_eq!(pose.size((37, 50)), (one_by_one.width(), one_by_one.height()));
            assert_eq!(Pose::of([a, a.inverse()]), Pose::UPRIGHT);
        }
        use image::metadata::Orientation::*;
        for orientation in
            [NoTransforms, Rotate90, Rotate180, Rotate270, FlipHorizontal, FlipVertical, Rotate90FlipH, Rotate270FlipH]
        {
            let mut upright = image.clone();
            upright.apply_orientation(orientation);
            assert_eq!(pose_image(&image, orientation.into()), upright, "{orientation:?}");
        }
    }

    #[test]
    fn from_one_state_of_the_edits_to_another() {
        let (right, left, flip) = (Edit::Turn(Turn::Right), Edit::Turn(Turn::Left), Edit::Turn(Turn::FlipH));
        let crop = Edit::Crop { x: 1, y: 2, w: 3, h: 4 };
        assert_eq!(turns_between(&[], &[right, flip]), Some(vec![Turn::Right, Turn::FlipH]));
        assert_eq!(turns_between(&[crop, right], &[crop]), Some(vec![Turn::Left]));
        assert_eq!(turns_between(&[right, flip], &[right, left]), Some(vec![Turn::FlipH, Turn::Left]));
        assert_eq!(turns_between(&[right, crop], &[right]), None);
        assert_eq!(turns_between(&[right], &[right, crop]), None);
        // Edits that cancel out leave nothing to do.
        assert!(moves(Pose::UPRIGHT, &[right, left, flip, flip]).is_empty());
        assert_eq!(moves(Turn::Left.into(), &[right, crop, flip]).len(), 2);
    }

    #[test]
    fn levels_halve_and_swap_channels() {
        let picture = Picture::new(&DynamicImage::ImageRgba8(RgbaImage::from_pixel(400, 200, Rgba([10, 20, 30, 255]))));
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
        // Odd sizes leave the last row and column out.
        assert_eq!(halve(&src, true).dimensions(), (3, 2));
        let thin = RgbaImage::from_fn(1, 9, |_, y| Rgba([(y * 20) as u8, 0, 0, 255]));
        assert_eq!(halve(&thin, true), halve(&thin, false));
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
    fn pixels_read_back_from_the_texture() {
        let rgba = picture_of(9, 5);
        let images = [
            DynamicImage::ImageRgb8(rgba.to_rgb8()),
            DynamicImage::ImageLuma8(rgba.to_luma8()),
            DynamicImage::ImageLumaA8(rgba.to_luma_alpha8()),
            rgba,
        ];
        for image in images {
            assert_eq!(Picture::new(&image).image(), image);
        }
        // Deeper ones as what a screen shows of them.
        let deep = DynamicImage::ImageRgb16(image::ImageBuffer::from_pixel(3, 2, image::Rgb([0xffffu16, 0, 0x8080])));
        assert_eq!(Picture::new(&deep).image(), DynamicImage::ImageRgb8(deep.to_rgb8()));
    }

    #[test]
    fn an_edited_picture_matches_a_rebuilt_one() {
        let image = picture_of(400, 200);
        let picture = Picture::new(&image);
        let crop = Edit::Crop { x: 10, y: 20, w: 120, h: 300 };
        for edits in [
            vec![Edit::Turn(Turn::Right)],
            vec![Edit::Turn(Turn::FlipV)],
            vec![Edit::Turn(Turn::Left), crop, Edit::Turn(Turn::FlipH)],
        ] {
            let (edited, rebuilt) =
                (picture.edited(&edits), Picture::new(&replay(image.clone(), Pose::UPRIGHT, &edits)));
            assert_eq!(edited.image(), rebuilt.image());
            assert_eq!((edited.size(), edited.levels.len()), (rebuilt.size(), rebuilt.levels.len()));
            assert!(edited.levels.iter().zip(&rebuilt.levels).all(|(a, b)| a.size(0) == b.size(0)));
        }
        for turn in TURNS {
            let (kept, over) = (picture.posed(turn.into()), picture.clone().turned_over(turn.into()));
            assert_eq!((kept.image(), kept.size()), (over.image(), over.size()));
            assert!(kept.levels.iter().zip(&over.levels).all(|(a, b)| a.size(0) == b.size(0)) && !over.partial);
        }
        // Even sides halve the same turned or not.
        let (turned, rebuilt) = (picture.posed(Turn::FlipH.into()), Picture::new(&image.fliph()));
        assert!(turned.levels.iter().zip(&rebuilt.levels).all(|(a, b)| a.as_bytes(0) == b.as_bytes(0)));
    }

    #[test]
    fn trimming_keeps_what_fitting_on_screen_needs() {
        let picture = Picture::new(&picture_of(400, 200));
        // Fitted into 150×1000 it shows 150 wide: the 200 px level and below stay.
        let trimmed = picture.trimmed((150, 1000));
        let widths = |p: &Picture| p.levels.iter().map(|l| l.size(0).width.0).collect::<Vec<_>>();
        assert_eq!(widths(&trimmed), [200, 100]);
        assert!(trimmed.partial && trimmed.same(&picture));
        assert_eq!(trimmed.size(), (400, 200));
        // Turned from those alone, it still knows its size.
        let turned = trimmed.posed(Turn::Right.into());
        assert_eq!((turned.size(), widths(&turned)), ((200, 400), vec![100, 50]));
        // A window as large as the image keeps it whole.
        let whole = picture.trimmed((1000, 1000));
        assert!(!whole.partial);
        assert_eq!(widths(&whole), [400, 200, 100]);
    }

    #[test]
    fn a_fitted_picture_is_exactly_as_large_as_it_shows() {
        let picture = Picture::new(&picture_of(400, 200));
        let widths = |p: &Picture| p.levels.iter().map(|l| level_size(l).0).collect::<Vec<_>>();
        let fitted = picture.fitted((151, 1000));
        assert_eq!((widths(&fitted), fitted.partial), (vec![400, 200, 151, 100], false));
        // Half of 151 is 75.5: sides are rounded up, as they are painted.
        assert_eq!(level_size(fitted.level_for(150.6)), (151, 76));
        assert_eq!(fitted.image(), picture.image());
        // Not made twice, and never larger than the image.
        assert_eq!(widths(&fitted.fitted((151, 1000))), widths(&fitted));
        assert_eq!(widths(&picture.fitted((900, 900))), widths(&picture));
        let trimmed = fitted.trimmed((151, 1000));
        assert_eq!(widths(&trimmed), [151, 100]);
        assert!(trimmed.same(&picture) && fitted.too_much_for((151, 1000)) && !trimmed.too_much_for((151, 1000)));
        // One hardly smaller than what is shown goes too, but never the last.
        let trimmed = picture.fitted((210, 1000)).trimmed((210, 1000));
        assert_eq!(widths(&trimmed), [210, 100]);
    }

    #[test]
    fn resizing_keeps_colors_and_edges() {
        let plain = |px: [u8; 4]| RgbaImage::from_pixel(97, 61, image::Rgba(px));
        let same = |a: &RgbaImage, px: [u8; 4]| a.pixels().all(|p| p.0.iter().zip(px).all(|(a, b)| a.abs_diff(b) <= 1));
        assert!(same(&resize(&plain([10, 200, 90, 255]), (97, 61), (53, 34), true), [10, 200, 90, 255]));
        assert!(same(&resize(&plain([10, 200, 90, 40]), (97, 61), (53, 34), false), [10, 200, 90, 40]));
        // What is see-through leaves no fringe of its own color.
        let half = RgbaImage::from_fn(100, 10, |x, _| image::Rgba(if x < 50 { [255, 0, 0, 0] } else { [0, 0, 250, 255] }));
        let small = resize(&half, (100, 10), (30, 3), false);
        assert!(small.pixels().filter(|p| p[3] > 0).all(|p| p[0] == 0 && p[2] >= 249), "{small:?}");
        assert_eq!((small.get_pixel(5, 1)[3], small.get_pixel(25, 1)[3]), (0, 255));
    }

    #[test]
    fn a_folder_lists_its_images_in_order() {
        let dir = crate::save::tests::folder("list");
        for name in ["b10.JPG", "b9.png", "a.heic", "notes.txt", "odd.name"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::create_dir(dir.join("folder.png")).unwrap();
        let names = |from: &str| -> Vec<String> {
            siblings(&dir.join(from)).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect()
        };
        assert_eq!(names("b9.png"), ["a.heic", "b9.png", "b10.JPG"]);
        // Opened by hand it is listed whatever its name, but not once it is gone.
        assert_eq!(names("odd.name"), ["a.heic", "b9.png", "b10.JPG", "odd.name"]);
        assert_eq!(names("b1.png"), ["a.heic", "b9.png", "b10.JPG"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
