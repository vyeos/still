//! The look: the family's ([`crate::family::look`]), worked out from the theme
//! file, plus what only Still has.

use gpui::{Hsla, rgba, white};

pub use crate::family::look::*;

/// Still's own accent: a clear cyan.
pub const ACCENT: u32 = 0x55b4d4;

// Over the picture, so the same on every theme.

/// Dims the picture outside the crop.
pub fn crop_shade() -> Hsla {
    rgba(0x0b0c0fb8).into()
}
/// The crop frame and its handles: the accent, kept light where a light theme darkens it.
pub fn crop_frame() -> Hsla {
    let accent = accent();
    Hsla { l: accent.l.max(0.58), ..accent }
}
/// The rule-of-thirds lines.
pub fn crop_guide() -> Hsla {
    white().opacity(0.28)
}
/// Around the crop handles, so they stand out on any picture.
pub fn crop_handle_edge() -> Hsla {
    rgba(0x0b0c0fcc).into()
}
