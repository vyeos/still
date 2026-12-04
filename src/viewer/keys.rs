//! Actions, their key bindings, and the shortcut list the help panel shows.

use gpui::{App, KeyBinding, actions};

actions!(
    viewer,
    [
        Open,
        Prev,
        Next,
        ZoomIn,
        ZoomOut,
        ZoomFit,
        ZoomActual,
        RotateCw,
        RotateCcw,
        Undo,
        Save,
        ToggleCrop,
        ApplyCrop,
        CycleAspect,
        SwapAspect,
        ToggleFullscreen,
        Escape,
        ToggleHelp,
        ToggleSettings,
        Quit,
    ]
);

pub const OPEN_KEYS: &str = if cfg!(target_os = "macos") { "Cmd O" } else { "Ctrl O" };
pub const SAVE_KEYS: &str = if cfg!(target_os = "macos") { "Cmd S" } else { "Ctrl S" };
pub const UNDO_KEYS: &str = if cfg!(target_os = "macos") { "Cmd Z" } else { "Ctrl Z" };
pub const SETTINGS_KEYS: &str = if cfg!(target_os = "macos") { "Cmd ," } else { "Ctrl ," };

/// (key, description) pairs shown in the shortcuts panel, grouped.
pub const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    (
        "Browse",
        &[("Left / Right", "Previous / next image"), (OPEN_KEYS, "Open file"), (SAVE_KEYS, "Save a copy")],
    ),
    ("Edit", &[("R / Shift R", "Rotate right / left"), (UNDO_KEYS, "Undo")]),
    (
        "Crop",
        &[
            ("C", "Crop"),
            ("Drag", "Move, resize or redraw"),
            ("A", "Next aspect ratio"),
            ("X", "Portrait / landscape"),
            ("Enter", "Apply"),
            ("Esc", "Cancel"),
        ],
    ),
    (
        "View",
        &[
            ("+ / -", "Zoom in / out"),
            ("Wheel", "Zoom at the pointer"),
            ("Drag", "Pan a zoomed image"),
            ("0", "Fit to window"),
            ("1", "Actual size"),
            ("Double-click", "Fit / actual size"),
            ("F / F11", "Full screen"),
            ("?", "This panel"),
            (SETTINGS_KEYS, "Theme and updates"),
        ],
    ),
];

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Viewer");
    cx.bind_keys([
        KeyBinding::new("secondary-o", Open, ctx),
        KeyBinding::new("left", Prev, ctx),
        KeyBinding::new("right", Next, ctx),
        KeyBinding::new("pageup", Prev, ctx),
        KeyBinding::new("pagedown", Next, ctx),
        KeyBinding::new("=", ZoomIn, ctx),
        KeyBinding::new("+", ZoomIn, ctx),
        KeyBinding::new("shift-=", ZoomIn, ctx),
        KeyBinding::new("secondary-=", ZoomIn, ctx),
        KeyBinding::new("-", ZoomOut, ctx),
        KeyBinding::new("secondary--", ZoomOut, ctx),
        KeyBinding::new("0", ZoomFit, ctx),
        KeyBinding::new("secondary-0", ZoomFit, ctx),
        KeyBinding::new("1", ZoomActual, ctx),
        KeyBinding::new("r", RotateCw, ctx),
        KeyBinding::new("shift-r", RotateCcw, ctx),
        KeyBinding::new("secondary-z", Undo, ctx),
        KeyBinding::new("secondary-s", Save, ctx),
        KeyBinding::new("secondary-shift-s", Save, ctx),
        KeyBinding::new("c", ToggleCrop, ctx),
        KeyBinding::new("enter", ApplyCrop, Some("Crop")),
        KeyBinding::new("a", CycleAspect, Some("Crop")),
        KeyBinding::new("x", SwapAspect, Some("Crop")),
        KeyBinding::new("f", ToggleFullscreen, ctx),
        KeyBinding::new("f11", ToggleFullscreen, ctx),
        KeyBinding::new("alt-enter", ToggleFullscreen, ctx),
        KeyBinding::new("escape", Escape, ctx),
        KeyBinding::new("shift-/", ToggleHelp, ctx),
        KeyBinding::new("?", ToggleHelp, ctx),
        KeyBinding::new("secondary-,", ToggleSettings, ctx),
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-w", Quit, None),
    ]);
}
