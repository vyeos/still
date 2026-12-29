//! Clicks, drags and the wheel: panning (a drag or a touchpad swipe), zooming
//! at the pointer, and moving or redrawing the crop rectangle.

use std::time::{Duration, Instant};

use gpui::*;

use super::crop_mode::{HANDLE_REACH, crop_to_screen, screen_to_image, to_f32};
use super::keys::{
    COPY_KEYS, Copy, DELETE_KEYS, DELETE_TO, DeleteFile, FlipH, FlipV, ImagesToPdf, OPEN_KEYS, Open, PASTE_KEYS, PDF_KEYS,
    PRINT_KEYS, Paste, Print, RotateCcw, RotateCw, SAVE_AS_KEYS, SaveAs, ToggleCrop,
};
use super::{Drag, Status, Viewer};
use crate::crop::{self, Handle};
use crate::family::menu;

impl Viewer {
    pub(crate) fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_glide();
        let Some(now) = self.layout_now(window) else { return };
        if let Some(crop) = self.crop {
            let bounds = self.image_bounds();
            let screen = crop_to_screen(crop.rect, now.rect, bounds);
            let handle = crop::hit(screen, to_f32(event.position), HANDLE_REACH);
            if event.click_count == 2 && handle == Some(Handle::Move) {
                self.apply_crop(cx);
                return;
            }
            self.drag = Some(match handle {
                Some(handle) => Drag::Crop { handle, start: crop.rect, from: event.position },
                None => Drag::CropNew { anchor: screen_to_image(event.position, now.rect, bounds) },
            });
            cx.notify();
            return;
        }
        if event.click_count == 2 {
            self.toggle_actual_size(Some(event.position), window, cx);
            return;
        }
        if now.pannable {
            self.drag = Some(Drag::Pan { from: event.position, start: now.pan });
            cx.notify();
        }
    }

    /// The middle button pans in every mode.
    pub(crate) fn middle_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_glide();
        if let Some(now) = self.layout_now(window).filter(|l| l.pannable) {
            self.drag = Some(Drag::Pan { from: event.position, start: now.pan });
            cx.notify();
        }
    }

    /// The right button: what can be done with the image, or without one.
    pub(crate) fn right_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A crop is finished first.
        if self.crop.is_some() || self.question.is_some() {
            return;
        }
        self.drag = None;
        self.info_open = false;
        let mut items = Vec::new();
        if self.doc.is_some() {
            let ready = self.ready();
            items.extend(self.output_items());
            items.extend([
                menu::separator(),
                menu::action("Rotate left", RotateCcw).keys("Shift R").enabled(ready),
                menu::action("Rotate right", RotateCw).keys("R").enabled(ready),
            ]);
            items.extend(self.flip_items());
            items.extend([menu::action("Crop", ToggleCrop).keys("C").enabled(ready), menu::separator()]);
        }
        items.push(menu::action("Open…", Open).keys(OPEN_KEYS));
        items.push(menu::action("Paste", Paste).keys(PASTE_KEYS));
        items.push(menu::action("Images to PDF…", ImagesToPdf).keys(PDF_KEYS));
        items.extend(self.delete_items());
        menu::show(event.position, items, window, cx);
    }

    /// The dock's More button: what the dock has no button for.
    pub(crate) fn show_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut items = Vec::new();
        // Its place in the dock is Pause's.
        if self.doc.as_ref().is_some_and(|d| d.playing.is_some()) {
            items.push(menu::action("Rotate left", RotateCcw).keys("Shift R").enabled(self.ready()));
        }
        items.extend(self.flip_items());
        items.push(menu::separator());
        items.extend(self.output_items());
        items.push(menu::action("Images to PDF…", ImagesToPdf).keys(PDF_KEYS));
        let delete = self.delete_items();
        let separators = if delete.is_empty() { 1 } else { 2 };
        items.extend(delete);
        // Up from the dock, clear of its island: a menu opens downward from where
        // it is put, so that is its height above.
        let rows = (items.len() - separators) as f32;
        let height = rows * MENU_ROW + separators as f32 * MENU_GAP + MENU_EDGE;
        menu::show(self.more.get().origin - point(px(6.), px(height + 13.)), items, window, cx);
    }

    fn output_items(&self) -> [menu::Item; 3] {
        let ready = self.ready();
        [
            menu::action("Copy", Copy).keys(COPY_KEYS).enabled(ready),
            menu::action("Print…", Print).keys(PRINT_KEYS).enabled(ready),
            menu::action("Save as…", SaveAs).keys(SAVE_AS_KEYS).enabled(ready),
        ]
    }

    fn flip_items(&self) -> [menu::Item; 2] {
        let ready = self.ready();
        [
            menu::action("Flip horizontally", FlipH).keys("H").enabled(ready),
            menu::action("Flip vertically", FlipV).keys("V").enabled(ready),
        ]
    }

    fn delete_items(&self) -> Vec<menu::Item> {
        if self.path.is_none() {
            return Vec::new();
        }
        let there = !matches!(self.status, Status::Loading);
        vec![menu::separator(), menu::action(DELETE_TO, DeleteFile).keys(DELETE_KEYS).enabled(there)]
    }

    pub(crate) fn pointer_moved(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.drag {
            Some(Drag::Pan { from, start }) => {
                self.finish_glide();
                let delta = event.position - from;
                self.pan = (start.0 + f32::from(delta.x), start.1 + f32::from(delta.y));
                if let Some(now) = self.layout_now(window) {
                    self.pan = now.pan;
                }
                cx.notify();
            }
            Some(Drag::Crop { handle, start, from }) => {
                let (Some(now), Some(crop)) = (self.layout_now(window), self.crop) else { return };
                let bounds = self.image_bounds();
                // Screen pixels to image pixels.
                let per_px = bounds.0 / f32::from(now.rect.size.width).max(1.);
                let delta = event.position - from;
                let delta = (f32::from(delta.x) * per_px, f32::from(delta.y) * per_px);
                let rect = crop::drag(start, handle, delta, crop.ratio(bounds), bounds);
                self.set_crop_rect(rect, cx);
            }
            Some(Drag::CropNew { anchor }) => {
                let (Some(now), Some(crop)) = (self.layout_now(window), self.crop) else { return };
                let bounds = self.image_bounds();
                let to = screen_to_image(event.position, now.rect, bounds);
                // Ignore the first pixels of travel so a click doesn't collapse the crop.
                let reach = 4. * bounds.0 / f32::from(now.rect.size.width).max(1.);
                if (to.0 - anchor.0).abs() < reach && (to.1 - anchor.1).abs() < reach {
                    return;
                }
                self.set_crop_rect(crop::from_corners(anchor, to, crop.ratio(bounds), bounds), cx);
            }
            None => {
                if let (Some(crop), Some(now)) = (self.crop, self.layout_now(window)) {
                    let screen = crop_to_screen(crop.rect, now.rect, self.image_bounds());
                    let hover = crop::hit(screen, to_f32(event.position), HANDLE_REACH);
                    if hover != self.crop_hover {
                        self.crop_hover = hover;
                        cx.notify();
                    }
                }
            }
        }
        self.controls_hovered = [&self.dock, &self.top].iter().any(|bounds| bounds.get().contains(&event.position));
        // Hiding the cursor makes Windows report the pointer once more, where it already was.
        let moved = self.pointer.replace(event.position) != Some(event.position);
        if moved && self.fullscreen && (!self.chrome_visible || self.last_poke.elapsed() > Duration::from_millis(250)) {
            self.reveal_chrome(window, cx);
        }
    }

    pub(crate) fn mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    /// A mouse wheel zooms at the pointer. A touchpad's two-finger scroll pans;
    /// its pinch (or Ctrl with either) zooms.
    pub(crate) fn scrolled(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let zoom_key = event.modifiers.control || event.modifiers.platform;
        if !zoom_key && self.is_touchpad(&event.delta) {
            let (dx, dy) = match event.delta {
                ScrollDelta::Lines(p) => (p.x * LINE_PX, p.y * LINE_PX),
                ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            };
            self.finish_glide();
            let Some(now) = self.layout_now(window).filter(|l| l.pannable) else { return };
            self.pan = (now.pan.0 + dx, now.pan.1 + dy);
            if let Some(after) = self.layout_now(window) {
                self.pan = after.pan;
            }
            cx.notify();
            return;
        }
        // A pinch comes in many small parts, a wheel notch as three whole lines at once.
        let (amount, per_line) = match event.delta {
            ScrollDelta::Lines(p) if p.y.fract().abs() > 0.001 => (p.y, PINCH_ZOOM),
            ScrollDelta::Lines(p) => (p.y, WHEEL_ZOOM),
            ScrollDelta::Pixels(p) => (f32::from(p.y) / 60., PINCH_ZOOM),
        };
        if amount.abs() >= 0.01 {
            self.zoom_by(per_line.powf(amount), event.position, window, cx);
        }
    }

    /// Whether a wheel event came from a touchpad rather than a mouse wheel.
    /// macOS and Wayland say so with pixel deltas. Windows reports both as lines:
    /// a wheel notch is a whole number of lines straight up or down, while a
    /// touchpad sends fractions and sideways motion. A swipe stays a swipe until
    /// it pauses, so one whole-number step in the middle of it doesn't zoom.
    fn is_touchpad(&mut self, delta: &ScrollDelta) -> bool {
        let looks_like_touchpad = match delta {
            ScrollDelta::Pixels(_) => true,
            ScrollDelta::Lines(p) => p.x != 0. || p.y.fract().abs() > 0.001,
        };
        let now = Instant::now();
        let mid_swipe = self.touchpad_at.is_some_and(|at| now.duration_since(at) < SWIPE_PAUSE);
        let touchpad = looks_like_touchpad || mid_swipe;
        if touchpad {
            self.touchpad_at = Some(now);
        }
        touchpad
    }
}

/// How high a menu is: its rows, the room between groups, and around them (as
/// `kit::menu` and its rows have it).
const MENU_ROW: f32 = 30.;
const MENU_GAP: f32 = 9.;
const MENU_EDGE: f32 = 14.;

/// Zoom per line of a mouse wheel. Systems send three lines a notch unless set
/// otherwise, so a notch is about a quarter in or out.
const WHEEL_ZOOM: f32 = 1.08;
/// Zoom per line of a touchpad pinch.
const PINCH_ZOOM: f32 = 1.2;
/// Logical pixels a touchpad swipe moves the image per scrolled line.
const LINE_PX: f32 = 30.;
/// A gap this long between wheel events ends a touchpad swipe.
const SWIPE_PAUSE: Duration = Duration::from_millis(250);
