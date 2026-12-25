//! Questions Still asks before something is lost, each a small dialog with a
//! few answers (drawn by `ui::dialog`).

use gpui::*;

use super::Viewer;

/// What an answer does.
pub type Act = Box<dyn FnOnce(&mut Viewer, &mut Window, &mut Context<Viewer>)>;

pub struct Question {
    pub title: SharedString,
    pub text: SharedString,
    /// From left to right. Esc gives none of them, like Cancel, which every
    /// question has besides these.
    pub answers: Vec<Answer>,
}

pub struct Answer {
    pub label: SharedString,
    pub role: Role,
    act: Act,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// What comes next: Enter.
    Usual,
    Other,
    /// Loses something: it stands apart from the others.
    Loses,
}

impl Question {
    pub fn new(title: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self { title: title.into(), text: text.into(), answers: Vec::new() }
    }

    pub fn answer(
        mut self,
        role: Role,
        label: impl Into<SharedString>,
        act: impl FnOnce(&mut Viewer, &mut Window, &mut Context<Viewer>) + 'static,
    ) -> Self {
        self.answers.push(Answer { label: label.into(), role, act: Box::new(act) });
        self
    }
}

impl Viewer {
    /// Puts a question on screen. One at a time: while one is up, a new one is
    /// dropped, and with it what it was about.
    pub(crate) fn ask(&mut self, question: Question, cx: &mut Context<Self>) {
        if self.question.is_some() {
            return;
        }
        self.question = Some(question);
        // The dialog takes the keys: drop a half-typed zoom level.
        self.zoom_entry = None;
        self.drag = None;
        cx.notify();
    }

    /// The question was answered: with one of its answers, or not at all.
    pub(crate) fn answered(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut question) = self.question.take() else { return };
        cx.notify();
        if let Some(index) = index.filter(|i| *i < question.answers.len()) {
            (question.answers.swap_remove(index).act)(self, window, cx);
        }
    }

    /// Enter: the usual answer, for a question that has one.
    pub(crate) fn answer_usual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let usual = self.question.as_ref().and_then(|q| q.answers.iter().position(|a| a.role == Role::Usual));
        if usual.is_some() {
            self.answered(usual, window, cx);
        }
    }

    /// Ctrl S and Ctrl Shift S answer a question about saving.
    pub(crate) fn answer_called(&mut self, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        let called = self.question.as_ref().and_then(|q| q.answers.iter().position(|a| a.label.as_ref() == label));
        if called.is_some() {
            self.answered(called, window, cx);
        }
    }
}
