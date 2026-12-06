//! The stage: the image itself, the crop overlay, and what shows instead of an
//! image (nothing open, loading, an error).

use gpui::{prelude::*, *};

use super::widgets::{self, ghost_button, label, primary_button};
use crate::crop::{Handle, Rect};
use crate::theme;
use crate::viewer::crop_mode::crop_to_screen;
use crate::viewer::keys::OPEN_KEYS;
use crate::viewer::zoom::layout;
use crate::viewer::{Drag, Status, Viewer};

const FORMATS: &str = "PNG  JPEG  GIF  WEBP  BMP  TIFF  ICO";

impl Viewer {
    pub(crate) fn render_stage(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stage_cell = self.stage.clone();
        let picture = self.doc.as_ref().map(|d| d.picture.clone());
        let (zoom, pan) = (self.zoom, self.pan);
        let pannable = self.layout_now(window).is_some_and(|l| l.pannable);
        let crop = self.crop;
        let inset = self.inset();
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
        let fullscreen = self.fullscreen;

        div()
            .id("stage")
            // Not under the unsaved-edits dialog: Enter there means Save, not Apply.
            .when(crop.is_some() && self.leaving.is_none(), |d| d.key_context("Crop"))
            // Focus lives on the stage, not the window root: GPUI marks mouse-downs inside a
            // focusable element as handled, which on Windows would swallow the title bar's
            // non-client press and stop the OS from dragging the window.
            .track_focus(&self.focus_handle)
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(theme::stage())
            .border_2()
            .border_color(gpui::transparent_black())
            .cursor(cursor)
            .drag_over::<ExternalPaths>(|style, _, _, _| style.border_color(theme::accent()).bg(theme::accent_subtle()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| this.mouse_down(event, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, window, cx| this.middle_down(event, window, cx)),
            )
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| this.scrolled(event, window, cx)))
            // The image is painted straight into its rect, from the display texture closest
            // to its on-screen size. Prepaint records the stage bounds for pointer math.
            .child(
                canvas(
                    move |bounds, _, _| stage_cell.set(bounds),
                    move |bounds, _, window, _| {
                        let Some(picture) = picture else { return };
                        let scale = window.scale_factor();
                        let at = layout(bounds, picture.size(), zoom, pan, scale, inset);
                        let level = picture.level_for(f32::from(at.rect.size.width) * scale).clone();
                        let _ = window.paint_image(at.rect, Corners::default(), level, 0, false);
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
                Status::Ready => d.when(self.busy() || self.saving, |d| d.child(widgets::loading_line())),
            })
            .when_some(self.osd.clone(), |d, text| d.child(widgets::osd(text, self.osd_gen)))
            .when(fullscreen, |d| d.child(self.render_overlay(window, cx)))
            .when(self.help, |d| d.child(self.render_help(cx)))
            .when(self.settings_open, |d| d.child(self.settings.clone()))
    }

    fn render_empty(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        // The text and the mark share one centered column, so they sit together
        // near the middle however wide the window is.
        div().absolute().inset_0().flex().items_center().justify_center().child(
            div()
                .relative()
                .w_full()
                .max_w(px(880.))
                .mx(px(40.))
                .flex()
                .items_center()
            .child(
                // The oversized Still mark as quiet texture, at the column's right.
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .flex()
                    .items_center()
                    .child(svg().path("icons/still.svg").size(px(240.)).text_color(theme::hover())),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .max_w(px(460.))
                    .child(label("No image").text_color(theme::accent()))
                    .child(
                        div()
                            .text_size(px(28.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child("Open an image to view it"),
                    )
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .line_height(px(20.))
                            .child("Drop a file anywhere in this window, or browse for one. Press ? to see every shortcut."),
                    )
                    .child(
                        div()
                            .mt(px(8.))
                            .flex()
                            .gap(px(8.))
                            .child(
                                primary_button("open-file", "folder", "Open file", Some(OPEN_KEYS))
                                    .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
                            )
                            .child(
                                ghost_button("show-help", "Shortcuts", None)
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_help(cx))),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(18.))
                            .font_family(theme::MONO_FONT)
                            .text_size(px(11.))
                            .text_color(theme::text_faint())
                            .child(FORMATS),
                    ),
            ),
        )
    }

    fn render_loading(&self) -> impl IntoElement {
        div().absolute().inset_0().child(widgets::loading_line()).when(self.doc.is_none(), |d| {
            d.child(
                div()
                    .absolute()
                    .left(relative(0.09))
                    .bottom(px(28.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(label("Opening").text_color(theme::text_faint()))
                    .child(div().text_color(theme::text_muted()).child(self.title.clone())),
            )
        })
    }

    fn render_error(&self, message: String, cx: &mut Context<Self>) -> impl IntoElement {
        div().absolute().inset_0().flex().items_center().child(
            div()
                .pl(relative(0.09))
                .flex()
                .flex_col()
                .gap(px(10.))
                .max_w(px(520.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(svg().path("icons/alert.svg").size(px(16.)).text_color(theme::accent()))
                        .child(label("Can't open this file").text_color(theme::accent())),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(22.))
                        .line_height(px(30.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(if self.title.is_empty() { SharedString::from("Open error") } else { self.title.clone() }),
                )
                .child(div().text_color(theme::text_muted()).line_height(px(20.)).child(message))
                .child(
                    div().mt(px(8.)).flex().child(
                        primary_button("open-other", "folder", "Open another file", Some(OPEN_KEYS))
                            .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
                    ),
                ),
        )
    }
}

/// The crop overlay: the image dimmed outside the crop, a hairline frame in the
/// accent, rule-of-thirds guides, and square handles at corners and edge midpoints.
fn paint_crop(window: &mut Window, image: Bounds<Pixels>, crop: Rect) {
    let b = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w.max(0.)), px(h.max(0.))));
    let (ix, iy) = (f32::from(image.origin.x), f32::from(image.origin.y));
    let (iw, ih) = (f32::from(image.size.width), f32::from(image.size.height));
    let shade = theme::crop_shade();
    window.paint_quad(fill(b(ix, iy, iw, crop.y - iy), shade));
    window.paint_quad(fill(b(ix, crop.bottom(), iw, iy + ih - crop.bottom()), shade));
    window.paint_quad(fill(b(ix, crop.y, crop.x - ix, crop.h), shade));
    window.paint_quad(fill(b(crop.right(), crop.y, ix + iw - crop.right(), crop.h), shade));

    let guide = theme::text().opacity(0.28);
    for i in 1..3 {
        let t = i as f32 / 3.;
        window.paint_quad(fill(b(crop.x + crop.w * t, crop.y, 1., crop.h), guide));
        window.paint_quad(fill(b(crop.x, crop.y + crop.h * t, crop.w, 1.), guide));
    }
    window.paint_quad(outline(b(crop.x, crop.y, crop.w, crop.h), theme::accent(), BorderStyle::Solid));

    const HANDLE: f32 = 8.;
    let (cx, cy) = crop.center();
    for (x, y) in [
        (crop.x, crop.y),
        (cx, crop.y),
        (crop.right(), crop.y),
        (crop.x, cy),
        (crop.right(), cy),
        (crop.x, crop.bottom()),
        (cx, crop.bottom()),
        (crop.right(), crop.bottom()),
    ] {
        window.paint_quad(quad(
            b(x - HANDLE / 2., y - HANDLE / 2., HANDLE, HANDLE),
            px(0.),
            theme::accent(),
            px(1.),
            theme::stage(),
            BorderStyle::Solid,
        ));
    }
}
