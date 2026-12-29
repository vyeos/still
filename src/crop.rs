//! Crop rectangle geometry. Rectangles are in image pixels unless a function
//! says otherwise; `bounds` is the image size.

use crate::document::Turn;

/// Smallest crop side, in image pixels.
const MIN_SIDE: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn full(bounds: (f32, f32)) -> Self {
        Self::new(0., 0., bounds.0, bounds.1)
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2., self.y + self.h / 2.)
    }

    /// Whole pixels inside `bounds`, at least one pixel each way: (x, y, w, h).
    pub fn pixels(&self, bounds: (u32, u32)) -> (u32, u32, u32, u32) {
        let x = (self.x.round().max(0.) as u32).min(bounds.0.saturating_sub(1));
        let y = (self.y.round().max(0.) as u32).min(bounds.1.saturating_sub(1));
        let right = (self.right().round().max(0.) as u32).clamp(x + 1, bounds.0.max(x + 1));
        let bottom = (self.bottom().round().max(0.) as u32).clamp(y + 1, bounds.1.max(y + 1));
        (x, y, right - x, bottom - y)
    }

    /// The same region after the image (of size `bounds`) is turned or flipped.
    pub fn turned(&self, turn: Turn, bounds: (f32, f32)) -> Self {
        match turn {
            Turn::Right => Self::new(bounds.1 - self.bottom(), self.x, self.h, self.w),
            Turn::Left => Self::new(self.y, bounds.0 - self.right(), self.h, self.w),
            Turn::FlipH => Self::new(bounds.0 - self.right(), self.y, self.w, self.h),
            Turn::FlipV => Self::new(self.x, bounds.1 - self.bottom(), self.w, self.h),
        }
    }

    /// Keeps the rectangle inside `bounds`, moving it before shrinking it.
    fn clamped(mut self, bounds: (f32, f32)) -> Self {
        self.w = self.w.clamp(MIN_SIDE.min(bounds.0), bounds.0);
        self.h = self.h.clamp(MIN_SIDE.min(bounds.1), bounds.1);
        self.x = self.x.clamp(0., bounds.0 - self.w);
        self.y = self.y.clamp(0., bounds.1 - self.h);
        self
    }
}

/// The part of the crop rectangle under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Move,
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aspect {
    Free,
    Original,
    Square,
    R4x3,
    R3x2,
    R16x9,
}

impl Aspect {
    pub const ALL: [Aspect; 6] = [Aspect::Free, Aspect::Original, Aspect::Square, Aspect::R4x3, Aspect::R3x2, Aspect::R16x9];

    /// Short name; `portrait` flips the fixed ratios (4:3 becomes 3:4).
    pub fn label(self, portrait: bool) -> &'static str {
        match (self, portrait) {
            (Aspect::Free, _) => "Free",
            (Aspect::Original, _) => "Original",
            (Aspect::Square, _) => "1:1",
            (Aspect::R4x3, false) => "4:3",
            (Aspect::R4x3, true) => "3:4",
            (Aspect::R3x2, false) => "3:2",
            (Aspect::R3x2, true) => "2:3",
            (Aspect::R16x9, false) => "16:9",
            (Aspect::R16x9, true) => "9:16",
        }
    }

    /// Width over height, or `None` for a free crop. `Original` uses the image's own
    /// proportions, and flips with `portrait` like the others.
    pub fn ratio(self, portrait: bool, bounds: (f32, f32)) -> Option<f32> {
        let landscape = match self {
            Aspect::Free => return None,
            Aspect::Square => return Some(1.),
            Aspect::Original => {
                let (w, h) = (bounds.0.max(1.), bounds.1.max(1.));
                return Some(if portrait { h / w } else { w / h });
            }
            Aspect::R4x3 => 4. / 3.,
            Aspect::R3x2 => 3. / 2.,
            Aspect::R16x9 => 16. / 9.,
        };
        Some(if portrait { 1. / landscape } else { landscape })
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|a| *a == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

/// Which part of `rect` is at `point`, all in screen pixels. Edges and corners
/// catch the pointer within `tolerance`; `None` means outside.
pub fn hit(rect: Rect, point: (f32, f32), tolerance: f32) -> Option<Handle> {
    let (px, py) = point;
    if px < rect.x - tolerance || px > rect.right() + tolerance || py < rect.y - tolerance || py > rect.bottom() + tolerance {
        return None;
    }
    let pick = |low: f32, high: f32, p: f32, a: Handle, b: Handle| {
        let (dl, dh) = ((p - low).abs(), (p - high).abs());
        match (dl <= tolerance, dh <= tolerance) {
            (true, true) => Some(if dl <= dh { a } else { b }),
            (true, false) => Some(a),
            (false, true) => Some(b),
            _ => None,
        }
    };
    let horizontal = pick(rect.x, rect.right(), px, Handle::W, Handle::E);
    let vertical = pick(rect.y, rect.bottom(), py, Handle::N, Handle::S);
    Some(match (horizontal, vertical) {
        (Some(Handle::W), Some(Handle::N)) => Handle::NW,
        (Some(Handle::E), Some(Handle::N)) => Handle::NE,
        (Some(Handle::W), Some(Handle::S)) => Handle::SW,
        (Some(Handle::E), Some(Handle::S)) => Handle::SE,
        (Some(h), None) => h,
        (None, Some(v)) => v,
        _ => {
            if px > rect.x && px < rect.right() && py > rect.y && py < rect.bottom() {
                Handle::Move
            } else {
                return None;
            }
        }
    })
}

/// A rectangle with one corner fixed at `anchor` and the other following `to`,
/// held to `ratio` (width over height) when there is one.
pub fn from_corners(anchor: (f32, f32), to: (f32, f32), ratio: Option<f32>, bounds: (f32, f32)) -> Rect {
    let (ax, ay) = (anchor.0.clamp(0., bounds.0), anchor.1.clamp(0., bounds.1));
    let (tx, ty) = (to.0.clamp(0., bounds.0), to.1.clamp(0., bounds.1));
    let right = tx >= ax;
    let down = ty >= ay;
    let max_w = if right { bounds.0 - ax } else { ax };
    let max_h = if down { bounds.1 - ay } else { ay };
    let (mut w, mut h) = ((tx - ax).abs(), (ty - ay).abs());
    match ratio {
        Some(r) => {
            // Follow whichever side the pointer pulls further, then fit the image.
            if w < h * r {
                w = h * r;
            } else {
                h = w / r;
            }
            if w > max_w {
                w = max_w;
                h = w / r;
            }
            if h > max_h {
                h = max_h;
                w = h * r;
            }
        }
        None => {
            w = w.min(max_w);
            h = h.min(max_h);
        }
    }
    let x = if right { ax } else { ax - w };
    let y = if down { ay } else { ay - h };
    Rect::new(x, y, w, h).clamped(bounds)
}

/// `start` after dragging `handle` by `delta` image pixels.
pub fn drag(start: Rect, handle: Handle, delta: (f32, f32), ratio: Option<f32>, bounds: (f32, f32)) -> Rect {
    let (dx, dy) = delta;
    match handle {
        Handle::Move => Rect::new(start.x + dx, start.y + dy, start.w, start.h).clamped(bounds),
        Handle::NW => from_corners((start.right(), start.bottom()), (start.x + dx, start.y + dy), ratio, bounds),
        Handle::NE => from_corners((start.x, start.bottom()), (start.right() + dx, start.y + dy), ratio, bounds),
        Handle::SW => from_corners((start.right(), start.y), (start.x + dx, start.bottom() + dy), ratio, bounds),
        Handle::SE => from_corners((start.x, start.y), (start.right() + dx, start.bottom() + dy), ratio, bounds),
        Handle::E | Handle::W => {
            let (anchor, edge) = if handle == Handle::E { (start.x, start.right()) } else { (start.right(), start.x) };
            let to = (edge + dx).clamp(0., bounds.0);
            let grows_right = to >= anchor;
            let mut w = (to - anchor).abs().min(if grows_right { bounds.0 - anchor } else { anchor });
            let (y, h) = match ratio {
                None => (start.y, start.h),
                Some(r) => {
                    // Keep the vertical center; shrink both sides if the height won't fit.
                    let cy = start.center().1;
                    let mut h = w / r;
                    let max_h = 2. * cy.min(bounds.1 - cy);
                    if h > max_h {
                        h = max_h;
                        w = h * r;
                    }
                    (cy - h / 2., h)
                }
            };
            Rect::new(if grows_right { anchor } else { anchor - w }, y, w, h).clamped(bounds)
        }
        Handle::N | Handle::S => {
            let (anchor, edge) = if handle == Handle::S { (start.y, start.bottom()) } else { (start.bottom(), start.y) };
            let to = (edge + dy).clamp(0., bounds.1);
            let grows_down = to >= anchor;
            let mut h = (to - anchor).abs().min(if grows_down { bounds.1 - anchor } else { anchor });
            let (x, w) = match ratio {
                None => (start.x, start.w),
                Some(r) => {
                    let cx = start.center().0;
                    let mut w = h * r;
                    let max_w = 2. * cx.min(bounds.0 - cx);
                    if w > max_w {
                        w = max_w;
                        h = w / r;
                    }
                    (cx - w / 2., w)
                }
            };
            Rect::new(x, if grows_down { anchor } else { anchor - h }, w, h).clamped(bounds)
        }
    }
}

/// The largest rectangle with `ratio` that fits the image, centered as close to
/// `around`'s center as the image allows.
pub fn fit(ratio: f32, around: Rect, bounds: (f32, f32)) -> Rect {
    let w = bounds.0.min(bounds.1 * ratio);
    let h = w / ratio;
    let (cx, cy) = around.center();
    Rect::new(cx - w / 2., cy - h / 2., w, h).clamped(bounds)
}

/// The most a crop can be wide (or high) with `ratio`.
pub fn longest(width: bool, ratio: Option<f32>, bounds: (f32, f32)) -> f32 {
    match (width, ratio) {
        (true, None) => bounds.0,
        (false, None) => bounds.1,
        (true, Some(r)) => bounds.0.min((bounds.1 * r).round()),
        (false, Some(r)) => bounds.1.min((bounds.0 / r).round()),
    }
}

/// `rect` made exactly `side` wide (or high), about its own center as close as
/// the image allows. The other side stays, or follows `ratio`. All of it is in
/// whole pixels, so that what was typed is what is cut.
pub fn sized(rect: Rect, width: bool, side: f32, ratio: Option<f32>, bounds: (f32, f32)) -> Rect {
    let side = side.round().clamp(1., longest(width, ratio, bounds).max(1.));
    let (w, h) = match (width, ratio) {
        (true, None) => (side, rect.h.round()),
        (false, None) => (rect.w.round(), side),
        (true, Some(r)) => (side, (side / r).round()),
        (false, Some(r)) => ((side * r).round(), side),
    };
    let (w, h) = (w.clamp(1., bounds.0.max(1.)), h.clamp(1., bounds.1.max(1.)));
    let (cx, cy) = rect.center();
    Rect::new((cx - w / 2.).round(), (cy - h / 2.).round(), w, h).clamped(bounds)
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: (f32, f32) = (400., 300.);

    fn close(a: Rect, b: Rect) -> bool {
        [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)].iter().all(|(p, q)| (p - q).abs() < 0.01)
    }

    #[test]
    fn hit_finds_corners_edges_and_inside() {
        let r = Rect::new(100., 100., 200., 100.);
        assert_eq!(hit(r, (101., 99.), 8.), Some(Handle::NW));
        assert_eq!(hit(r, (298., 203.), 8.), Some(Handle::SE));
        assert_eq!(hit(r, (200., 104.), 8.), Some(Handle::N));
        assert_eq!(hit(r, (305., 150.), 8.), Some(Handle::E));
        assert_eq!(hit(r, (200., 150.), 8.), Some(Handle::Move));
        assert_eq!(hit(r, (20., 20.), 8.), None);
    }

    #[test]
    fn free_corner_drag_stays_in_bounds() {
        let start = Rect::full(B);
        let r = drag(start, Handle::SE, (-100., -50.), None, B);
        assert!(close(r, Rect::new(0., 0., 300., 250.)));
        // Dragging past the image edge stops at the edge.
        let r = drag(r, Handle::SE, (500., 500.), None, B);
        assert!(close(r, Rect::full(B)));
    }

    #[test]
    fn corner_drag_keeps_ratio() {
        let start = Rect::new(0., 0., 200., 200.);
        let r = drag(start, Handle::SE, (100., 10.), Some(1.), B);
        assert!((r.w - r.h).abs() < 0.01);
        assert!(r.bottom() <= B.1 + 0.01 && r.right() <= B.0 + 0.01);
        let r = drag(start, Handle::SE, (0., 0.), Some(16. / 9.), B);
        assert!((r.w / r.h - 16. / 9.).abs() < 0.01);
    }

    #[test]
    fn corner_drag_can_flip_over_the_anchor() {
        let start = Rect::new(100., 100., 50., 50.);
        let r = drag(start, Handle::SE, (-80., -80.), None, B);
        assert!(close(r, Rect::new(70., 70., 30., 30.)));
    }

    #[test]
    fn edge_drag_with_ratio_stays_centered() {
        let start = Rect::new(100., 100., 100., 100.);
        let r = drag(start, Handle::E, (50., 0.), Some(1.), B);
        assert!(close(r, Rect::new(100., 75., 150., 150.)));
    }

    #[test]
    fn move_is_clamped() {
        let start = Rect::new(100., 100., 100., 100.);
        let r = drag(start, Handle::Move, (1000., -1000.), None, B);
        assert!(close(r, Rect::new(300., 0., 100., 100.)));
    }

    #[test]
    fn fit_is_largest_with_ratio() {
        let r = fit(1., Rect::full(B), B);
        assert!(close(r, Rect::new(50., 0., 300., 300.)));
        let r = fit(16. / 9., Rect::full(B), B);
        assert!(close(r, Rect::new(0., 37.5, 400., 225.)));
    }

    #[test]
    fn a_typed_size_is_exact() {
        let size = |rect: Rect| {
            let (_, _, w, h) = rect.pixels((400, 300));
            (w, h)
        };
        let start = Rect::new(33.3, 20.7, 101.4, 57.2);
        assert_eq!(size(sized(start, true, 211., None, B)), (211, 57));
        assert_eq!(size(sized(start, false, 99., None, B)), (101, 99));
        for side in [1., 7., 160., 333., 9999.] {
            let (w, h) = size(sized(start, true, side, Some(16. / 9.), B));
            assert_eq!(w, side.min(400.) as u32);
            assert_eq!(h, (w as f32 * 9. / 16.).round().max(1.) as u32);
        }
        // The ratio stops it before the image's own width does.
        assert_eq!(size(sized(start, true, 9999., Some(1.), B)), (300, 300));
        // About its center, moved only where the edge is in the way.
        let r = sized(Rect::new(300., 100., 100., 100.), true, 200., None, B);
        assert!(close(r, Rect::new(200., 100., 200., 100.)));
    }

    #[test]
    fn rotation_round_trips() {
        let r = Rect::new(10., 20., 30., 40.);
        let right = r.turned(Turn::Right, B);
        assert!(close(right, Rect::new(240., 10., 40., 30.)));
        assert!(close(right.turned(Turn::Left, (B.1, B.0)), r));
    }

    #[test]
    fn flips_mirror_the_rectangle() {
        let r = Rect::new(10., 20., 30., 40.);
        assert!(close(r.turned(Turn::FlipH, B), Rect::new(360., 20., 30., 40.)));
        assert!(close(r.turned(Turn::FlipV, B), Rect::new(10., 240., 30., 40.)));
        assert!(close(r.turned(Turn::FlipH, B).turned(Turn::FlipH, B), r));
    }

    #[test]
    fn pixels_round_and_clamp() {
        assert_eq!(Rect::new(-2., 0.4, 500., 10.6).pixels((400, 300)), (0, 0, 400, 11));
        assert_eq!(Rect::new(399.9, 299.9, 0.01, 0.01).pixels((400, 300)), (399, 299, 1, 1));
    }

    #[test]
    fn aspect_ratios() {
        assert_eq!(Aspect::R4x3.ratio(true, B), Some(0.75));
        assert_eq!(Aspect::Original.ratio(false, B), Some(4. / 3.));
        assert_eq!(Aspect::Free.ratio(false, B), None);
        assert_eq!(Aspect::R16x9.next(), Aspect::Free);
    }
}
