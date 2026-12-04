//! Colors and metrics. The colors come from the theme in use (see
//! [`crate::family::palette`]): by default the house's cool charcoal with
//! Still's cyan (docs/DESIGN.md).

use gpui::{Hsla, Rgba, rgba};

use crate::family::palette::look;

// Bundled faces (see assets::FONTS): a semi-condensed grotesk for words, a mono for numbers.
// DirectWrite files the semi-condensed cut under the family "Barlow" with a narrower
// stretch, and GPUI looks fonts up at normal stretch, so Windows asks for "Barlow".
#[cfg(windows)]
pub const UI_FONT: &str = "Barlow";
#[cfg(not(windows))]
pub const UI_FONT: &str = "Barlow Semi Condensed";
pub const MONO_FONT: &str = "Azeret Mono";

/// Base text size. Barlow is narrow, so it runs a size up from a typical UI face.
pub const UI_SIZE: f32 = 14.;

/// Still's own accent, its hover step and the text on it: a cool sky blue.
pub const ACCENT: [u32; 3] = [0x55b4d4, 0x7cc6e0, 0x0c1a20];

pub fn hsla(c: Rgba) -> Hsla {
    c.into()
}

/// Off-black stage behind the image.
pub fn stage() -> Hsla {
    look().stage
}
/// Title bar and control bar.
pub fn chrome() -> Hsla {
    look().chrome
}
/// Popovers and overlays.
pub fn elevated() -> Hsla {
    look().elevated
}
pub fn border() -> Hsla {
    look().border
}
pub fn border_strong() -> Hsla {
    look().border_strong
}
pub fn hover() -> Hsla {
    look().hover
}
pub fn active() -> Hsla {
    look().active
}
pub fn text() -> Hsla {
    look().text
}
pub fn text_muted() -> Hsla {
    look().text_muted
}
pub fn text_faint() -> Hsla {
    look().text_faint
}
pub fn accent() -> Hsla {
    look().accent
}
pub fn accent_hover() -> Hsla {
    look().accent_hover
}
pub fn accent_subtle() -> Hsla {
    look().accent_subtle
}
/// Text on top of the accent.
pub fn on_accent() -> Hsla {
    look().on_accent
}
pub fn danger() -> Hsla {
    look().danger
}
pub fn scrim() -> Hsla {
    look().scrim
}
/// Dims the image outside the crop rectangle: dark on every theme, since it
/// sits over the picture.
pub fn crop_shade() -> Hsla {
    hsla(rgba(0x0b0c0fb8))
}
