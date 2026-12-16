//! Where the image sits on the stage, and zooming around a point so the pixel
//! under the pointer stays put.
//!
//! Every zoom glides: [`Viewer::zoom_to`] sets where it ends, and each frame
//! until then shows the image a little closer ([`Glide`]). Zooming again on the
//! way moves the end, so a spun wheel or a held key is one continuous motion.

use std::time::{Duration, Instant};

use gpui::*;

use super::Viewer;
use super::crop_mode::CROP_INSET;

/// The zoom range, in device pixels per image pixel. An image that fits the
/// window at less than the minimum still zooms out to fit.
const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 32.;
/// Zoom per press of the zoom keys and buttons.
const STEP_ZOOM: f32 = 1.25;
/// Zoom per repeat of a held key: presses closer together than [`HELD`].
const HELD_ZOOM: f32 = 1.08;
const HELD: Duration = Duration::from_millis(100);

/// A glide covers about two thirds of what is left every `GLIDE_PACE`, and is
/// over (the rest is too small to see) after `GLIDE_FOR`.
const GLIDE_PACE: f32 = 0.05;
const GLIDE_FOR: Duration = Duration::from_millis(400);

/// How the image is shown: its zoom, and where its center is.
#[derive(Clone, Copy, Default)]
pub struct View {
    /// Device pixels per image pixel; `None` fits the image to the stage.
    pub zoom: Option<f32>,
    /// Offset of the image's center from the stage's, in logical pixels.
    pub pan: (f32, f32),
    /// On its way to another zoom: the pan is taken as it is, because the
    /// limits of the zooms passed through would make it jump.
    pub gliding: bool,
}

/// A zoom under way, from what was shown when it started to where it ends.
#[derive(Clone, Copy)]
pub struct Glide {
    from: (f32, (f32, f32)),
    /// `None` is fit, like [`View::zoom`].
    to: Option<f32>,
    to_pan: (f32, f32),
    started: Instant,
}

impl Glide {
    /// The zoom and pan `elapsed` into the glide; `to` is the zoom it ends at.
    /// Fast at first and easing out, in even steps of zoom ratio.
    fn at(&self, to: f32, elapsed: Duration) -> (f32, (f32, f32)) {
        let left = (-elapsed.as_secs_f32() / GLIDE_PACE).exp();
        let (from, pan) = self.from;
        let zoom = to * (from / to).powf(left);
        // Zooming around a point moves the center in step with the zoom, so
        // sharing the way out like this keeps that point still throughout.
        let share = if (from / to - 1.).abs() > 0.001 { (zoom - to) / (from - to) } else { left };
        let mix = |from: f32, to: f32| to + (from - to) * share;
        (zoom, (mix(pan.0, self.to_pan.0), mix(pan.1, self.to_pan.1)))
    }
}

/// One step in or out from `from`. A step that ends within half a step of
/// actual size or fit ends exactly there, so neither is ever skipped by a hair.
fn step_from(from: f32, fit: f32, step: f32) -> f32 {
    let to = from * step;
    let off = |stop: f32| (stop / to).ln().abs();
    [fit, 1.].into_iter().filter(|stop| off(*stop) < step.ln().abs() / 2.).min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap_or(to)
}

/// `to`, or fit when coming within a hair of it, so the view follows the window
/// again. Moving away from fit never catches, however slowly.
fn catch_fit(from: f32, to: f32, fit: f32) -> f32 {
    let off = |zoom: f32| (zoom / fit).ln().abs();
    if off(to) < 0.02 && off(to) < off(from) { fit } else { to }
}

/// Where the image sits on screen for a given stage and zoom.
#[derive(Clone, Copy)]
pub struct Layout {
    pub rect: Bounds<Pixels>,
    /// Device pixels per image pixel.
    pub zoom: f32,
    pub fit: f32,
    /// The pan, limited so the image always reaches the stage's center (but see
    /// [`View::gliding`]).
    pub pan: (f32, f32),
    /// Whether the image is larger than the stage and can be dragged.
    pub pannable: bool,
}

/// `inset` keeps a margin around a fitted image.
pub fn layout(stage: Bounds<Pixels>, image: (u32, u32), view: View, scale: f32, inset: f32) -> Layout {
    let View { zoom, pan, gliding } = view;
    let (iw, ih) = (image.0.max(1) as f32, image.1.max(1) as f32);
    let (sw, sh) = (f32::from(stage.size.width).max(1.), f32::from(stage.size.height).max(1.));
    let (fw, fh) = ((sw - 2. * inset).max(1.), (sh - 2. * inset).max(1.));
    // Fit never enlarges: a small image shows at its actual size.
    let fit = (fw * scale / iw).min(fh * scale / ih).min(1.);
    let zoom = zoom.unwrap_or(fit);
    let (w, h) = (iw * zoom / scale, ih * zoom / scale);
    // An image larger than the stage pans until any edge (so any corner) reaches
    // the stage's center; one that fits stays centered.
    let pannable = w - sw > 1. || h - sh > 1.;
    let (max_x, max_y) = if pannable { (w / 2., h / 2.) } else { (0., 0.) };
    let pan = if gliding { pan } else { (pan.0.clamp(-max_x, max_x), pan.1.clamp(-max_y, max_y)) };
    let cx = f32::from(stage.origin.x) + sw / 2. + pan.0;
    let cy = f32::from(stage.origin.y) + sh / 2. + pan.1;
    Layout {
        rect: Bounds::new(point(px(cx - w / 2.), px(cy - h / 2.)), size(px(w), px(h))),
        zoom,
        fit,
        pan,
        pannable,
    }
}

/// "12.5%", "100%".
pub fn format_zoom(zoom: f32) -> String {
    format!("{}%", format_percent(zoom))
}

/// "12.5", "100".
fn format_percent(zoom: f32) -> String {
    let percent = zoom * 100.;
    if percent < 10. { format!("{percent:.1}") } else { format!("{}", percent.round()) }
}

/// The zoom level being typed in the bottom bar, as a percentage.
pub struct ZoomEntry {
    pub text: String,
    /// The text is still the current zoom, shown selected: the first key replaces it.
    pub fresh: bool,
}

/// What a typed key does to the zoom entry.
pub enum EntryKey {
    Char(char),
    Backspace,
    Enter,
    Escape,
}

impl Viewer {
    /// Starts typing a zoom level, from the one shown now.
    pub(crate) fn begin_zoom_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.layout_now(window) else { return };
        self.zoom_entry = Some(ZoomEntry { text: format_percent(self.zoom_goal(&now)), fresh: true });
        // Keys reach the entry through the focused stage.
        window.focus(&self.focus_handle);
        cx.notify();
    }

    pub(crate) fn zoom_entry_key(&mut self, key: EntryKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.zoom_entry.as_mut() else { return };
        match key {
            EntryKey::Char(c) if c.is_ascii_digit() || (c == '.' && (entry.fresh || !entry.text.contains('.'))) => {
                if entry.fresh {
                    entry.text.clear();
                    entry.fresh = false;
                }
                if entry.text.len() < 7 {
                    entry.text.push(c);
                }
            }
            EntryKey::Char(_) => return,
            EntryKey::Backspace => {
                if entry.fresh {
                    entry.text.clear();
                    entry.fresh = false;
                } else {
                    entry.text.pop();
                }
            }
            EntryKey::Enter => return self.commit_zoom_entry(window, cx),
            EntryKey::Escape => self.zoom_entry = None,
        }
        cx.notify();
    }

    /// Applies the typed zoom level, kept within the zoom range. Empty or
    /// unreadable text leaves the zoom as it was.
    pub(crate) fn commit_zoom_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.zoom_entry.take() else { return };
        cx.notify();
        let Some(now) = self.layout_now(window) else { return };
        let Some(percent) = entry.text.parse::<f32>().ok().filter(|p| p.is_finite() && *p > 0.) else { return };
        if entry.fresh {
            return;
        }
        let min = now.fit.min(MIN_ZOOM);
        let zoom = percent / 100.;
        if zoom < min * 0.999 || zoom > MAX_ZOOM * 1.001 {
            self.show_osd(format!("Zoom goes from {} to {}", format_zoom(min), format_zoom(MAX_ZOOM)), cx);
        }
        self.zoom_to(Some(zoom), None, window, cx);
    }
}

impl Viewer {
    /// Margin around a fitted image: crop mode keeps room for the handles.
    pub(crate) fn inset(&self) -> f32 {
        if self.crop.is_some() { CROP_INSET } else { 0. }
    }

    pub(crate) fn layout_now(&self, window: &Window) -> Option<Layout> {
        let doc = self.doc.as_ref()?;
        Some(layout(self.stage.get(), doc.picture.size(), self.view(), window.scale_factor(), self.inset()))
    }

    /// How the image is shown right now, part way through a glide or not.
    pub(crate) fn view(&self) -> View {
        View { zoom: self.zoom, pan: self.pan, gliding: self.glide.is_some() }
    }

    /// Whether the image is fitted to the window, or on its way there.
    pub(crate) fn fitted(&self) -> bool {
        self.glide.map_or(self.zoom, |g| g.to).is_none()
    }

    /// The zoom set: where a glide ends, else the one shown.
    pub(crate) fn zoom_goal(&self, now: &Layout) -> f32 {
        self.glide.map_or(self.zoom, |g| g.to).unwrap_or(now.fit)
    }

    /// Moves a glide on to where it is by now, once a frame. Returns whether it
    /// needs another frame.
    pub(crate) fn advance_glide(&mut self, window: &Window) -> bool {
        let Some(glide) = self.glide else { return false };
        let elapsed = glide.started.elapsed();
        let now = self.layout_now(window).filter(|_| elapsed < GLIDE_FOR);
        let Some(now) = now else {
            self.finish_glide();
            return false;
        };
        let (zoom, pan) = glide.at(glide.to.unwrap_or(now.fit), elapsed);
        (self.zoom, self.pan) = (Some(zoom), pan);
        true
    }

    /// Goes straight to where a glide ends, for whatever sets the view next (a
    /// drag, an edit).
    pub(crate) fn finish_glide(&mut self) {
        if let Some(glide) = self.glide.take() {
            (self.zoom, self.pan) = (glide.to, glide.to_pan);
        }
    }

    /// Glides to `zoom` (`None` = fit), keeping the image point under `anchor` still.
    pub(crate) fn zoom_to(
        &mut self,
        zoom: Option<f32>,
        anchor: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Start from where the glide under way is by now, not at the last frame.
        self.advance_glide(window);
        let Some(doc) = self.doc.as_ref() else { return };
        let Some(before) = self.layout_now(window) else { return };
        let min = before.fit.min(MIN_ZOOM);
        let target = zoom.map(|z| z.clamp(min, MAX_ZOOM));
        // The same as fit is fit, so the view follows the window.
        let target = target.filter(|z| (z / before.fit - 1.).abs() > 0.001);
        let new_zoom = target.unwrap_or(before.fit);

        let stage = self.stage.get();
        let center = stage.center();
        let anchor = anchor.unwrap_or(center);
        let image_center = before.rect.center();
        let ratio = new_zoom / before.zoom;
        let (ax, ay) = (f32::from(anchor.x), f32::from(anchor.y));
        let new_cx = ax - (ax - f32::from(image_center.x)) * ratio;
        let new_cy = ay - (ay - f32::from(image_center.y)) * ratio;
        let pan = (new_cx - f32::from(center.x), new_cy - f32::from(center.y));
        let end = View { zoom: target, pan, gliding: false };
        self.glide = Some(Glide {
            from: (before.zoom, before.pan),
            to: target,
            to_pan: layout(stage, doc.picture.size(), end, window.scale_factor(), self.inset()).pan,
            started: Instant::now(),
        });
        cx.notify();
    }

    /// Zooms by `factor` from the zoom set, keeping the point under `anchor` still.
    pub(crate) fn zoom_by(&mut self, factor: f32, anchor: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.layout_now(window) else { return };
        let from = self.zoom_goal(&now);
        self.zoom_to(Some(catch_fit(from, from * factor, now.fit)), Some(anchor), window, cx);
    }

    /// One step in (`1`) or out (`-1`), for the keys and buttons. A held key
    /// repeats in smaller steps, which run together into a steady zoom.
    pub(crate) fn step_zoom(&mut self, direction: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.layout_now(window) else { return };
        let held = self.glide.is_some_and(|g| g.started.elapsed() < HELD);
        let step = if held { HELD_ZOOM } else { STEP_ZOOM };
        let next = step_from(self.zoom_goal(&now), now.fit, step.powi(direction));
        self.zoom_to(Some(next), None, window, cx);
    }

    pub(crate) fn toggle_actual_size(
        &mut self,
        anchor: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(now) = self.layout_now(window) else { return };
        if (self.zoom_goal(&now) - 1.).abs() < 0.001 && (now.fit - 1.).abs() > 0.001 {
            self.zoom_to(None, anchor, window, cx);
        } else {
            self.zoom_to(Some(1.), anchor, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{GLIDE_FOR, Glide, HELD_ZOOM, STEP_ZOOM, View, catch_fit, layout, step_from};
    use gpui::{Bounds, Pixels, point, px, size};

    fn stage() -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)))
    }

    #[test]
    fn zoomed_image_pans_until_a_corner_reaches_the_center() {
        // 1000x1000 at 2x is 2000 logical pixels a side.
        let view = View { zoom: Some(2.), pan: (5000., -5000.), gliding: false };
        let at = layout(stage(), (1000, 1000), view, 1., 0.);
        assert!(at.pannable);
        assert_eq!(at.pan, (1000., -1000.));
        // The image's top-left corner sits on the stage's center.
        assert_eq!((f32::from(at.rect.origin.x), f32::from(at.rect.bottom())), (400., 300.));
    }

    #[test]
    fn image_that_fits_stays_centered() {
        let view = View { zoom: Some(1.), pan: (100., 100.), gliding: false };
        let at = layout(stage(), (400, 300), view, 1., 0.);
        assert!(!at.pannable);
        assert_eq!(at.pan, (0., 0.));
    }

    #[test]
    fn glide_is_steady_and_keeps_the_anchor_still() {
        // Around a point 100, 50 from the center, which the image's center starts on.
        let (anchor, from, to) = ((100., 50.), 0.5f32, 4.0f32);
        let to_pan = (anchor.0 * (1. - to / from), anchor.1 * (1. - to / from));
        let glide = Glide { from: (from, (0., 0.)), to: Some(to), to_pan, started: Instant::now() };
        let mut last = from;
        assert!((glide.at(to, Duration::ZERO).0 - from).abs() < 1e-4);
        for ms in (8..400).step_by(8) {
            let (zoom, pan) = glide.at(to, Duration::from_millis(ms));
            assert!(zoom > last && zoom < to * 1.0001, "{ms} ms: {zoom} after {last}");
            last = zoom;
            // The image point under the anchor, in image pixels from the center.
            let under = ((anchor.0 - pan.0) / zoom, (anchor.1 - pan.1) / zoom);
            assert!((under.0 - 200.).abs() < 0.1 && (under.1 - 100.).abs() < 0.1, "{under:?}");
        }
        // What is left when it is cut off is far below a pixel across a screen.
        let (zoom, _) = glide.at(to, GLIDE_FOR);
        assert!((zoom / to - 1.).abs() < 0.001);
    }

    #[test]
    fn steps_land_on_fit_and_actual_size() {
        assert_eq!(step_from(1., 0.3, STEP_ZOOM), 1.25);
        assert_eq!(step_from(0.82, 0.3, STEP_ZOOM), 1.);
        assert_eq!(step_from(1.2, 0.3, 1. / STEP_ZOOM), 1.);
        assert_eq!(step_from(0.36, 0.3, 1. / STEP_ZOOM), 0.3);
        // Stepping away from either always gets away, in any step size.
        for step in [STEP_ZOOM, HELD_ZOOM, 1. / STEP_ZOOM, 1. / HELD_ZOOM] {
            assert_eq!(step_from(1., 0.3, step), step);
            assert_eq!(step_from(0.3, 0.3, step), 0.3 * step);
        }
        // Holding the key from far out stops by at both.
        let mut seen = vec![0.05];
        while *seen.last().unwrap() < 2. {
            seen.push(step_from(*seen.last().unwrap(), 0.3, HELD_ZOOM));
        }
        assert!(seen.contains(&0.3) && seen.contains(&1.));
    }

    #[test]
    fn fit_catches_only_on_the_way_to_it() {
        assert_eq!(catch_fit(0.52, 0.505, 0.5), 0.5);
        assert_eq!(catch_fit(0.5, 0.505, 0.5), 0.505);
        assert_eq!(catch_fit(0.505, 0.51, 0.5), 0.51);
        assert_eq!(catch_fit(0.6, 0.55, 0.5), 0.55);
    }
}
