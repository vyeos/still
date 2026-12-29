//! Still's own settings: the Images page of the shared Settings window
//! ([`crate::family::panel::Settings::set_app_page`]).

use std::path::PathBuf;

use gpui::{prelude::*, *};

use crate::family::{self, kit, panel};

pub struct Prefs {
    /// Squares behind a transparent image. Without them it stands on the
    /// window's own background.
    pub squares: bool,
    /// The switch was just flipped: its knob slides.
    moved: bool,
}

/// The one all of Still's windows use.
struct Shared(Entity<Prefs>);

impl Global for Shared {}

impl Prefs {
    /// The same for all windows, as Settings is. The first call adds the page.
    pub fn shared(settings: &Entity<panel::Settings>, cx: &mut App) -> Entity<Self> {
        if let Some(shared) = cx.try_global::<Shared>() {
            return shared.0.clone();
        }
        let text = file().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let prefs = cx.new(|_| Self::parse(&text));
        settings.update(cx, |s, cx| s.set_app_page("Images", "view", prefs.clone().into(), cx));
        cx.set_global(Shared(prefs.clone()));
        prefs
    }

    fn parse(text: &str) -> Self {
        let value = |key: &str| family::pairs(text).find(|(k, _)| *k == key).map(|(_, v)| v);
        Self { squares: value("squares") != Some("false"), moved: false }
    }

    fn text(&self) -> String {
        format!("squares = {}\n", self.squares)
    }

    fn flip_squares(&mut self, cx: &mut Context<Self>) {
        self.squares = !self.squares;
        self.moved = true;
        let text = self.text();
        cx.background_executor()
            .spawn(async move {
                if let Some(path) = file() {
                    let _ = family::write_file(&path, &text);
                }
            })
            .detach();
        cx.notify();
    }
}

/// `still-images.txt` in the folder the apps share.
fn file() -> Option<PathBuf> {
    Some(family::dir()?.join(format!("{}-images.txt", crate::APP.slug)))
}

impl Render for Prefs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        kit::card().child(panel::row(
            "Squares behind transparent images",
            Some("They show what is see-through".into()),
            kit::toggle("squares", self.squares, self.moved).on_click(cx.listener(|this, _, _, cx| this.flip_squares(cx))),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::Prefs;

    #[test]
    fn settings_come_back() {
        assert!(Prefs::parse("").squares);
        let off = Prefs { squares: false, moved: false };
        assert!(!Prefs::parse(&off.text()).squares);
    }
}
