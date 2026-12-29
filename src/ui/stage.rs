//! The stage: the image itself, the crop overlay, and what shows instead of an
//! image (nothing open, loading, an error).

use std::time::Duration;

use gpui::{prelude::*, *};

use crate::assets::LOGO;
use crate::crop::{Handle, Rect};
use crate::family::focus::{control, ring};
use crate::family::kit::{
    self, ISLAND_GAP, Kind, SHOW_IN_FOLDER, TITLEBAR_H, button, card, hint, keys, one_line,
};
use crate::family::panel::Page;
use crate::theme::{self, fs, r, round};
use crate::ui::tiles::on_whole_pixels;
use crate::viewer::crop_mode::crop_to_screen;
use crate::viewer::keys::{OPEN_KEYS, PASTE_KEYS, PDF_KEYS};
use crate::viewer::zoom::layout;
use crate::viewer::{Drag, Status, Viewer};

const FORMATS: &str = "PNG, JPEG, HEIC, AVIF, WebP, GIF, TIFF, BMP and ICO";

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
        let squares = self.prefs.read(cx).squares && self.doc.as_ref().is_some_and(|d| d.picture.has_alpha());
        let held = self.crop_held(window);
        let at = match self.drag {
            Some(Drag::Crop { handle, .. }) => Some(handle),
            Some(_) => None,
            None => self.crop_hover,
        };
        let fullscreen = self.fullscreen;
        let dock = if theme::islands() && !fullscreen { self.render_dock(window, cx) } else { None };
        // Messages keep clear of the full-screen title bar.
        let osd_top = if fullscreen && !theme::islands() { TITLEBAR_H } else { 0. };
        // Nothing to show: the window's own background.
        let blank = matches!(self.status, Status::Idle | Status::Error(_));

        div()
            .id("stage")
            // Not under a dialog or while a size is typed: Enter there doesn't mean Apply.
            .when(crop.is_some() && self.question.is_none() && self.typed.is_none() && !self.settings_open, |d| d.key_context("Crop"))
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
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| this.scrolled(event, window, cx)))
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
                        let at_rect = layout(area, picture.size(), view, scale).rect;
                        if squares {
                            paint_squares(window, on_whole_pixels(at_rect, scale));
                        }
                        if tiles.borrow_mut().paint(&picture, at_rect, stage.get(), view.gliding, window) {
                            window.request_animation_frame();
                        }
                        if let Some(crop) = crop {
                            let (w, h) = picture.size();
                            let crop = crop_to_screen(crop.rect, at_rect, (w as f32, h as f32));
                            paint_crop(window, at_rect, crop, at, held);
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
                div().group("drop").absolute().inset_0().p(px(ISLAND_GAP)).child(
                    div()
                        .size_full()
                        .rounded(r(round::CARD))
                        .border_2()
                        .border_color(gpui::transparent_black())
                        .group_drag_over::<ExternalPaths>("drop", |style| {
                            style.border_color(theme::accent()).bg(theme::accent_subtle())
                        }),
                ),
            )
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = button("open-file", "Open file", Kind::Primary, true)
            .child(hint(OPEN_KEYS, Kind::Primary))
            .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx)));
        // The other ways to start, each with its key.
        let way = |id: &'static str, what: &'static str, combo: &'static str| {
            control(div().id(id), ring(0., 10.))
                .h(px(36.))
                .px(px(10.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.))
                .rounded(r(round::ROW))
                .cursor_pointer()
                .text_color(theme::text_muted())
                .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                .active(|s| s.bg(theme::active()))
                .child(one_line(what))
                .child(keys(combo))
        };
        let ways = card()
            .w_full()
            .max_w(fs(320.))
            .p(px(4.))
            .child(
                way("paste", "Paste a copied image", PASTE_KEYS)
                    .on_click(cx.listener(|this, _, window, cx| this.paste_image(window, cx))),
            )
            .child(
                way("images-to-pdf", "Put images in one PDF", PDF_KEYS)
                    .on_click(cx.listener(|this, _, window, cx| this.images_to_pdf(window, cx))),
            )
            .child(
                way("show-shortcuts", "All shortcuts", "?")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(Page::Shortcuts, cx))),
            );
        let formats = div().text_size(fs(12.)).text_center().text_color(theme::text_faint()).child(FORMATS);
        let below = div().flex().flex_col().items_center().gap(px(16.)).child(ways).child(formats);
        kit::empty_state(
            LOGO,
            "Open an image",
            "Drop one anywhere in this window, or browse for it.",
            open,
            Some(below.into_any_element()),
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
            div()
                .flex()
                .gap(px(8.))
                .when_some(self.path.clone(), |d, path| {
                    d.child(
                        button("show-file", SHOW_IN_FOLDER, Kind::Plain, true)
                            .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
                    )
                })
                .child(
                    button("open-other", "Open another file", Kind::Primary, true)
                        .child(hint(OPEN_KEYS, Kind::Primary))
                        .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
                ),
        )
    }
}

/// What a transparent image stands on: squares in two quiet greys, so what is
/// see-through can be told from what is dark (or light).
fn paint_squares(window: &mut Window, image: Bounds<Pixels>) {
    const SIDE: f32 = 10.;
    let side = SIDE * window.scale_factor();
    window.paint_quad(fill(image, theme::squares().0));
    window.paint_quad(fill(image, checkerboard(theme::squares().1, side)));
}

/// The crop overlay: the image dimmed outside the crop, a thin frame with a
/// bracket at each corner and a bar on each edge, just outside it. The one
/// under the pointer (`at`) has the accent. `held` is how far a drag has come
/// in, 0 to 1: with it the rule of thirds shows, and more of what is cut off.
fn paint_crop(window: &mut Window, image: Bounds<Pixels>, crop: Rect, at: Option<Handle>, held: f32) {
    let b = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w.max(0.)), px(h.max(0.))));
    let (ix, iy) = (f32::from(image.origin.x), f32::from(image.origin.y));
    let (iw, ih) = (f32::from(image.size.width), f32::from(image.size.height));
    let shade = theme::crop_shade(held);
    window.paint_quad(fill(b(ix, iy, iw, crop.y - iy), shade));
    window.paint_quad(fill(b(ix, crop.bottom(), iw, iy + ih - crop.bottom()), shade));
    window.paint_quad(fill(b(ix, crop.y, crop.x - ix, crop.h), shade));
    window.paint_quad(fill(b(crop.right(), crop.y, ix + iw - crop.right(), crop.h), shade));

    if held > 0. {
        let guide = theme::crop_guide(held);
        for i in 1..3 {
            let t = i as f32 / 3.;
            window.paint_quad(fill(b(crop.x + crop.w * t, crop.y, 1., crop.h), guide));
            window.paint_quad(fill(b(crop.x, crop.y + crop.h * t, crop.w, 1.), guide));
        }
    }
    window.paint_quad(outline(b(crop.x, crop.y, crop.w, crop.h), theme::crop_frame(), BorderStyle::Solid));

    const THICK: f32 = 3.;
    // Shorter where the crop is small; the bars go first.
    let arm = |side: f32| (side / 3.).clamp(THICK * 2., 24.);
    let bar = |side: f32| if side < 90. { 0. } else { 26. };
    let (left, top, right, bottom) = (crop.x - THICK, crop.y - THICK, crop.right(), crop.bottom());
    let (cx, cy) = crop.center();
    let (aw, ah) = (arm(crop.w) + THICK, arm(crop.h));
    let (bw, bh) = (bar(crop.w), bar(crop.h));
    let marks = [
        (Handle::NW, b(left, top, aw, THICK)),
        (Handle::NW, b(left, crop.y, THICK, ah)),
        (Handle::NE, b(right + THICK - aw, top, aw, THICK)),
        (Handle::NE, b(right, crop.y, THICK, ah)),
        (Handle::SW, b(left, bottom, aw, THICK)),
        (Handle::SW, b(left, bottom - ah, THICK, ah)),
        (Handle::SE, b(right + THICK - aw, bottom, aw, THICK)),
        (Handle::SE, b(right, bottom - ah, THICK, ah)),
        (Handle::N, b(cx - bw / 2., top, bw, THICK)),
        (Handle::S, b(cx - bw / 2., bottom, bw, THICK)),
        (Handle::W, b(left, cy - bh / 2., THICK, bh)),
        (Handle::E, b(right, cy - bh / 2., THICK, bh)),
    ];
    let marks = marks.iter().filter(|(_, mark)| !mark.is_empty());
    // An edge of their own first, all round each shape: they have to stand out
    // on a white picture too.
    for (_, mark) in marks.clone() {
        window.paint_quad(fill(mark.dilate(px(1.)), theme::crop_edge()));
    }
    for (handle, mark) in marks {
        let color = if at == Some(*handle) { theme::crop_held() } else { theme::crop_mark() };
        window.paint_quad(fill(*mark, color));
    }
}
