//! Numbers typed in the dock: the zoom level, and the width and height of a
//! crop. While one is typed, the keys go to it and to nothing else.

use gpui::*;

use super::Viewer;

/// Which number it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Number {
    /// In percent.
    Zoom,
    CropWidth,
    CropHeight,
}

/// The number being typed.
pub struct Typed {
    pub number: Number,
    pub text: String,
    /// The text is still what it was, shown selected: the first key replaces it.
    pub fresh: bool,
}

/// What a key does to it.
pub enum TypedKey {
    Char(char),
    Backspace,
    Enter,
    Escape,
}

impl Typed {
    fn new(number: Number, text: String) -> Self {
        Self { number, text, fresh: true }
    }

    fn push(&mut self, c: char) -> bool {
        let point = c == '.' && self.number == Number::Zoom && (self.fresh || !self.text.contains('.'));
        if !c.is_ascii_digit() && !point {
            return false;
        }
        if self.fresh {
            self.text.clear();
            self.fresh = false;
        }
        if self.text.len() < 7 {
            self.text.push(c);
        }
        true
    }

    fn pop(&mut self) {
        if self.fresh {
            self.text.clear();
            self.fresh = false;
        } else {
            self.text.pop();
        }
    }
}

impl Viewer {
    /// Starts typing `number`, from what it is now.
    pub(crate) fn begin_typing(&mut self, number: Number, window: &mut Window, cx: &mut Context<Self>) {
        let now = match number {
            Number::Zoom => self.zoom_text(window),
            Number::CropWidth => self.crop_size().map(|(w, _)| w.to_string()),
            Number::CropHeight => self.crop_size().map(|(_, h)| h.to_string()),
        };
        let Some(now) = now else { return };
        self.typed = Some(Typed::new(number, now));
        // Keys reach it through the focused stage.
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn typed_key(&mut self, key: TypedKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typed) = self.typed.as_mut() else { return };
        match key {
            TypedKey::Char(c) if typed.push(c) => {}
            TypedKey::Char(_) => return,
            TypedKey::Backspace => typed.pop(),
            TypedKey::Enter => return self.commit_typed(window, cx),
            TypedKey::Escape => self.typed = None,
        }
        cx.notify();
    }

    /// Applies what was typed, kept within what is possible. Empty or
    /// unreadable text leaves everything as it was.
    pub(crate) fn commit_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typed) = self.typed.take() else { return };
        cx.notify();
        let Some(value) = typed.text.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.) else { return };
        if typed.fresh {
            return;
        }
        match typed.number {
            Number::Zoom => self.zoom_to_typed(value, window, cx),
            Number::CropWidth => self.size_crop(true, value, cx),
            Number::CropHeight => self.size_crop(false, value, cx),
        }
    }

    /// Tab: applies it, and on to the other side of a crop.
    pub(crate) fn next_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.typed.as_ref().map(|t| t.number) {
            Some(Number::CropWidth) => Some(Number::CropHeight),
            Some(Number::CropHeight) => Some(Number::CropWidth),
            _ => None,
        };
        self.commit_typed(window, cx);
        if let Some(next) = next {
            self.begin_typing(next, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Number, Typed};

    #[test]
    fn the_first_key_replaces_what_was_there() {
        let mut typed = Typed::new(Number::CropWidth, "4000".into());
        assert!(!typed.push('.') && !typed.push('x') && typed.fresh);
        assert!(typed.push('8') && typed.push('0'));
        assert_eq!(typed.text, "80");
        typed.pop();
        assert_eq!(typed.text, "8");
        let mut typed = Typed::new(Number::Zoom, "100".into());
        assert!("12.5".chars().all(|c| typed.push(c)) && !typed.push('.'));
        assert_eq!(typed.text, "12.5");
    }
}
