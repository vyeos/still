//! The controls along the bottom (browse, edit and view, or crop's own), and the
//! full-screen overlay where the title bar and they float over the image.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{prelude::*, *};

use crate::crop::Aspect;
use crate::document::Turn;
use crate::family::focus::{control, ring};
use crate::family::kit::{
    ISLAND_GAP, Kind, TITLEBAR_H, button, chip, divider, dock, group, hint, icon_button, island, mono, tip,
};
use crate::theme::{self, fs, r};
use crate::viewer::keys::{
    ACTUAL_KEYS, FIT_KEYS, REDO_KEYS, SAVE_AS_KEYS, SAVE_KEYS, UNDO_KEYS, ZOOM_IN_KEYS, ZOOM_OUT_KEYS,
};
use crate::viewer::zoom::format_zoom;
use crate::viewer::{CropState, Viewer};

impl Viewer {
    /// Full screen: the title bar and the controls float over the image and fade
    /// out when the pointer rests.
    pub(crate) fn render_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let watch = self.watch_bounds(&self.top, cx);
        let name = self.render_name(cx);
        let actions = self.render_actions(cx);
        let top = div().absolute().flex().items_center().justify_between();
        let top = if theme::islands() {
            top.top(px(ISLAND_GAP))
                .left(px(ISLAND_GAP))
                .right(px(ISLAND_GAP))
                .child(island().min_w_0().max_w(relative(0.28)).child(name))
                .child(island().child(actions))
        } else {
            top.top_0()
                .left_0()
                .right_0()
                .h(px(TITLEBAR_H))
                .px(px(8.))
                .gap(px(20.))
                .occlude()
                .bg(theme::elevated())
                .border_b_1()
                .border_color(theme::border())
                .child(name)
                .child(actions)
        };
        let dock = self.render_dock(window, cx);
        div()
            .absolute()
            .inset_0()
            .child(self.fade("top-chrome", top.child(watch)))
            .when_some(dock, |d, dock| d.child(self.fade("bottom-chrome", dock)))
    }

    /// Shows or hides something that floats in full screen.
    fn fade(&self, id: &'static str, el: Div) -> AnyElement {
        let visible = self.chrome_visible;
        if theme::still() {
            return el.opacity(if visible { 1. } else { 0. }).into_any_element();
        }
        let animation = Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint());
        el.with_animation((id, self.chrome_gen), animation, move |el, t| el.opacity(if visible { t } else { 1. - t }))
            .into_any_element()
    }

    /// Keeps `bounds` at where its parent was laid out this frame, in time for
    /// the image to be painted around it. What was worked out before that (the
    /// zoom level shown) catches up on a frame of its own.
    pub(super) fn watch_bounds(
        &self,
        bounds: &Rc<Cell<Bounds<Pixels>>>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let cell = bounds.clone();
        let viewer = cx.entity().downgrade();
        canvas(
            move |now, _, cx| {
                if cell.replace(now) != now {
                    cx.defer(move |cx| {
                        viewer.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// The controls that can do something now, as the theme has them; `None`
    /// when there are none.
    pub(crate) fn render_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let groups = match self.crop {
            Some(crop) => self.crop_groups(crop, cx),
            None if self.doc.is_some() => vec![
                self.browse_group(cx).into_any_element(),
                self.edit_group(cx).into_any_element(),
                self.view_group(window, cx).into_any_element(),
            ],
            // An image that can't be shown: the others in its folder are a step away.
            None => {
                let mut groups = Vec::new();
                if self.browsable().is_some() {
                    groups.push(self.browse_group(cx).into_any_element());
                }
                if self.fullscreen {
                    groups.push(group().child(self.fullscreen_button(cx)).into_any_element());
                }
                groups
            }
        };
        let floats = self.fullscreen || theme::islands();
        if groups.is_empty() || !floats {
            self.dock.set(Bounds::default());
        }
        (!groups.is_empty())
            .then(|| dock(groups, self.fullscreen).when(floats, |d| d.child(self.watch_bounds(&self.dock, cx))))
    }

    /// The place of the open file in its folder, when there are others.
    fn browsable(&self) -> Option<usize> {
        self.file_index().filter(|_| self.files.len() > 1)
    }

    fn browse_group(&self, cx: &mut Context<Self>) -> Div {
        let index = self.browsable();
        let on = index.is_some();
        group()
            .child(
                icon_button("prev", "prev", false, on)
                    .tooltip(tip("Previous image", Some("Left")))
                    .on_click(cx.listener(|this, _, window, cx| this.step_file(-1, window, cx))),
            )
            .when_some(index, |d, i| {
                let count = self.files.len().to_string();
                d.child(steady(format!("{} / {count}", i + 1), count.len() * 2 + 3))
            })
            .child(
                icon_button("next", "next", false, on)
                    .tooltip(tip("Next image", Some("Right")))
                    .on_click(cx.listener(|this, _, window, cx| this.step_file(1, window, cx))),
            )
    }

    fn edit_group(&self, cx: &mut Context<Self>) -> Div {
        let edited = self.unsaved();
        let undoable = !self.deleted.is_empty() || self.doc.as_ref().is_some_and(|d| !d.history.is_empty());
        let redoable = self.doc.as_ref().is_some_and(|d| !d.undone.is_empty());
        group()
            .child(
                icon_button("rotate-ccw", "rotate-ccw", false, true)
                    .tooltip(tip("Rotate left", Some("Shift R")))
                    .on_click(cx.listener(|this, _, _, cx| this.turn(Turn::Left, cx))),
            )
            .child(
                icon_button("rotate-cw", "rotate", false, true)
                    .tooltip(tip("Rotate right", Some("R")))
                    .on_click(cx.listener(|this, _, _, cx| this.turn(Turn::Right, cx))),
            )
            .child(
                icon_button("flip-h", "flip-h", false, true)
                    .tooltip(tip("Flip horizontally", Some("H")))
                    .on_click(cx.listener(|this, _, _, cx| this.turn(Turn::FlipH, cx))),
            )
            .child(
                icon_button("flip-v", "flip-v", false, true)
                    .tooltip(tip("Flip vertically", Some("V")))
                    .on_click(cx.listener(|this, _, _, cx| this.turn(Turn::FlipV, cx))),
            )
            .child(
                icon_button("crop", "crop", false, true)
                    .tooltip(tip("Crop", Some("C")))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_crop(cx))),
            )
            .child(
                icon_button("undo", "undo", false, undoable)
                    .tooltip(tip("Undo", Some(UNDO_KEYS)))
                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
            )
            .child(
                icon_button("redo", "redo", false, redoable)
                    .tooltip(tip("Redo", Some(REDO_KEYS)))
                    .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
            )
            .child(divider())
            .child(
                // As wide filled as not, so an edit doesn't move what is beside it.
                button("save", "Save", if edited { Kind::Primary } else { Kind::Quiet }, edited)
                    .px(px(10.))
                    .when(edited, |d| {
                        d.tooltip(tip("Save over the file", Some(SAVE_KEYS)))
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
                    })
                    .when(!edited, |d| d.tooltip(tip("No edits to save", None))),
            )
            .child(
                button("save-as", "Save as…", Kind::Quiet, true)
                    .tooltip(tip("Save as a new file", Some(SAVE_AS_KEYS)))
                    .on_click(cx.listener(|this, _, window, cx| this.save_as(window, cx))),
            )
    }

    fn view_group(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let now = self.layout_now(window);
        let actual = now.is_some_and(|l| (self.zoom_goal(&l) - 1.).abs() < 0.001);
        group()
            .child(
                icon_button("zoom-out", "zoom-out", false, true)
                    .tooltip(tip("Zoom out", Some(ZOOM_OUT_KEYS)))
                    .on_click(cx.listener(|this, _, window, cx| this.step_zoom(-1, window, cx))),
            )
            .child(self.render_zoom_level(now.map(|l| l.zoom), cx))
            .child(
                icon_button("zoom-in", "zoom-in", false, true)
                    .tooltip(tip("Zoom in", Some(ZOOM_IN_KEYS)))
                    .on_click(cx.listener(|this, _, window, cx| this.step_zoom(1, window, cx))),
            )
            .child(
                icon_button("actual-size", "actual-size", actual, true)
                    .tooltip(tip("Actual size", Some(ACTUAL_KEYS)))
                    .on_click(cx.listener(|this, _, window, cx| this.zoom_to(Some(1.), None, window, cx))),
            )
            .child(
                icon_button("fit", "fit", self.fitted(), true)
                    .tooltip(tip("Fit to window", Some(FIT_KEYS)))
                    .on_click(cx.listener(|this, _, window, cx| this.zoom_to(None, None, window, cx))),
            )
            .children(self.play_button(cx))
            .child(self.fullscreen_button(cx))
    }

    /// For an animation.
    fn play_button(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let running = self.doc.as_ref()?.playing.as_ref()?.running();
        let (icon, what) = if running { ("pause", "Pause") } else { ("play", "Play") };
        Some(
            icon_button("play", icon, false, true)
                .tooltip(tip(what, Some("Space")))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_playing(cx))),
        )
    }

    fn fullscreen_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (icon, what) =
            if self.fullscreen { ("fullscreen-exit", "Exit full screen") } else { ("fullscreen", "Full screen") };
        icon_button("fullscreen", icon, false, true)
            .tooltip(tip(what, Some("F")))
            .on_click(cx.listener(|_, _, window, _| window.toggle_fullscreen()))
    }

    /// Crop mode: the aspect ratios, the crop's size, then Cancel and Apply.
    fn crop_groups(&self, crop: CropState, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let size = self.doc.as_ref().map(|d| d.picture.size()).unwrap_or((1, 1));
        let (_, _, w, h) = crop.rect.pixels(size);
        let flippable = !matches!(crop.aspect, Aspect::Free | Aspect::Square);

        let aspects = group()
            .children(Aspect::ALL.iter().map(|&aspect| {
                chip(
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
            );
        let whole = format!("{} × {}", size.0, size.1);
        let pixels = group().h(px(30.)).child(steady(format!("{w} × {h}"), whole.chars().count()));
        let answers = group()
            .gap(px(6.))
            .child(
                button("crop-cancel", "Cancel", Kind::Quiet, true)
                    .child(hint("Esc", Kind::Quiet))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_crop(cx))),
            )
            .child(
                button("crop-apply", "Apply", Kind::Primary, true)
                    .child(hint("Enter", Kind::Primary))
                    .on_click(cx.listener(|this, _, _, cx| this.apply_crop(cx))),
            );
        vec![aspects.into_any_element(), pixels.into_any_element(), answers.into_any_element()]
    }

    /// The zoom level; click it to type one. Typing shows the text selected at
    /// first (the next key replaces it), then a caret after it.
    fn render_zoom_level(&self, zoom: Option<f32>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let field = mono(12.)
            .id("zoom-level")
            .w(fs(56.))
            .h(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(r(theme::round::ROW))
            .border_1();

        match &self.zoom_entry {
            Some(entry) => field
                .bg(theme::fill())
                .border_color(theme::accent())
                .text_color(theme::text())
                .cursor(CursorStyle::IBeam)
                // Clicking anywhere else applies what was typed.
                .on_mouse_down_out(cx.listener(|this, _, window, cx| this.commit_zoom_entry(window, cx)))
                .child(
                    div().when(entry.fresh, |d| d.bg(theme::accent_subtle()).rounded(r(3.))).child(entry.text.clone()),
                )
                .when(!entry.fresh, |d| d.child(div().w(px(1.)).h(fs(14.)).bg(theme::accent())))
                .child(div().text_color(theme::text_faint()).child("%")),
            None => control(field, ring(1., 0.))
                .border_color(gpui::transparent_black())
                .text_color(theme::text_muted())
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                .tooltip(tip("Set zoom level", None))
                .on_click(cx.listener(|this, _, window, cx| this.begin_zoom_entry(window, cx)))
                .child(zoom.map(format_zoom).unwrap_or_else(|| "–".into())),
        }
    }
}

/// A number in the middle of room for `chars` characters, so what is beside it
/// stays put as it changes.
fn steady(text: String, chars: usize) -> Div {
    mono(12.)
        .px(px(6.))
        .min_w(fs(12. * 0.6 * chars as f32) + px(12.))
        .flex()
        .justify_center()
        .whitespace_nowrap()
        .text_color(theme::text_muted())
        .child(text)
}
