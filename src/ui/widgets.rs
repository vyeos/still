//! Small building blocks shared by the UI regions: buttons, labels, keys, tooltips.
//! Sizes and radii follow docs/DESIGN.md.

use std::time::Duration;

use gpui::{prelude::*, *};

use crate::assets::MARKS;
use crate::theme::{self, MONO_FONT, UI_FONT};

/// The app icon beside the title, 16 px, drawn for the display's scale so it
/// stays sharp.
pub fn brand_mark() -> impl IntoElement {
    img(|window: &mut Window, cx: &mut App| {
        let wanted = 16. * window.scale_factor();
        let (_, path) = MARKS.iter().find(|(size, _)| *size as f32 >= wanted - 0.5).or(MARKS.last())?;
        window.use_asset::<ImgResourceLoader>(&Resource::Embedded((*path).into()), cx)
    })
    .flex_none()
    .size(px(16.))
}

/// Small label in tracked capitals. GPUI has no letter spacing, so each letter is its own box.
pub fn label(text: &str) -> Div {
    div()
        .flex()
        .gap(px(6.))
        .font_family(UI_FONT)
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .children(text.to_uppercase().split(' ').map(|word| {
            div().flex().gap(px(1.5)).children(word.chars().map(|c| div().child(c.to_string())))
        }))
}

/// A 30 px square button with a 16 px icon. `highlighted` marks it as on.
pub fn icon_button(id: impl Into<ElementId>, icon: &'static str, highlighted: bool, enabled: bool) -> Stateful<Div> {
    let id = id.into();
    let group = SharedString::from(format!("{id}"));
    let color = if highlighted { theme::accent() } else { theme::text_muted() };
    div()
        .id(id)
        .group(group.clone())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(30.))
        .rounded(px(3.))
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(theme::hover())).active(|s| s.bg(theme::active())))
        .when(!enabled, |d| d.opacity(0.35))
        .child(
            svg()
                .path(format!("icons/{icon}.svg"))
                .size(px(16.))
                .text_color(color)
                .when(enabled, |s| {
                    s.group_hover(group, move |s| {
                        s.text_color(if highlighted { theme::accent_hover() } else { theme::text() })
                    })
                }),
        )
}

pub fn primary_button(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    key: Option<&'static str>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(3.))
        .bg(theme::accent())
        .text_color(theme::on_accent())
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(|s| s.bg(theme::accent_hover()))
        .active(|s| s.opacity(0.9))
        .child(svg().path(format!("icons/{icon}.svg")).size(px(15.)).text_color(theme::on_accent()))
        .child(label)
        .when_some(key, |d, key| {
            d.child(
                div()
                    .ml(px(4.))
                    .font_family(MONO_FONT)
                    .text_size(px(11.))
                    .text_color(theme::on_accent().opacity(0.6))
                    .child(key),
            )
        })
}

pub fn ghost_button(id: &'static str, label: &'static str, key: Option<&'static str>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(3.))
        .border_1()
        .border_color(theme::border_strong())
        .text_color(theme::text())
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::active()))
        .child(label)
        .when_some(key, |d, key| {
            d.child(div().font_family(MONO_FONT).text_size(px(11.)).text_color(theme::text_faint()).child(key))
        })
}

/// A text button sized for the control bar (28 px). `primary` fills it with the
/// accent, for the one action the bar is waiting on (saving unsaved edits).
pub fn bar_button(id: &'static str, text: &'static str, primary: bool, enabled: bool) -> Stateful<Div> {
    let filled = primary && enabled;
    div()
        .id(id)
        .flex_none()
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(3.))
        .font_weight(FontWeight::MEDIUM)
        .when(filled, |d| {
            d.bg(theme::accent())
                .text_color(theme::on_accent())
                .cursor_pointer()
                .hover(|s| s.bg(theme::accent_hover()))
                .active(|s| s.opacity(0.9))
        })
        .when(!filled, |d| {
            d.text_color(theme::text_muted())
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                        .active(|s| s.bg(theme::active()))
                })
                .when(!enabled, |d| d.opacity(0.35))
        })
        .child(text)
}

/// A compact toggle in a row of choices (crop aspect ratios).
pub fn chip(id: impl Into<ElementId>, text: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(26.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(2.))
        .cursor_pointer()
        .font_family(MONO_FONT)
        .text_size(px(12.))
        .text_color(if selected { theme::accent() } else { theme::text_muted() })
        .when(selected, |d| d.bg(theme::accent_subtle()))
        .when(!selected, |d| d.hover(|s| s.bg(theme::hover()).text_color(theme::text())))
        .child(text.into())
}

pub fn kbd(keys: &str) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(6.))
        .h(px(20.))
        .flex()
        .items_center()
        .rounded(px(2.))
        .bg(theme::chrome())
        .border_1()
        .border_color(theme::border_strong())
        .font_family(MONO_FONT)
        .text_size(px(11.))
        .text_color(theme::text_muted())
        .child(keys.to_string())
}

/// Short on-screen message in the top-left corner of the stage.
pub fn osd(text: SharedString, generation: usize) -> impl IntoElement {
    div()
        .absolute()
        .top(px(16.))
        .left(px(16.))
        .px(px(10.))
        .py(px(6.))
        .rounded(px(3.))
        .bg(theme::scrim())
        .border_1()
        .border_color(theme::border())
        .font_family(MONO_FONT)
        .text_size(px(12.))
        .text_color(theme::text())
        .child(text)
        .with_animation(
            ("osd", generation),
            Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()),
            |el, t| el.opacity(t).mt(px(-4.0 * (1.0 - t))),
        )
}

/// One indeterminate loading line along the top edge of the stage.
pub fn loading_line() -> impl IntoElement {
    div().absolute().top_0().left_0().right_0().h(px(2.)).overflow_hidden().child(
        div().absolute().top_0().h_full().w(relative(0.28)).bg(theme::accent()).with_animation(
            "loading-bar",
            Animation::new(Duration::from_millis(1100)).repeat().with_easing(ease_in_out),
            |el, t| el.left(relative(-0.28 + 1.28 * t)),
        ),
    )
}

struct Tip {
    label: SharedString,
    key: Option<SharedString>,
}

impl Render for Tip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(8.))
            .pr(px(if self.key.is_some() { 4. } else { 8. }))
            .py(px(4.))
            .bg(theme::elevated())
            .border_1()
            .border_color(theme::border_strong())
            .rounded(px(3.))
            .font_family(UI_FONT)
            .text_size(px(13.))
            .text_color(theme::text())
            .child(self.label.clone())
            .when_some(self.key.clone(), |d, key| d.child(kbd(&key)))
    }
}

/// Tooltip naming an action and its shortcut.
pub fn tip(
    label: impl Into<SharedString>,
    key: Option<&'static str>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label = label.into();
    move |_, cx| {
        let tip = Tip { label: label.clone(), key: key.map(SharedString::from) };
        cx.new(|_| tip).into()
    }
}
