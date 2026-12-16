//! The unsaved-edits dialog, drawn by Still over the whole window in place of
//! the system's message box, so it looks like the rest of the app.

use gpui::{prelude::*, *};

use crate::family::kit::{Kind, button, dialog, dialog_layer, dialog_title, hint};
use crate::theme::{self, fs};
use crate::viewer::{LeaveAnswer, Viewer};

impl Viewer {
    pub(crate) fn render_leave_dialog(&self, name: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        let answer = |answer: LeaveAnswer| cx.listener(move |this, _, window, cx| this.answer_leave(answer, window, cx));

        let stay = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(
                button("leave-cancel", "Cancel", Kind::Plain, true)
                    .child(hint("Esc", Kind::Plain))
                    .on_click(answer(LeaveAnswer::Cancel)),
            )
            .child(button("leave-save-as", "Save as…", Kind::Plain, true).on_click(answer(LeaveAnswer::SaveAs)))
            .child(
                button("leave-save", "Save", Kind::Primary, true)
                    .child(hint("Enter", Kind::Primary))
                    .on_click(answer(LeaveAnswer::Save)),
            );
        // The one that loses something stands apart from the others.
        let discard = button("leave-discard", "Don't save", Kind::Plain, true).on_click(answer(LeaveAnswer::Discard));
        let buttons = div().mt(px(10.)).flex().flex_wrap().justify_between().gap(px(8.)).child(discard).child(stay);

        // Modal, and it needs an answer: a press beside it does nothing.
        dialog_layer(
            "leave-scrim",
            dialog("leave-dialog", f32::from(fs(460.)))
                .child(dialog_title(format!("Save your edits to {name}?")))
                .child(
                    div()
                        .line_height(relative(1.5))
                        .text_color(theme::text_muted())
                        .child("Rotations and crops you haven't saved are lost if you leave this image."),
                )
                .child(buttons),
        )
    }
}
