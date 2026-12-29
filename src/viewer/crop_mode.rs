//! Crop mode: the crop rectangle, its aspect ratio, and the conversions between
//! screen and image pixels. The rectangle geometry itself is in [`crate::crop`].

use std::time::{Duration, Instant};

use gpui::*;

use super::{Drag, Viewer};
use crate::crop::{self, Aspect, Rect};
use crate::document::Edit;
use crate::theme;

/// How far from a crop edge or corner (logical pixels) the pointer still grabs it.
pub const HANDLE_REACH: f32 = 12.;
/// Space around the image in crop mode, so handles at the edges stay reachable.
pub const CROP_INSET: f32 = 28.;

/// How long the thirds take to come and go with a drag.
const GRIP_FOR: Duration = Duration::from_millis(140);

/// A crop starts from, and is cut from, the picture with all the edits. Asked
/// for a moment too early, it waits for that.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Next {
    Start,
    Apply,
}

/// Crop mode: the rectangle (image pixels) and how it is constrained.
#[derive(Clone, Copy)]
pub struct CropState {
    pub rect: Rect,
    pub aspect: Aspect,
    pub portrait: bool,
}

impl CropState {
    pub fn ratio(&self, bounds: (f32, f32)) -> Option<f32> {
        self.aspect.ratio(self.portrait, bounds)
    }
}

pub fn to_f32(p: Point<Pixels>) -> (f32, f32) {
    (f32::from(p.x), f32::from(p.y))
}

/// A crop rectangle in image pixels, placed over the image's on-screen rect.
pub fn crop_to_screen(rect: Rect, image: Bounds<Pixels>, bounds: (f32, f32)) -> Rect {
    let scale = f32::from(image.size.width) / bounds.0.max(1.);
    Rect::new(
        f32::from(image.origin.x) + rect.x * scale,
        f32::from(image.origin.y) + rect.y * scale,
        rect.w * scale,
        rect.h * scale,
    )
}

/// A screen point in image pixels, clamped to the image.
pub fn screen_to_image(point: Point<Pixels>, image: Bounds<Pixels>, bounds: (f32, f32)) -> (f32, f32) {
    let scale = bounds.0 / f32::from(image.size.width).max(1.);
    let x = (f32::from(point.x - image.origin.x) * scale).clamp(0., bounds.0);
    let y = (f32::from(point.y - image.origin.y) * scale).clamp(0., bounds.1);
    (x, y)
}

impl Viewer {
    pub(crate) fn image_bounds(&self) -> (f32, f32) {
        self.doc.as_ref().map(|d| d.picture.size()).map(|(w, h)| (w as f32, h as f32)).unwrap_or((1., 1.))
    }

    pub(crate) fn toggle_crop(&mut self, cx: &mut Context<Self>) {
        if self.crop.is_some() {
            self.cancel_crop(cx);
            return;
        }
        if !self.ready() {
            return;
        }
        if self.busy() {
            self.crop_next = Some(Next::Start);
            return;
        }
        let bounds = self.image_bounds();
        self.crop = Some(CropState { rect: Rect::full(bounds), aspect: Aspect::Free, portrait: bounds.1 > bounds.0 });
        self.crop_hover = None;
        // It is cut from the whole image.
        self.need_whole(cx);
        self.glide = None;
        self.zoom = None;
        self.pan = (0., 0.);
        cx.notify();
    }

    /// Leaves crop mode without cropping.
    pub(crate) fn cancel_crop(&mut self, cx: &mut Context<Self>) {
        self.crop = None;
        self.typed = None;
        self.crop_next = None;
        self.drag = None;
        cx.notify();
    }

    /// All of the image again, in any shape.
    pub(crate) fn reset_crop(&mut self, cx: &mut Context<Self>) {
        let bounds = self.image_bounds();
        if let Some(crop) = self.crop.as_mut() {
            (crop.rect, crop.aspect) = (Rect::full(bounds), Aspect::Free);
            crop.portrait = bounds.1 > bounds.0;
            self.drag = None;
            cx.notify();
        }
    }

    /// The crop's width and height, in whole pixels.
    pub(crate) fn crop_size(&self) -> Option<(u32, u32)> {
        let (_, _, w, h) = self.crop?.rect.pixels(self.doc.as_ref()?.picture.size());
        Some((w, h))
    }

    /// Makes the crop `side` pixels wide (or high), as far as the image goes. The
    /// other side stays, or follows the ratio.
    pub(super) fn size_crop(&mut self, width: bool, side: f32, cx: &mut Context<Self>) {
        let bounds = self.image_bounds();
        let Some(crop) = self.crop else { return };
        let ratio = crop.ratio(bounds);
        let most = crop::longest(width, ratio, bounds);
        if side > most {
            let what = if width { "wide" } else { "high" };
            self.show_osd(format!("At most {most} {what} here"), cx);
        }
        self.drag = None;
        self.set_crop_rect(crop::sized(crop.rect, width, side, ratio, bounds), cx);
    }

    /// The picture has caught up: on with what had to wait for it.
    pub(super) fn crop_after_edits(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        match self.crop_next.take() {
            Some(Next::Start) if self.crop.is_none() => self.toggle_crop(cx),
            Some(Next::Apply) => self.apply_crop(cx),
            _ => {}
        }
    }

    /// How far the look of a crop that is being dragged has come in, 0 to 1.
    /// Asks for the frames it needs to get there.
    pub(crate) fn crop_held(&mut self, window: &Window) -> f32 {
        let held = matches!(self.drag, Some(Drag::Crop { .. } | Drag::CropNew { .. }));
        if held != self.crop_grip.0 {
            self.crop_grip = (held, Some(Instant::now()));
        }
        let t = match self.crop_grip.1 {
            Some(since) if !theme::still() && since.elapsed() < GRIP_FOR => {
                window.request_animation_frame();
                since.elapsed().as_secs_f32() / GRIP_FOR.as_secs_f32()
            }
            _ => 1.,
        };
        if held { t } else { 1. - t }
    }

    pub(crate) fn set_crop_rect(&mut self, rect: Rect, cx: &mut Context<Self>) {
        if let Some(crop) = self.crop.as_mut() {
            if crop.rect != rect {
                crop.rect = rect;
                cx.notify();
            }
        }
    }

    pub(crate) fn set_aspect(&mut self, aspect: Aspect, portrait: bool, cx: &mut Context<Self>) {
        let bounds = self.image_bounds();
        let Some(crop) = self.crop.as_mut() else { return };
        crop.aspect = aspect;
        crop.portrait = portrait;
        if let Some(ratio) = crop.ratio(bounds) {
            crop.rect = crop::fit(ratio, crop.rect, bounds);
        }
        cx.notify();
    }

    pub(crate) fn cycle_aspect(&mut self, cx: &mut Context<Self>) {
        if let Some(crop) = self.crop {
            self.set_aspect(crop.aspect.next(), crop.portrait, cx);
        }
    }

    pub(crate) fn swap_aspect(&mut self, cx: &mut Context<Self>) {
        if let Some(crop) = self.crop {
            self.set_aspect(crop.aspect, !crop.portrait, cx);
        }
    }

    pub(crate) fn apply_crop(&mut self, cx: &mut Context<Self>) {
        let Some(crop) = self.crop else { return };
        // The rectangle is in pixels of the picture shown.
        if self.busy() {
            self.crop_next = Some(Next::Apply);
            return;
        }
        let Some(size) = self.doc.as_ref().map(|d| d.picture.size()) else { return };
        let (x, y, w, h) = crop.rect.pixels(size);
        self.crop = None;
        self.typed = None;
        self.drag = None;
        if (x, y, w, h) != (0, 0, size.0, size.1) {
            self.glide = None;
            self.zoom = None;
            self.edit(Edit::Crop { x, y, w, h }, cx);
            self.show_osd(format!("Cropped to {w} × {h}"), cx);
        }
        cx.notify();
    }
}
