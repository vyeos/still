//! Painting an image from its display textures.
//!
//! One texture is painted for most images. One larger than [`MAX_WHOLE`] would
//! hold the window up while it is copied to the graphics card, so of those only
//! the parts in view are, as tiles, a few a frame; until a tile is there, its
//! place shows the largest texture that may go up whole.
//!
//! Tiles must not show where they meet. GPUI puts the edges of what it paints on
//! whole pixels of the screen, which would shift each tile by a different part
//! of a pixel. So neighbouring tiles overlap, by a number of the image's pixels
//! that is (as good as) a whole number of the screen's: whatever part of a pixel
//! one is off by there, the other is too. What is beyond a tile's own place is
//! masked.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use gpui::*;
use image::RgbaImage;
use rayon::prelude::*;

use super::gpu_image::GpuImage;
use crate::document::{MAX_WHOLE, Picture, level_size, to_texture};

/// Side of a tile's own place, in pixels of the texture it is cut from.
const SIDE: u32 = 1000;
/// By how much neighbours overlap: at least, so smoothing never sees an edge,
/// and at most.
const OVERLAP: (u32, u32) = (4, 80);
/// How far from a whole number of the screen's pixels an overlap may be.
const OFF: f64 = 0.05;
/// Tiles made in one frame: about a millisecond each.
const A_FRAME: usize = 2;
/// Tiles kept when they are out of view, some 4 MB each on the graphics card.
const KEPT: usize = 16;

/// Tiles along one side of a texture.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    len: u32,
    /// Pixels of the screen for each of the texture.
    zoom: f64,
    overlap: u32,
}

/// The part of the texture a tile holds, along one side.
type Span = std::ops::Range<u32>;

impl Row {
    fn new(len: u32, zoom: f64) -> Row {
        let off = |n: &u32| ((*n as f64 * zoom - (*n as f64 * zoom).round()).abs() * 1e6) as u64;
        let overlap = (OVERLAP.0..=OVERLAP.1).step_by(2).min_by_key(off).unwrap_or(OVERLAP.0);
        Row { len, zoom, overlap }
    }

    /// How many tiles there are. What is left over goes to the last one.
    fn tiles(&self) -> u32 {
        ((self.len + SIDE / 2) / SIDE).max(1)
    }

    /// Where a tile's own place starts (and the one before it ends).
    fn edge(&self, tile: u32) -> u32 {
        if tile >= self.tiles() { self.len } else { tile * SIDE }
    }

    fn span(&self, tile: u32) -> Span {
        let from = if tile == 0 { 0 } else { self.edge(tile) - self.overlap / 2 };
        let to = if tile + 1 == self.tiles() { self.len } else { self.edge(tile + 1) + self.overlap / 2 };
        from..to
    }

    fn on_screen(&self, at: u32) -> f64 {
        (at as f64 * self.zoom).round()
    }

    /// Where a span made for `overlap` is on the screen, in whole pixels. Its
    /// end is measured from where the next tile starts.
    fn place(&self, span: &Span, overlap: u32) -> (f64, f64) {
        let next = span.end - overlap.min(span.end);
        let to = if span.end == self.len {
            self.on_screen(self.len)
        } else {
            self.on_screen(next) + self.on_screen(overlap)
        };
        (self.on_screen(span.start), to)
    }

    /// Whether tiles with that overlap still meet at this zoom.
    fn fits(&self, overlap: u32) -> bool {
        let shown = overlap as f64 * self.zoom;
        overlap == self.overlap || (shown - shown.round()).abs() < OFF
    }
}

struct Tile {
    x: Span,
    y: Span,
    overlap: (u32, u32),
    texture: GpuImage,
}

/// The tiles of the image on screen.
#[derive(Default)]
pub struct Tiles {
    /// The texture they are cut from.
    of: Weak<RenderImage>,
    there: HashMap<(u32, u32), Tile>,
}

impl Tiles {
    /// Lets go of everything: another image, or one shown whole.
    pub fn clear(&mut self) {
        self.of = Weak::new();
        self.there.clear();
    }

    /// Paints `picture` into `rect` (logical pixels), as far as `visible` goes.
    /// While it is `moving` (zooming), no new tiles are made: the next frame
    /// would need others. Returns whether there are more to come.
    pub fn paint(
        &mut self,
        picture: &Picture,
        rect: Bounds<Pixels>,
        visible: Bounds<Pixels>,
        moving: bool,
        window: &mut Window,
    ) -> bool {
        let scale = window.scale_factor();
        let level = picture.level_for(f32::from(rect.size.width) * scale);
        let (w, h) = level_size(level);
        if w.max(h) <= MAX_WHOLE {
            self.clear();
            let rect = on_whole_pixels(rect, scale);
            let _ = window.paint_image(rect, rect, Corners::default(), level.clone(), 0, false);
            return false;
        }
        if !std::ptr::eq(self.of.as_ptr(), Arc::as_ptr(level)) {
            self.clear();
            self.of = Arc::downgrade(level);
        }
        let whole = |level: &&Arc<RenderImage>| level_size(level).0.max(level_size(level).1) <= MAX_WHOLE;
        let Some(base) = picture.levels.iter().find(whole) else { return false };

        // From here on in pixels of the screen, from the image's corner, which
        // sits on a whole one.
        let device = |v: Pixels| (f32::from(v) * scale) as f64;
        let origin = (device(rect.origin.x).round(), device(rect.origin.y).round());
        let zoom = (device(rect.size.width) / w as f64, device(rect.size.height) / h as f64);
        let logical = |x: f64, y: f64, right: f64, bottom: f64| {
            let at = |v: f64| px((v / scale as f64) as f32);
            Bounds::from_corners(
                point(at(origin.0 + x), at(origin.1 + y)),
                point(at(origin.0 + right), at(origin.1 + bottom)),
            )
        };
        let image = logical(0., 0., (w as f64 * zoom.0).round(), (h as f64 * zoom.1).round());
        let (row, column) = (Row::new(w, zoom.0), Row::new(h, zoom.1));
        // The tiles in view: from which to which, across and down.
        let seen = |from: f64, to: f64, row: &Row| {
            let tile = |at: f64| (at / row.zoom / SIDE as f64).clamp(0., (row.tiles() - 1) as f64) as u32;
            tile(from)..=tile(to)
        };
        let across = seen(device(visible.origin.x) - origin.0, device(visible.right()) - origin.0, &row);
        let down = seen(device(visible.origin.y) - origin.1, device(visible.bottom()) - origin.1, &column);

        // Neighbours have to agree on where they meet: with other overlaps, all
        // are made again. Until then they are shown as they are.
        let stale = |tile: &Tile| !row.fits(tile.overlap.0) || !column.fits(tile.overlap.1);
        let (mut made, mut missing) = (0, false);
        for cell in down.clone().flat_map(|y| across.clone().map(move |x| (x, y))) {
            if !moving && self.there.get(&cell).is_none_or(stale) {
                if made < A_FRAME {
                    made += 1;
                    let (x, y) = (row.span(cell.0), column.span(cell.1));
                    let texture = GpuImage::new(cut(level, x.clone(), y.clone()));
                    let tile = Tile { x, y, overlap: (row.overlap, column.overlap), texture };
                    self.there.insert(cell, tile);
                } else {
                    missing = true;
                }
            }
            let edge = |row: &Row, tile: u32| row.on_screen(row.edge(tile));
            let place =
                logical(edge(&row, cell.0), edge(&column, cell.1), edge(&row, cell.0 + 1), edge(&column, cell.1 + 1));
            window.with_content_mask(Some(ContentMask { bounds: place }), |window| {
                if let Some(Tile { x, y, overlap, texture }) = self.there.get_mut(&cell) {
                    let ((left, right), (top, bottom)) = (row.place(x, overlap.0), column.place(y, overlap.1));
                    if texture.paint(logical(left, top, right, bottom), window).is_ok() {
                        return;
                    }
                    // Cut again in the next frame.
                    self.there.remove(&cell);
                    missing = true;
                }
                let _ = window.paint_image(image, image, Corners::default(), base.clone(), 0, false);
            });
        }
        let in_view = |cell: &(u32, u32)| across.contains(&cell.0) && down.contains(&cell.1);
        let full = self.there.len() > KEPT;
        self.there.retain(|cell, tile| in_view(cell) || (!full && tile.texture.hold(window).is_ok()));
        missing
    }
}

/// `rect` with its size rounded up to whole pixels of the screen: exactly what a
/// texture made for it holds (see [`Picture::fitted`]), so each of its pixels is
/// one of the screen's. GPUI would round every edge by itself.
pub fn on_whole_pixels(rect: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    // A hair off a whole number is only rounding.
    let down = |v: Pixels| px((f32::from(v) * scale + 0.01).floor() / scale);
    let up = |v: Pixels| px((f32::from(v) * scale - 0.01).ceil() / scale);
    Bounds::new(rect.origin.map(down), rect.size.map(up))
}

/// A part of a texture as one of its own.
fn cut(level: &RenderImage, x: Span, y: Span) -> Arc<RenderImage> {
    let stride = level_size(level).0 as usize * 4;
    let bytes = level.as_bytes(0).expect("a texture has one frame");
    let (w, h) = (x.end - x.start, y.end - y.start);
    let mut out = vec![0u8; w as usize * h as usize * 4];
    out.par_chunks_mut(w as usize * 4).with_min_len(64).enumerate().for_each(|(row, dst)| {
        dst.copy_from_slice(&bytes[(y.start as usize + row) * stride + x.start as usize * 4..][..dst.len()]);
    });
    to_texture(RgbaImage::from_raw(w, h, out).expect("buffer matches its size"))
}

#[cfg(test)]
mod tests {
    use image::RgbaImage;

    use super::{OFF, OVERLAP, Row, SIDE, cut, level_size, to_texture};

    /// How far a tile's pixel `at` is from where it belongs on the screen.
    fn shift(row: &Row, tile: u32, at: u32) -> f64 {
        let span = row.span(tile);
        let (from, to) = row.place(&span, row.overlap);
        from + (at - span.start) as f64 / (span.end - span.start) as f64 * (to - from) - at as f64 * row.zoom
    }

    #[test]
    fn tiles_meet_at_any_zoom() {
        for len in [4_100, 9_504, 17_499] {
            let mut zoom = 0.5;
            while zoom < 32. {
                let row = Row::new(len, zoom);
                assert!(row.fits(row.overlap), "{row:?}");
                assert_eq!((row.span(0).start, row.span(row.tiles() - 1).end), (0, len));
                for tile in 1..row.tiles() {
                    let edge = row.edge(tile);
                    let (before, after) = (row.span(tile - 1), row.span(tile));
                    assert!(after.start + OVERLAP.0 / 2 <= edge && before.end >= edge + OVERLAP.0 / 2);
                    assert!((after.end - after.start) < 2 * SIDE);
                    // Neither is off by a pixel, and hardly at all from the other.
                    let (a, b) = (shift(&row, tile - 1, edge), shift(&row, tile, edge));
                    assert!(a.abs() < 0.6 && b.abs() < 0.6 && (a - b).abs() < 0.2, "{row:?} at {edge}: {a} and {b}");
                }
                zoom *= 1.00137;
            }
        }
    }

    #[test]
    fn at_actual_size_every_pixel_is_in_its_place() {
        for zoom in [1., 2., 4.] {
            let row = Row::new(5000, zoom);
            assert_eq!((row.tiles(), row.span(1)), (5, SIDE - 2..2 * SIDE + 2));
            assert!((0..5).all(|tile| shift(&row, tile, row.edge(tile)) == 0.));
        }
        assert!(!Row::new(5000, 0.99).fits(50) && Row::new(5000, 1. + OFF / 100.).fits(4));
    }

    #[test]
    fn a_tile_has_its_part_of_the_picture() {
        let level = to_texture(RgbaImage::from_fn(50, 40, |x, y| image::Rgba([x as u8, y as u8, 0, 255])));
        let tile = cut(&level, 7..20, 30..40);
        assert_eq!(level_size(&tile), (13, 10));
        assert_eq!(tile.as_bytes(0).unwrap()[(3 * 13 + 2) * 4..][..4], [9, 33, 0, 255]);
    }
}
