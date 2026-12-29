//! The look: the family's ([`crate::family::look`]), worked out from the theme
//! file, plus what only Still has.

use gpui::{Hsla, rgb, rgba, white};

pub use crate::family::look::*;

/// Still's own accent: a clear cyan.
pub const ACCENT: u32 = 0x55b4d4;

/// Under a transparent image: the ground, and every other square on it.
pub fn squares() -> (Hsla, Hsla) {
    (window(), fill().opacity(0.55))
}

// Over the picture, so the same on every theme: neutral, and light on dark.

/// Dims the picture outside the crop, less so while it is `held` (0 to 1).
pub fn crop_shade(held: f32) -> Hsla {
    let dark: Hsla = rgb(0x0b0c0f).into();
    dark.opacity(0.74 - 0.24 * held)
}
/// The line around the crop.
pub fn crop_frame() -> Hsla {
    white().opacity(0.75)
}
/// The handles, and the edge that parts them from the picture.
pub fn crop_mark() -> Hsla {
    white()
}
pub fn crop_edge() -> Hsla {
    rgba(0x0b0c0f99).into()
}
/// The handle under the pointer: the accent, kept light where a light theme darkens it.
pub fn crop_held() -> Hsla {
    over_picture(accent)
}
/// The rule-of-thirds lines.
pub fn crop_guide(held: f32) -> Hsla {
    white().opacity(0.42 * held)
}
