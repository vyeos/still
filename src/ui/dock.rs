//! The controls along the bottom (browse, tools and view, or crop's own), and the
//! full-screen overlay where the title bar and they float over the image.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{prelude::*, *};

use crate::crop::Aspect;
use crate::document::Turn;
use crate::family::focus::{control, ring};
use crate::family::kit::{
    ISLAND_GAP, Kind, TITLEBAR_H, button, dock, group, icon_button, island, mono, segment, tip,
};
use crate::family::menu;
use crate::theme::{self, fs, r, round};
use crate::viewer::keys::{ACTUAL_KEYS, FIT_KEYS, ZOOM_IN_KEYS, ZOOM_OUT_KEYS};
use crate::viewer::typed::Number;
use crate::viewer::zoom::format_zoom;
use crate::viewer::{CropState, Viewer};

impl Viewer {
    /// Full screen: the title bar and the controls float over the image and fade
    /// out when the pointer rests.
    pub(crate) fn render_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let watch = self.watch_bounds(&self.top, cx);
        let name = (!self.title.is_empty()).then(|| self.render_name(cx));
        let edits = self.render_edits(false, window, cx);
        let actions = self.render_actions(cx);
        let top = div().absolute().flex().items_center().gap(px(8.));
        let top = if theme::islands() {
            top.top(px(ISLAND_GAP))
                .left(px(ISLAND_GAP))
                .right(px(ISLAND_GAP))
                .children(name.map(|name| island().min_w_0().max_w(relative(0.28)).child(name)))
                .children(edits.map(|edits| island().flex_none().child(edits)))
                .child(island().flex_none().ml_auto().child(actions))
        } else {
            top.top_0()
                .left_0()
                .right_0()
                .h(px(TITLEBAR_H))
                .px(px(8.))
                .occlude()
                .bg(theme::elevated())
                .children(name)
                .children(edits)
                .child(actions.flex_none().ml_auto())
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
        let mut groups = Vec::new();
        if let Some(crop) = self.crop {
            groups = self.crop_groups(crop, cx);
        } else {
            // An image that can't be shown has these too: the others in its folder are a step away.
            if let Some(index) = self.browsable() {
                groups.push(self.browse_group(index, cx).into_any_element());
            }
            if self.doc.is_some() {
                groups.push(self.tools_group(window, cx).into_any_element());
                groups.push(self.view_group(window, cx).into_any_element());
            } else if self.fullscreen {
                groups.push(group().child(self.fullscreen_button(cx)).into_any_element());
            }
        }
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

    fn browse_group(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let count = self.files.len().to_string();
        group()
            .child(
                icon_button("prev", "prev", false, true)
                    .tooltip(tip("Previous image", Some("Left")))
                    .on_click(cx.listener(|this, _, window, cx| this.step_file(-1, window, cx))),
            )
            .child(steady(format!("{} / {count}", index + 1), count.len() * 2 + 3))
            .child(
                icon_button("next", "next", false, true)
                    .tooltip(tip("Next image", Some("Right")))
                    .on_click(cx.listener(|this, _, window, cx| this.step_file(1, window, cx))),
            )
    }

    /// What is done to an image most, and a menu with the rest. As wide for
    /// every image, so stepping doesn't move Next from under the pointer: an
    /// animation has Pause where the others have Rotate left.
    fn tools_group(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let open = menu::is_open(window, cx);
        let first = match self.play_button(cx) {
            Some(play) => play,
            None => icon_button("rotate-ccw", "rotate-ccw", false, true)
                .tooltip(tip("Rotate left", Some("Shift R")))
                .on_click(cx.listener(|this, _, _, cx| this.turn(Turn::Left, cx))),
        };
        group()
            .child(first)
            .child(self.rotate_button(cx))
            .child(
                icon_button("crop", "crop", false, true)
                    .tooltip(tip("Crop", Some("C")))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_crop(cx))),
            )
            .child(
                icon_button("more", "more", false, true)
                    // It would come up over the menu.
                    .when(!open, |d| d.tooltip(tip("More", None)))
                    .on_click(cx.listener(|this, _, window, cx| this.show_more(window, cx)))
                    .child(self.watch_bounds(&self.more, cx)),
            )
    }

    fn rotate_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        icon_button("rotate-cw", "rotate", false, true)
            .tooltip(tip("Rotate right", Some("R")))
            .on_click(cx.listener(|this, _, _, cx| this.turn(Turn::Right, cx)))
    }

    /// For an animation.
    fn play_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let running = self.doc.as_ref()?.playing.as_ref()?.running();
        let (icon, what) = if running { ("pause", "Pause") } else { ("play", "Play") };
        Some(
            icon_button("play", icon, false, true)
                .tooltip(tip(what, Some("Space")))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_playing(cx))),
        )
    }

    fn view_group(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let now = self.layout_now(window);
        // One button for the two views there are: it goes to the other one.
        let (icon, what, keys, zoom) = if self.fitted() {
            ("actual-size", "Actual size", ACTUAL_KEYS, Some(1.))
        } else {
            ("fit", "Fit to window", FIT_KEYS, None)
        };
        // Small enough to be both at once.
        let same = zoom.is_some() && now.is_some_and(|l| (l.fit - 1.).abs() < 0.001);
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
            .child(icon_button("fit-or-actual", icon, false, !same).when(!same, |d| {
                d.tooltip(tip(what, Some(keys)))
                    .on_click(cx.listener(move |this, _, window, cx| this.zoom_to(zoom, None, window, cx)))
            }))
            .child(self.fullscreen_button(cx))
    }

    fn fullscreen_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (icon, what) =
            if self.fullscreen { ("fullscreen-exit", "Exit full screen") } else { ("fullscreen", "Full screen") };
        icon_button("fullscreen", icon, false, true)
            .tooltip(tip(what, Some("F")))
            .on_click(cx.listener(|_, _, window, _| window.toggle_fullscreen()))
    }

    /// Crop mode: turning the image under the frame, the aspect ratios, the
    /// crop's size and back to all of the image, then Cancel and Apply.
    fn crop_groups(&self, crop: CropState, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let size = self.doc.as_ref().map(|d| d.picture.size()).unwrap_or((1, 1));
        let (_, _, w, h) = crop.rect.pixels(size);
        let flippable = !matches!(crop.aspect, Aspect::Free | Aspect::Square);
        let changed = (w, h) != size || crop.aspect != Aspect::Free;

        let turns = group().child(self.rotate_button(cx)).child(
            icon_button("flip-h", "flip-h", false, true)
                .tooltip(tip("Flip horizontally", Some("H")))
                .on_click(cx.listener(|this, _, _, cx| this.turn(Turn::FlipH, cx))),
        );
        let aspects = group()
            .h(px(30.))
            .children(Aspect::ALL.iter().map(|&aspect| {
                segment(
                    SharedString::from(format!("aspect-{aspect:?}")),
                    aspect.label(crop.portrait),
                    crop.aspect == aspect,
                )
                .rounded(r(round::ROW))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let portrait = this.crop.is_some_and(|c| c.portrait);
                    this.set_aspect(aspect, portrait, cx);
                }))
            }))
            .child(
                icon_button("aspect-swap", "swap", false, flippable)
                    .tooltip(tip("Portrait / landscape", Some("X")))
                    .when(flippable, |d| d.on_click(cx.listener(|this, _, _, cx| this.swap_aspect(cx)))),
            );
        let digits = size.0.max(size.1).to_string().len();
        let side = |number, value: u32, what, keys, cx: &mut Context<Self>| {
            // The width a number of that many digits needs, so nothing moves while it changes.
            let room = fs(12. * 0.6 * digits as f32) + px(16.);
            self.typed_number(number, value.to_string(), room, tip(what, keys), cx)
        };
        let pixels = group()
            .h(px(30.))
            .child(side(Number::CropWidth, w, "Type a width", Some("S"), cx))
            .child(mono(12.).text_color(theme::text_faint()).child("×"))
            .child(side(Number::CropHeight, h, "Type a height", None, cx))
            .child(button("crop-reset", "Reset", Kind::Quiet, changed).when(changed, |d| {
                d.tooltip(tip("The whole image", Some("Backspace")))
                    .on_click(cx.listener(|this, _, _, cx| this.reset_crop(cx)))
            }));
        let answers = group()
            .child(
                button("crop-cancel", "Cancel", Kind::Quiet, true)
                    .tooltip(tip("Leave it as it is", Some("Esc")))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_crop(cx))),
            )
            .child(
                button("crop-apply", "Apply", Kind::Primary, true)
                    .tooltip(tip("Crop", Some("Enter")))
                    .on_click(cx.listener(|this, _, _, cx| this.apply_crop(cx))),
            );
        [turns, aspects, pixels, answers].map(IntoElement::into_any_element).into()
    }

    /// The zoom level; click it to type one.
    fn render_zoom_level(&self, zoom: Option<f32>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let text = zoom.map(format_zoom).unwrap_or_else(|| "–".into());
        self.typed_number(Number::Zoom, text, fs(56.), tip("Set zoom level", None), cx)
    }

    /// A number that a click makes one to type in. Typing shows the text
    /// selected at first (the next key replaces it), then a caret after it.
    fn typed_number(
        &self,
        number: Number,
        text: String,
        width: Pixels,
        tip: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let field = mono(12.)
            .id(("number", number as usize))
            .w(width)
            .h(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(r(round::ROW))
            .border_1();

        match self.typed.as_ref().filter(|t| t.number == number) {
            Some(typed) => field
                .bg(theme::fill())
                .border_color(theme::accent())
                .text_color(theme::text())
                .cursor(CursorStyle::IBeam)
                // Clicking anywhere else applies what was typed.
                .on_mouse_down_out(cx.listener(|this, _, window, cx| this.commit_typed(window, cx)))
                .child(
                    div().when(typed.fresh, |d| d.bg(theme::accent_subtle()).rounded(r(3.))).child(typed.text.clone()),
                )
                .when(!typed.fresh, |d| d.child(div().w(px(1.)).h(fs(14.)).bg(theme::accent())))
                .when(number == Number::Zoom, |d| d.child(div().text_color(theme::text_faint()).child("%")))
                .into_any_element(),
            None => control(field, ring(1., 0.))
                .border_color(gpui::transparent_black())
                .text_color(theme::text_muted())
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, window, cx| this.begin_typing(number, window, cx)))
                .child(text)
                .into_any_element(),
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
