//! Actions, their key bindings, and the shortcut list Settings shows.

use gpui::{App, KeyBinding, actions};

use crate::family::panel::Shortcuts;
use crate::family::secondary;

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
        FlipH,
        FlipV,
        Undo,
        Redo,
        Save,
        SaveAs,
        Copy,
        Paste,
        Print,
        ImagesToPdf,
        DeleteFile,
        TogglePlaying,
        ToggleCrop,
        ApplyCrop,
        ResetCrop,
        CycleAspect,
        SwapAspect,
        TypeCropSize,
        NextNumber,
        ToggleInfo,
        ToggleFullscreen,
        Escape,
        ToggleShortcuts,
        ToggleSettings,
        CloseWindow,
        Quit,
    ]
);

pub const OPEN_KEYS: &str = if cfg!(target_os = "macos") { "Cmd O" } else { "Ctrl O" };
pub const SAVE_KEYS: &str = if cfg!(target_os = "macos") { "Cmd S" } else { "Ctrl S" };
pub const SAVE_AS_KEYS: &str = if cfg!(target_os = "macos") { "Cmd Shift S" } else { "Ctrl Shift S" };
pub const UNDO_KEYS: &str = if cfg!(target_os = "macos") { "Cmd Z" } else { "Ctrl Z" };
pub const REDO_KEYS: &str = if cfg!(target_os = "macos") { "Cmd Shift Z" } else { "Ctrl Y" };
pub const COPY_KEYS: &str = if cfg!(target_os = "macos") { "Cmd C" } else { "Ctrl C" };
pub const PASTE_KEYS: &str = if cfg!(target_os = "macos") { "Cmd V" } else { "Ctrl V" };
pub const PRINT_KEYS: &str = if cfg!(target_os = "macos") { "Cmd P" } else { "Ctrl P" };
pub const PDF_KEYS: &str = if cfg!(target_os = "macos") { "Cmd Shift P" } else { "Ctrl Shift P" };
pub const DELETE_KEYS: &str = if cfg!(target_os = "macos") { "Cmd Backspace" } else { "Delete" };
pub const DELETE_TO: &str = if cfg!(windows) { "Move to the Recycle Bin" } else { "Move to the Trash" };
pub const CLOSE_KEYS: &str = if cfg!(target_os = "macos") { "Cmd W" } else { "Ctrl W" };
pub const SETTINGS_KEYS: &str = if cfg!(target_os = "macos") { "Cmd ," } else { "Ctrl ," };
pub const ZOOM_IN_KEYS: &str = if cfg!(target_os = "macos") { "Cmd =" } else { "Ctrl =" };
pub const ZOOM_OUT_KEYS: &str = if cfg!(target_os = "macos") { "Cmd -" } else { "Ctrl -" };
pub const ZOOM_KEYS: &str = if cfg!(target_os = "macos") { "Cmd = / Cmd -" } else { "Ctrl = / Ctrl -" };
pub const FIT_KEYS: &str = if cfg!(target_os = "macos") { "Cmd 0" } else { "Ctrl 0" };
pub const ACTUAL_KEYS: &str = if cfg!(target_os = "macos") { "Cmd 1" } else { "Ctrl 1" };

/// (key, description) pairs, grouped.
const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    (
        "Browse",
        &[
            ("Left / Right", "Previous / next image"),
            (OPEN_KEYS, "Open file"),
            (PASTE_KEYS, "Open the copied image"),
            (SAVE_KEYS, "Save over the file"),
            (SAVE_AS_KEYS, "Save as a new file"),
            (COPY_KEYS, "Copy the image"),
            (PRINT_KEYS, "Print"),
            (PDF_KEYS, "Images to one PDF"),
            (DELETE_KEYS, DELETE_TO),
        ],
    ),
    (
        "Edit",
        &[
            ("R / Shift R", "Rotate right / left"),
            ("H / V", "Flip horizontally / vertically"),
            (UNDO_KEYS, "Undo, or bring back a deleted file"),
            (REDO_KEYS, "Redo"),
        ],
    ),
    (
        "Crop",
        &[
            ("C", "Crop"),
            ("Drag", "Move, resize or redraw"),
            ("A", "Next aspect ratio"),
            ("X", "Portrait / landscape"),
            ("S", "Type the size, Tab for the other side"),
            ("Backspace", "Back to the whole image"),
            ("Enter", "Apply"),
            ("Esc", "Cancel"),
        ],
    ),
    (
        "View",
        &[
            (ZOOM_KEYS, "Zoom in / out"),
            ("Wheel / pinch", "Zoom at the pointer"),
            ("Drag / two fingers", "Pan a zoomed image"),
            (FIT_KEYS, "Fit to window"),
            (ACTUAL_KEYS, "Actual size"),
            ("Double-click", "Fit / actual size"),
            ("Space", "Pause / play an animation"),
            ("I", "File info"),
            ("F / F11", "Full screen"),
            ("?", "Shortcuts"),
            (SETTINGS_KEYS, "Settings"),
            ("Tab", "Go through the controls"),
            (CLOSE_KEYS, "Close the window"),
        ],
    ),
];

/// The Shortcuts page of Settings.
pub fn shortcuts() -> Shortcuts {
    let row = |&(keys, what): &(&'static str, &'static str)| (keys.into(), what.into());
    SHORTCUTS.iter().map(|(group, rows)| ((*group).into(), rows.iter().map(row).collect())).collect()
}

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Viewer");
    // These also work while Settings is open; nothing else reaches the image then.
    let over = Some("Viewer || Settings");
    cx.bind_keys([
        KeyBinding::new(secondary!("o"), Open, ctx),
        KeyBinding::new("left", Prev, ctx),
        KeyBinding::new("right", Next, ctx),
        KeyBinding::new("pageup", Prev, ctx),
        KeyBinding::new("pagedown", Next, ctx),
        KeyBinding::new(secondary!("="), ZoomIn, ctx),
        KeyBinding::new(secondary!("-"), ZoomOut, ctx),
        KeyBinding::new(secondary!("0"), ZoomFit, ctx),
        KeyBinding::new(secondary!("1"), ZoomActual, ctx),
        KeyBinding::new("r", RotateCw, ctx),
        KeyBinding::new("shift-r", RotateCcw, ctx),
        KeyBinding::new("h", FlipH, ctx),
        KeyBinding::new("v", FlipV, ctx),
        KeyBinding::new(secondary!("z"), Undo, ctx),
        KeyBinding::new(secondary!("shift-z"), Redo, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-y", Redo, ctx),
        KeyBinding::new(secondary!("s"), Save, ctx),
        KeyBinding::new(secondary!("shift-s"), SaveAs, ctx),
        KeyBinding::new(secondary!("c"), Copy, ctx),
        KeyBinding::new(secondary!("v"), Paste, ctx),
        KeyBinding::new(secondary!("p"), Print, ctx),
        KeyBinding::new(secondary!("shift-p"), ImagesToPdf, ctx),
        KeyBinding::new("delete", DeleteFile, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-backspace", DeleteFile, ctx),
        KeyBinding::new("space", TogglePlaying, ctx),
        KeyBinding::new("c", ToggleCrop, ctx),
        KeyBinding::new("enter", ApplyCrop, Some("Crop")),
        KeyBinding::new("backspace", ResetCrop, Some("Crop")),
        KeyBinding::new("a", CycleAspect, Some("Crop")),
        KeyBinding::new("x", SwapAspect, Some("Crop")),
        KeyBinding::new("s", TypeCropSize, Some("Crop")),
        KeyBinding::new("tab", NextNumber, Some("Typing")),
        KeyBinding::new("shift-tab", NextNumber, Some("Typing")),
        KeyBinding::new("i", ToggleInfo, ctx),
        KeyBinding::new("f", ToggleFullscreen, ctx),
        KeyBinding::new("f11", ToggleFullscreen, ctx),
        KeyBinding::new("escape", Escape, over),
        KeyBinding::new("shift-/", ToggleShortcuts, over),
        KeyBinding::new("?", ToggleShortcuts, over),
        KeyBinding::new(secondary!(","), ToggleSettings, over),
        KeyBinding::new(secondary!("q"), Quit, None),
        KeyBinding::new(secondary!("w"), CloseWindow, None),
    ]);
}
