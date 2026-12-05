//! The unsaved-edits dialog, drawn by Still over the whole window in place of
//! the system's message box, so it looks like the rest of the app.

use gpui::{prelude::*, *};

use super::widgets::{ghost_button, label, primary_button};
use crate::theme;
use crate::viewer::{LeaveAnswer, Viewer};

impl Viewer {
    pub(crate) fn render_leave_dialog(&self, name: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        let answer = |answer: LeaveAnswer| cx.listener(move |this, _, window, cx| this.answer_leave(answer, window, cx));

        div()
            .id("leave-scrim")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::scrim())
            // Modal: nothing under it takes clicks, drags or the wheel.
            .occlude()
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("leave-dialog")
                    .w(px(440.))
                    .max_w(relative(0.9))
                    .flex()
                    .flex_col()
                    .bg(theme::elevated())
                    .border_1()
                    .border_color(theme::border_strong())
                    .rounded(px(4.))
                    .shadow_lg()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .px(px(20.))
                            .pt(px(18.))
                            .pb(px(16.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .text_color(theme::accent())
                                    .child(svg().path("icons/alert.svg").size(px(14.)).text_color(theme::accent()))
                                    .child(label("Unsaved edits")),
                            )
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("Save your edits to {name}?")),
                            )
                            .child(
                                div()
                                    .text_color(theme::text_muted())
                                    .child("Rotations and crops you haven't saved are lost if you leave this image."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(20.))
                            .py(px(14.))
                            .border_t_1()
                            .border_color(theme::border())
                            .child(ghost_button("leave-discard", "Don't save", None).on_click(answer(LeaveAnswer::Discard)))
                            .child(div().flex_1())
                            .child(ghost_button("leave-cancel", "Cancel", Some("Esc")).on_click(answer(LeaveAnswer::Cancel)))
                            .child(ghost_button("leave-save-as", "Save as…", None).on_click(answer(LeaveAnswer::SaveAs)))
                            .child(
                                primary_button("leave-save", "save", "Save", Some("Enter"))
                                    .on_click(answer(LeaveAnswer::Save)),
                            ),
                    ),
            )
    }
}
