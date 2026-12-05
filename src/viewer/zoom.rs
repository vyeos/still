//! Where the image sits on the stage, zoom stops, and zooming around a point
//! so the pixel under the pointer stays put.

use gpui::*;

use super::Viewer;
use super::crop_mode::CROP_INSET;

/// Zoom stops for the keyboard and buttons, in device pixels per image pixel.
/// "Fit" is added to these at run time.
const ZOOM_STEPS: [f32; 18] =
    [0.05, 0.1, 0.125, 0.25, 1. / 3., 0.5, 2. / 3., 1., 1.5, 2., 3., 4., 6., 8., 12., 16., 24., 32.];
const MAX_ZOOM: f32 = 32.;
/// Zoom per mouse-wheel notch.
pub const WHEEL_ZOOM: f32 = 1.2;

/// Where the image sits on screen for a given stage and zoom.
#[derive(Clone, Copy)]
pub struct Layout {
    pub rect: Bounds<Pixels>,
    /// Device pixels per image pixel.
    pub zoom: f32,
    pub fit: f32,
    /// The pan, limited so the image always reaches the stage's center.
    pub pan: (f32, f32),
    /// Whether the image is larger than the stage and can be dragged.
    pub pannable: bool,
}

/// `inset` keeps a margin around a fitted image.
pub fn layout(
    stage: Bounds<Pixels>,
    image: (u32, u32),
    zoom: Option<f32>,
    pan: (f32, f32),
    scale: f32,
    inset: f32,
) -> Layout {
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
    let pan = (pan.0.clamp(-max_x, max_x), pan.1.clamp(-max_y, max_y));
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
        self.zoom_entry = Some(ZoomEntry { text: format_percent(now.zoom), fresh: true });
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
        let min = now.fit.min(ZOOM_STEPS[0]);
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
        Some(layout(self.stage.get(), doc.picture.size(), self.zoom, self.pan, window.scale_factor(), self.inset()))
    }

    /// Zooms to `zoom` (`None` = fit), keeping the image point under `anchor` still.
    pub(crate) fn zoom_to(
        &mut self,
        zoom: Option<f32>,
        anchor: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(before) = self.layout_now(window) else { return };
        let min = before.fit.min(ZOOM_STEPS[0]);
        let target = zoom.map(|z| z.clamp(min, MAX_ZOOM));
        // Within a hair of "fit" is fit, so the view follows the window again.
        let target = target.filter(|z| (z / before.fit - 1.).abs() > 0.02);
        let new_zoom = target.unwrap_or(before.fit);

        let stage = self.stage.get();
        let center = stage.center();
        let anchor = anchor.unwrap_or(center);
        let image_center = before.rect.center();
        let ratio = new_zoom / before.zoom;
        let (ax, ay) = (f32::from(anchor.x), f32::from(anchor.y));
        let new_cx = ax - (ax - f32::from(image_center.x)) * ratio;
        let new_cy = ay - (ay - f32::from(image_center.y)) * ratio;
        self.zoom = target;
        self.pan = (new_cx - f32::from(center.x), new_cy - f32::from(center.y));
        if let Some(after) = self.layout_now(window) {
            self.pan = after.pan;
        }
        cx.notify();
    }

    /// Moves to the next zoom stop in `direction`, counting "fit" as a stop.
    pub(crate) fn step_zoom(&mut self, direction: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.layout_now(window) else { return };
        let stops = ZOOM_STEPS.iter().copied().chain([now.fit]);
        let next = if direction > 0 {
            stops.filter(|z| *z > now.zoom * 1.001).fold(None, |best: Option<f32>, z| Some(best.map_or(z, |b| b.min(z))))
        } else {
            stops.filter(|z| *z < now.zoom / 1.001).fold(None, |best: Option<f32>, z| Some(best.map_or(z, |b| b.max(z))))
        };
        if let Some(next) = next {
            self.zoom_to(Some(next), None, window, cx);
        }
    }

    pub(crate) fn toggle_actual_size(
        &mut self,
        anchor: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(now) = self.layout_now(window) else { return };
        if (now.zoom - 1.).abs() < 0.001 && (now.fit - 1.).abs() > 0.001 {
            self.zoom_to(None, anchor, window, cx);
        } else {
            self.zoom_to(Some(1.), anchor, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::layout;
    use gpui::{Bounds, Pixels, point, px, size};

    fn stage() -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)))
    }

    #[test]
    fn zoomed_image_pans_until_a_corner_reaches_the_center() {
        // 1000x1000 at 2x is 2000 logical pixels a side.
        let at = layout(stage(), (1000, 1000), Some(2.), (5000., -5000.), 1., 0.);
        assert!(at.pannable);
        assert_eq!(at.pan, (1000., -1000.));
        // The image's top-left corner sits on the stage's center.
        assert_eq!((f32::from(at.rect.origin.x), f32::from(at.rect.bottom())), (400., 300.));
    }

    #[test]
    fn image_that_fits_stays_centered() {
        let at = layout(stage(), (400, 300), Some(1.), (100., 100.), 1., 0.);
        assert!(!at.pannable);
        assert_eq!(at.pan, (0., 0.));
    }
}
