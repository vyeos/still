//! The questions Still asks (see [`crate::viewer::ask`]), drawn by Still over the
//! whole window in place of the system's message box, so they look like the rest
//! of the app.

use gpui::{prelude::*, *};

use crate::family::kit::{Kind, button, dialog, dialog_layer, dialog_title, hint};
use crate::theme::{self, fs};
use crate::viewer::Viewer;
use crate::viewer::ask::Role;

impl Viewer {
    pub(crate) fn render_question(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let question = self.question.as_ref()?;
        let row = || div().flex().flex_wrap().gap(px(8.));
        let cancel = button("answer-cancel", "Cancel", Kind::Plain, true)
            .child(hint("Esc", Kind::Plain))
            .on_click(cx.listener(|this, _, window, cx| this.answered(None, window, cx)));
        let mut stay = row().child(cancel);
        let mut loses = row();
        for (i, answer) in question.answers.iter().enumerate() {
            let usual = answer.role == Role::Usual;
            let kind = if usual { Kind::Primary } else { Kind::Plain };
            let choice = button(("answer", i), answer.label.clone(), kind, true)
                .when(usual, |d| d.child(hint("Enter", kind)))
                .on_click(cx.listener(move |this, _, window, cx| this.answered(Some(i), window, cx)));
            // One that loses something stands apart from the others.
            if answer.role == Role::Loses { loses = loses.child(choice) } else { stay = stay.child(choice) }
        }
        let buttons = div().mt(px(10.)).flex().flex_wrap().justify_between().gap(px(8.)).child(loses).child(stay);
        let text = div().line_height(relative(1.5)).text_color(theme::text_muted()).child(question.text.clone());

        // Modal, and it needs an answer: a press beside it does nothing.
        Some(dialog_layer(
            "question-scrim",
            // Smaller text doesn't make the room around it smaller: the answers stay on one row.
            dialog("question", f32::from(fs(460.)).max(420.))
                .child(dialog_title(question.title.clone()))
                .child(text)
                .child(buttons),
        ))
    }
}
