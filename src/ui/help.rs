//! The keyboard shortcuts panel, docked to the right of the stage.

use gpui::{prelude::*, *};

use super::widgets::{icon_button, kbd, label};
use crate::theme;
use crate::viewer::Viewer;
use crate::viewer::keys::SHORTCUTS;

impl Viewer {
    pub(crate) fn render_help(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("help-scrim")
            .absolute()
            .inset_0()
            .bg(theme::scrim())
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| this.close_help(cx)))
            .child(
                div()
                    .id("help-panel")
                    .absolute()
                    .top(px(16.))
                    .bottom(px(16.))
                    .right(px(16.))
                    .w(px(340.))
                    .flex()
                    .flex_col()
                    .bg(theme::elevated())
                    .border_1()
                    .border_color(theme::border_strong())
                    .rounded(px(4.))
                    .overflow_y_scroll()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .px(px(16.))
                            .h(px(44.))
                            .border_b_1()
                            .border_color(theme::border())
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Keyboard shortcuts"))
                            .child(
                                icon_button("help-close", "close", false, true)
                                    .on_click(cx.listener(|this, _, _, cx| this.close_help(cx))),
                            ),
                    )
                    .children(SHORTCUTS.iter().map(|(group, rows)| {
                        div()
                            .flex_none()
                            .px(px(16.))
                            .py(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(label(group).text_color(theme::text_faint()))
                            .children(rows.iter().map(|(keys, what)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().text_color(theme::text_muted()).child(*what))
                                    .child(kbd(keys))
                            }))
                    })),
            )
    }
}
