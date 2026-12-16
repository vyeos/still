//! The bar under the image (view controls, or crop controls in crop mode), and
//! the full-screen overlay where the title and bar float over the image.

use std::time::Duration;

use gpui::{prelude::*, *};

use super::widgets::{self, bar_button, brand_mark, ghost_button, icon_button, label, primary_button, tip};
use crate::crop::Aspect;
use crate::document::Turn;
use crate::theme::{self, MONO_FONT};
use crate::viewer::keys::{ACTUAL_KEYS, FIT_KEYS, REDO_KEYS, SAVE_AS_KEYS, SAVE_KEYS, UNDO_KEYS, ZOOM_IN_KEYS, ZOOM_OUT_KEYS};
use crate::viewer::zoom::format_zoom;
use crate::viewer::{CropState, Viewer};

impl Viewer {
    /// Full screen: the bars float over the image and fade out when the pointer rests.
    pub(crate) fn render_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.chrome_visible;
        let animation = || Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint());

        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .h(px(40.))
                    .bg(theme::scrim())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(brand_mark())
                    .child(self.render_name(cx))
                    .with_animation(("top-chrome", self.chrome_gen), animation(), move |el, t| {
                        el.opacity(if visible { t } else { 1. - t })
                    }),
            )
            .child(
                div()
                    .id("bottom-chrome")
                    .occlude()
                    .on_hover(cx.listener(|this, hovered: &bool, _, _| this.controls_hovered = *hovered))
                    .child(self.render_bottom_bar(window, cx))
                    .with_animation(("bottom-chrome", self.chrome_gen), animation(), move |el, t| {
                        el.opacity(if visible { t } else { 1. - t })
                    }),
            )
    }

    pub(crate) fn render_bottom_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.crop {
            Some(crop) => self.render_crop_bar(crop, cx).into_any_element(),
            None => self.render_view_bar(window, cx).into_any_element(),
        }
    }

    /// Crop mode: aspect ratios on the left, the crop size, then Cancel and Apply.
    fn render_crop_bar(&mut self, crop: CropState, cx: &mut Context<Self>) -> impl IntoElement {
        let size = self.doc.as_ref().map(|d| d.picture.size()).unwrap_or((1, 1));
        let (_, _, w, h) = crop.rect.pixels(size);
        let flippable = !matches!(crop.aspect, Aspect::Free | Aspect::Square);

        let crop_controls = bar_group()
            .child(label("Crop").text_color(theme::accent()).mr(px(10.)))
            .children(Aspect::ALL.iter().map(|&aspect| {
                widgets::chip(
                    SharedString::from(format!("aspect-{aspect:?}")),
                    aspect.label(crop.portrait),
                    crop.aspect == aspect,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let portrait = this.crop.map_or(false, |c| c.portrait);
                    this.set_aspect(aspect, portrait, cx);
                }))
            }))
            .child(
                icon_button("aspect-swap", "swap", false, flippable)
                    .tooltip(tip("Portrait / landscape", Some("X")))
                    .when(flippable, |d| d.on_click(cx.listener(|this, _, _, cx| this.swap_aspect(cx)))),
            )
            .child(
                div()
                    .ml(px(12.))
                    .font_family(MONO_FONT)
                    .text_size(px(12.))
                    .text_color(theme::text())
                    .child(format!("{w} × {h}")),
            );
        let buttons = bar_group()
            .gap(px(8.))
            .child(
                ghost_button("crop-cancel", "Cancel", Some("Esc"))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_crop(cx))),
            )
            .child(
                primary_button("crop-apply", "check", "Apply", Some("Enter"))
                    .on_click(cx.listener(|this, _, _, cx| this.apply_crop(cx))),
            );
        self.bar(crop_controls, buttons).px(px(12.))
    }

    fn render_view_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.doc.is_some();
        let now = self.layout_now(window);
        let fit_mode = self.fitted();
        let actual = ready && now.is_some_and(|l| (self.zoom_goal(&l) - 1.).abs() < 0.001);
        let index = self.file_index().filter(|_| self.files.len() > 1);
        let browsable = index.is_some();
        let edited = self.doc.as_ref().is_some_and(|d| d.edited());
        let redoable = self.doc.as_ref().is_some_and(|d| !d.undone.is_empty());

        let edit_controls = bar_group()
            .child(
                icon_button("prev", "prev", false, browsable)
                    .tooltip(tip("Previous image", Some("Left")))
                    .on_click(cx.listener(|this, _, window, cx| this.step_file(-1, window, cx))),
            )
            .child(
                icon_button("next", "next", false, browsable)
                    .tooltip(tip("Next image", Some("Right")))
                    .on_click(cx.listener(|this, _, window, cx| this.step_file(1, window, cx))),
            )
            .when_some(index, |d, i| {
                d.child(
                    div()
                        .ml(px(6.))
                        .font_family(MONO_FONT)
                        .text_size(px(12.))
                        .text_color(theme::text_faint())
                        .child(format!("{} / {}", i + 1, self.files.len())),
                )
            })
            .child(div().ml(px(8.)).mr(px(6.)).w(px(1.)).h(px(16.)).bg(theme::border()))
            .child(
                icon_button("rotate-ccw", "rotate-ccw", false, ready)
                    .tooltip(tip("Rotate left", Some("Shift R")))
                    .on_click(cx.listener(|this, _, _, cx| this.turn(Turn::Left, cx))),
            )
            .child(
                icon_button("rotate-cw", "rotate", false, ready)
                    .tooltip(tip("Rotate right", Some("R")))
                    .on_click(cx.listener(|this, _, _, cx| this.turn(Turn::Right, cx))),
            )
            .child(
                icon_button("flip-h", "flip-h", false, ready)
                    .tooltip(tip("Flip horizontally", Some("H")))
                    .on_click(cx.listener(|this, _, _, cx| this.turn(Turn::FlipH, cx))),
            )
            .child(
                icon_button("flip-v", "flip-v", false, ready)
                    .tooltip(tip("Flip vertically", Some("V")))
                    .on_click(cx.listener(|this, _, _, cx| this.turn(Turn::FlipV, cx))),
            )
            .child(
                icon_button("crop", "crop", false, ready)
                    .tooltip(tip("Crop", Some("C")))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_crop(cx))),
            )
            .child(
                icon_button("undo", "undo", false, edited)
                    .tooltip(tip("Undo", Some(UNDO_KEYS)))
                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
            )
            .child(
                icon_button("redo", "redo", false, redoable)
                    .tooltip(tip("Redo", Some(REDO_KEYS)))
                    .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
            )
            .child(div().ml(px(6.)).mr(px(6.)).w(px(1.)).h(px(16.)).bg(theme::border()))
            .child(
                bar_button("save", "Save", true, edited)
                    .when(edited, |d| {
                        d.tooltip(tip("Save over the file", Some(SAVE_KEYS)))
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
                    })
                    .when(!edited, |d| d.tooltip(tip("No edits to save", None))),
            )
            .child(
                bar_button("save-as", "Save as…", false, ready)
                    .ml(px(4.))
                    .when(ready, |d| {
                        d.tooltip(tip("Save as a new file", Some(SAVE_AS_KEYS)))
                            .on_click(cx.listener(|this, _, window, cx| this.save_as(window, cx)))
                    }),
            );
        let view_controls = bar_group()
            .child(
                icon_button("zoom-out", "zoom-out", false, ready)
                    .tooltip(tip("Zoom out", Some(ZOOM_OUT_KEYS)))
                    .on_click(cx.listener(|this, _, window, cx| this.step_zoom(-1, window, cx))),
            )
            .child(self.render_zoom_level(now.map(|l| l.zoom), ready, cx))
            .child(
                icon_button("zoom-in", "zoom-in", false, ready)
                    .tooltip(tip("Zoom in", Some(ZOOM_IN_KEYS)))
                    .on_click(cx.listener(|this, _, window, cx| this.step_zoom(1, window, cx))),
            )
            .child(
                icon_button("actual-size", "actual-size", actual, ready)
                    .tooltip(tip("Actual size", Some(ACTUAL_KEYS)))
                    .on_click(cx.listener(|this, _, window, cx| this.zoom_to(Some(1.), None, window, cx))),
            )
            .child(
                icon_button("fit", "fit", ready && fit_mode, ready)
                    .tooltip(tip("Fit to window", Some(FIT_KEYS)))
                    .on_click(cx.listener(|this, _, window, cx| this.zoom_to(None, None, window, cx))),
            )
            .child(div().w(px(6.)))
            .child(
                icon_button("fullscreen", if self.fullscreen { "fullscreen-exit" } else { "fullscreen" }, false, true)
                    .tooltip(tip(if self.fullscreen { "Exit full screen" } else { "Full screen" }, Some("F")))
                    .on_click(cx.listener(|_, _, window, _| window.toggle_fullscreen())),
            );
        self.bar(edit_controls, view_controls).px(px(8.))
    }

    /// The bar itself: `left` and `right` at either end of one row or, in a
    /// window too narrow for both, `right` on a second row below.
    fn bar(&self, left: Div, right: Div) -> Div {
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .bg(if self.fullscreen { theme::scrim() } else { theme::chrome() })
            .border_t_1()
            .border_color(theme::border())
            .child(left)
            .child(right.ml_auto())
    }

    /// The zoom level; click it to type one. Typing shows the text selected at
    /// first (the next key replaces it), then a caret after it.
    fn render_zoom_level(&self, zoom: Option<f32>, ready: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let field = div()
            .id("zoom-level")
            .w(px(64.))
            .h(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .font_family(MONO_FONT)
            .text_size(px(12.));

        match (&self.zoom_entry, ready) {
            (Some(entry), true) => field
                .bg(theme::stage())
                .border_1()
                .border_color(theme::accent())
                .text_color(theme::text())
                .cursor(CursorStyle::IBeam)
                // Clicking anywhere else applies what was typed.
                .on_mouse_down_out(cx.listener(|this, _, window, cx| this.commit_zoom_entry(window, cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .when(entry.fresh, |d| d.bg(theme::accent_subtle()).rounded(px(2.)))
                                .child(entry.text.clone()),
                        )
                        .when(!entry.fresh, |d| d.child(div().w(px(1.)).h(px(14.)).bg(theme::accent())))
                        .child(div().text_color(theme::text_faint()).child("%")),
                )
                .into_any_element(),
            _ => field
                .text_color(if ready { theme::text_muted() } else { theme::text_faint() })
                .when(ready, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                        .tooltip(tip("Set zoom level", None))
                        .on_click(cx.listener(|this, _, window, cx| this.begin_zoom_entry(window, cx)))
                })
                .child(zoom.map(format_zoom).unwrap_or_else(|| "–".into()))
                .into_any_element(),
        }
    }
}

/// Controls that stay together on one row of the bar.
fn bar_group() -> Div {
    div().flex_none().h(px(43.)).flex().items_center().gap(px(2.))
}
