//! Icons and fonts compiled into the binary, so the viewer is a single self-contained exe.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[
            $((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*
        ];
    };
}

icons!(
    "actual-size", "alert", "check", "close", "crop", "down", "fit", "flip-h", "flip-v", "folder", "fullscreen", "fullscreen-exit", "keyboard", "look",
    "next", "prev", "redo", "rotate", "rotate-ccw", "settings", "swap", "undo", "update", "win-close", "win-max", "win-min",
    "win-restore", "zoom-in", "zoom-out",
);

/// The whole app icon, for the empty screen: `build.rs` renders it from `assets/brand`.
pub const LOGO: &str = "brand/logo.png";
const BRAND: &[(&str, &[u8])] = &[(LOGO, include_bytes!(concat!(env!("OUT_DIR"), "/icon-512.png")))];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS.iter().chain(BRAND).find(|(p, _)| *p == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .chain(BRAND)
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

/// Fonts compiled into the binary (SIL Open Font License, see assets/fonts).
/// Windows brings its own (see `family::look`), so it carries none.
#[cfg(windows)]
pub const FONTS: &[&[u8]] = &[];
#[cfg(not(windows))]
pub const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/BarlowSemiCondensed-Regular.ttf"),
    include_bytes!("../assets/fonts/BarlowSemiCondensed-Medium.ttf"),
    include_bytes!("../assets/fonts/BarlowSemiCondensed-SemiBold.ttf"),
    include_bytes!("../assets/fonts/AzeretMono-Regular.ttf"),
    include_bytes!("../assets/fonts/AzeretMono-Medium.ttf"),
];
