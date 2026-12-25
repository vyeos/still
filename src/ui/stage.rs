//! The stage: the image itself, the crop overlay, and what shows instead of an
//! image (nothing open, loading, an error).

use std::time::Duration;

use gpui::{prelude::*, *};

use crate::assets::LOGO;
use crate::crop::{Handle, Rect};
use crate::family::kit::{self, Kind, TITLEBAR_H, button, hint, mono};
use crate::family::panel::Page;
use crate::theme;
use crate::viewer::crop_mode::crop_to_screen;
use crate::viewer::keys::{OPEN_KEYS, PDF_KEYS};
use crate::viewer::zoom::layout;
use crate::viewer::{Drag, Status, Viewer};

const FORMATS: &str = "PNG  JPEG  HEIC  AVIF  WEBP  GIF  TIFF  BMP  ICO";

impl Viewer {
    pub(crate) fn render_stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (stage, dock_cell) = (self.stage.clone(), self.dock.clone());
        let tiles = self.tiles.clone();
        let watch = self.watch_bounds(&self.stage, cx);
        let picture = self.doc.as_ref().map(|d| d.picture.clone());
        let view = self.view();
        let pannable = self.layout_now(window).is_some_and(|l| l.pannable);
        let crop = self.crop;
        let clear = self.clear();
        let handle_cursor = |handle: Handle| match handle {
            Handle::Move => CursorStyle::OpenHand,
            Handle::N | Handle::S => CursorStyle::ResizeUpDown,
            Handle::E | Handle::W => CursorStyle::ResizeLeftRight,
            Handle::NW | Handle::SE => CursorStyle::ResizeUpLeftDownRight,
            Handle::NE | Handle::SW => CursorStyle::ResizeUpRightDownLeft,
        };
        let cursor = match self.drag {
            Some(Drag::Pan { .. }) => CursorStyle::ClosedHand,
            Some(Drag::Crop { handle: Handle::Move, .. }) => CursorStyle::ClosedHand,
            Some(Drag::Crop { handle, .. }) => handle_cursor(handle),
            Some(Drag::CropNew { .. }) => CursorStyle::Crosshair,
            None if crop.is_some() => self.crop_hover.map_or(CursorStyle::Crosshair, handle_cursor),
            None if pannable => CursorStyle::OpenHand,
            None => CursorStyle::Arrow,
        };
        let cursor = if self.cursor_hidden() { CursorStyle::None } else { cursor };
        let fullscreen = self.fullscreen;
        let dock = if theme::islands() && !fullscreen { self.render_dock(window, cx) } else { None };
        // Messages keep clear of the full-screen title bar.
        let osd_top = if fullscreen && !theme::islands() { TITLEBAR_H } else { 0. };
        // Nothing to show: the window's own background.
        let blank = matches!(self.status, Status::Idle | Status::Error(_));

        div()
            .id("stage")
            // Not under a dialog: Enter there doesn't mean Apply.
            .when(crop.is_some() && self.question.is_none() && !self.settings_open, |d| d.key_context("Crop"))
            // Focus lives on the stage, not the window root: GPUI marks mouse-downs inside a
            // focusable element as handled, which on Windows would swallow the title bar's
            // non-client press and stop the OS from dragging the window.
            .track_focus(&self.focus_handle)
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .when(!blank, |d| d.bg(theme::stage()))
            .cursor(cursor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| this.mouse_down(event, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, window, cx| this.middle_down(event, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| this.right_down(event, window, cx)),
            )
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| this.scrolled(event, window, cx)))
            // The image is painted straight into its rect, from the display texture closest
            // to its on-screen size (see `tiles`), once the stage and the dock have their places.
            .child(watch)
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let Some(picture) = picture else { return };
                        let scale = window.scale_factor();
                        let area = clear.area(stage.get(), dock_cell.get());
                        let at = layout(area, picture.size(), view, scale);
                        if tiles.borrow_mut().paint(&picture, at.rect, stage.get(), view.gliding, window) {
                            window.request_animation_frame();
                        }
                        if let Some(crop) = crop {
                            let (w, h) = picture.size();
                            paint_crop(window, at.rect, crop_to_screen(crop.rect, at.rect, (w as f32, h as f32)));
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .map(|d| match &self.status {
                Status::Idle => d.child(self.render_empty(cx)),
                Status::Loading => d.child(self.render_loading()),
                Status::Error(message) => d.child(self.render_error(message.clone(), cx)),
                Status::Ready => d.when(self.busy() || self.saving, |d| d.child(kit::loading_line())),
            })
            .children(dock)
            .when(fullscreen, |d| d.child(self.render_overlay(window, cx)))
            .when_some(self.osd.clone(), |d, text| {
                d.child(div().absolute().top(px(osd_top)).left_0().right_0().child(kit::osd(text, self.osd_gen)))
            })
            // While a file is held over the window. Being a group gives it a place
            // to notice the pointer in.
            .child(
                div()
                    .group("drop")
                    .absolute()
                    .inset_0()
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .drag_over::<ExternalPaths>(|style, _, _, _| {
                    style.border_color(theme::accent()).bg(theme::accent_subtle())
                }),
            )
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = button("open-file", "Open file", Kind::Primary, true)
            .child(hint(OPEN_KEYS, Kind::Primary))
            .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx)));
        let pdf = button("images-to-pdf", "Images to PDF", Kind::Plain, true)
            .child(hint(PDF_KEYS, Kind::Plain))
            .on_click(cx.listener(|this, _, window, cx| this.images_to_pdf(window, cx)));
        let shortcuts = button("show-shortcuts", "Shortcuts", Kind::Plain, true)
            .child(hint("?", Kind::Plain))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(Page::Shortcuts, cx)));
        let formats = mono(11.).text_center().text_color(theme::text_faint()).child(FORMATS);
        kit::empty_state(
            LOGO,
            "Open an image",
            "Drop one anywhere in this window, or browse for it.",
            div().flex().gap(px(8.)).child(open).child(pdf).child(shortcuts),
            Some(formats.into_any_element()),
        )
    }

    fn render_loading(&self) -> impl IntoElement + use<> {
        let opening = self.doc.is_none().then(|| {
            div()
                .absolute()
                .inset_0()
                .p(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::text_muted())
                .child(div().min_w_0().truncate().child(format!("Opening {}", self.title)))
                // Only for an image that takes a while: most are there before it can be read.
                .with_animation(("opening", self.load_gen), Animation::new(Duration::from_millis(600)), |el, t| {
                    el.opacity((t * 4. - 3.).max(0.))
                })
        });
        div().absolute().inset_0().children(opening).child(kit::loading_line())
    }

    fn render_error(&self, message: String, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        kit::error_state(
            "Can't open this file",
            self.title.clone(),
            message,
            button("open-other", "Open another file", Kind::Primary, true)
                .child(hint(OPEN_KEYS, Kind::Primary))
                .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
        )
    }
}

/// The crop overlay: the image dimmed outside the crop, a hairline frame in the
/// accent, rule-of-thirds guides, and a handle at each corner and edge.
fn paint_crop(window: &mut Window, image: Bounds<Pixels>, crop: Rect) {
    let b = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w.max(0.)), px(h.max(0.))));
    let (ix, iy) = (f32::from(image.origin.x), f32::from(image.origin.y));
    let (iw, ih) = (f32::from(image.size.width), f32::from(image.size.height));
    let shade = theme::crop_shade();
    window.paint_quad(fill(b(ix, iy, iw, crop.y - iy), shade));
    window.paint_quad(fill(b(ix, crop.bottom(), iw, iy + ih - crop.bottom()), shade));
    window.paint_quad(fill(b(ix, crop.y, crop.x - ix, crop.h), shade));
    window.paint_quad(fill(b(crop.right(), crop.y, ix + iw - crop.right(), crop.h), shade));

    let guide = theme::crop_guide();
    for i in 1..3 {
        let t = i as f32 / 3.;
        window.paint_quad(fill(b(crop.x + crop.w * t, crop.y, 1., crop.h), guide));
        window.paint_quad(fill(b(crop.x, crop.y + crop.h * t, crop.w, 1.), guide));
    }
    window.paint_quad(outline(b(crop.x, crop.y, crop.w, crop.h), theme::crop_frame(), BorderStyle::Solid));

    // Round at the corners, bars along the edges, shorter where the crop is small.
    const CORNER: f32 = 11.;
    const BAR: f32 = 7.;
    let long = |side: f32| (side / 4.).clamp(BAR, 22.);
    let (cx, cy) = crop.center();
    for (x, y, w, h) in [
        (cx, crop.y, long(crop.w), BAR),
        (cx, crop.bottom(), long(crop.w), BAR),
        (crop.x, cy, BAR, long(crop.h)),
        (crop.right(), cy, BAR, long(crop.h)),
        (crop.x, crop.y, CORNER, CORNER),
        (crop.right(), crop.y, CORNER, CORNER),
        (crop.x, crop.bottom(), CORNER, CORNER),
        (crop.right(), crop.bottom(), CORNER, CORNER),
    ] {
        let round = px(w.min(h) / 2.);
        window.paint_quad(quad(
            b(x - w / 2., y - h / 2., w, h),
            theme::pill().min(round),
            theme::crop_frame(),
            px(1.5),
            theme::crop_handle_edge(),
            BorderStyle::Solid,
        ));
    }
}
