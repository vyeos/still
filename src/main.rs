//! Still: a minimal, fast image viewer.
//!
//! - [`viewer`]: what is open and how it is shown (files, edits, crop, zoom, pointer)
//! - [`ui`]: drawing the window, one file per region
//! - [`source`]: opening files: what they are, their pixels, what a save keeps of them
//! - [`document`]: display textures, turns and crops, folder listing (no UI)
//! - [`save`]: writing files, with [`exif`], [`color`] and [`jpeg_turn`]
//! - [`animation`], [`avif`], [`heic`], [`heif`]: formats with a part of their own
//! - [`clipboard`], [`print`], [`trash`]: the image, or its file, handed to the system
//! - [`pdf`]: several images as one PDF, and the page Linux prints
//! - [`crop`]: crop rectangle geometry (handles, aspect ratios)
//! - [`prefs`]: Still's own settings
//! - [`theme`]: the look, from the theme file
//! - [`family`]: the look, the widgets, Settings and updates (shared, see its README)
//! - [`platform`]: app id, macOS menu bar and Dock icon, "Open with" paths
//! - [`assets`]: embedded icons and fonts

// Release builds on Windows are GUI apps: no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod animation;
mod assets;
mod avif;
mod clipboard;
mod color;
mod crop;
mod document;
mod exif;
#[allow(dead_code)] // The same in every app, and not every app uses all of it.
mod family;
mod heic;
mod heif;
mod jpeg_turn;
mod pdf;
mod platform;
mod prefs;
mod print;
mod rows;
mod save;
mod source;
mod theme;
mod trash;
mod ui;
mod viewer;

use std::path::PathBuf;

use gpui::{
    App, AppContext, Bounds, Global, QuitMode, TitlebarOptions, WindowBounds, WindowDecorations, WindowHandle, WindowOptions, point,
    px, size,
};

use crate::assets::Assets;
use crate::family::instance::{self, Launch};
use crate::family::quit;
use crate::viewer::{Prefetched, Viewer};

/// Still as the shared code ([`family`]) knows it.
pub static APP: family::AppInfo =
    family::AppInfo { name: "Still", slug: "still", repo: "vyeos/still", accent: theme::ACCENT, library: None };

/// The window's size at the start, in logical pixels.
const WINDOW: (f32, f32) = (1120., 740.);

fn main() {
    // The slowest part of coming up, so it goes first (see patches/README.md).
    #[cfg(windows)]
    gpui_renderer_d3d11::start_graphics();
    family::free_large_buffers_at_once();

    // Images opened while Still runs go to the one running.
    let launch = Launch::from_args();
    let (open_tx, open_rx) = flume::unbounded();
    if !instance::claim(&APP, family::app_dir(&APP), &launch, open_tx.clone()) {
        return;
    }
    // Decoding starts before anything else: the window takes a while to come up.
    let first = launch.paths.first().map(|path| Prefetched::start(path.clone(), viewer::first_fit(WINDOW)));

    // Still says itself when to quit: see `quit_without_windows`.
    let app = gpui_platform::application().with_assets(Assets).with_quit_mode(QuitMode::Explicit);

    // On macOS, "Open with Still" and double-clicking an image arrive as an
    // event, not as an argument.
    app.on_open_urls(move |urls| {
        let paths: Vec<_> = urls.iter().filter_map(|url| platform::file_url_to_path(url)).collect();
        if !paths.is_empty() {
            let _ = open_tx.send(paths);
        }
    });

    app.run(move |cx: &mut App| {
        if let Err(err) =
            cx.text_system().add_fonts(assets::FONTS.iter().map(|bytes| std::borrow::Cow::Borrowed(*bytes)).collect())
        {
            eprintln!("still: could not load the bundled fonts: {err}");
        }
        family::bind_keys(cx);
        viewer::bind_keys(cx);
        platform::init(cx);
        cx.on_action(|_: &viewer::Quit, cx| quit::quit(cx));
        // What was copied stays in the clipboard where the system can take it over.
        cx.on_app_quit(|_| async { clipboard::close() }).detach();
        cx.set_global(WindowsToCome(0));
        cx.on_window_closed(|cx, _| quit_without_windows(cx)).detach();

        open(launch.paths, first, cx);
        cx.spawn(async move |cx| {
            while let Ok(paths) = open_rx.recv_async().await {
                cx.update(|cx| open(paths, None, cx));
            }
        })
        .detach();
    });
}

/// Windows asked for and not there yet: GPUI opens them a moment later. Another
/// one may be closed meanwhile.
struct WindowsToCome(usize);

impl Global for WindowsToCome {}

/// Closing the last window quits, on macOS too.
fn quit_without_windows(cx: &mut App) {
    if cx.windows().is_empty() && cx.global::<WindowsToCome>().0 == 0 {
        cx.quit();
    }
}

/// Shows `paths`, each in a window of its own; without any, an empty window.
/// Of several from one folder only the first: Left and Right go to the others.
/// `first` is the first of them, if it is being decoded already.
fn open(paths: Vec<PathBuf>, mut first: Option<Prefetched>, cx: &mut App) {
    let mut firsts: Vec<PathBuf> = Vec::new();
    for path in paths {
        if !firsts.iter().any(|f| f.parent() == path.parent()) {
            firsts.push(path);
        }
    }
    if firsts.is_empty() {
        show(None, None, cx);
    }
    for path in firsts {
        show(Some(path), first.take(), cx);
    }
    cx.activate(true);
}

fn show(path: Option<PathBuf>, prefetched: Option<Prefetched>, cx: &mut App) {
    let windows: Vec<WindowHandle<Viewer>> = cx.windows().iter().filter_map(|w| w.downcast()).collect();
    // The window that has it, or one with nothing in it.
    let there = windows.iter().find(|w| {
        w.read(cx).is_ok_and(|v| v.empty() || path.is_some() && v.path == path)
    });
    if let Some(window) = there {
        let _ = window.update(cx, |viewer, window, cx| {
            window.activate_window();
            if let Some(path) = path.filter(|_| viewer.empty()) {
                viewer.open_checked(path, window, cx);
            }
        });
        return;
    }

    let mut bounds = Bounds::centered(None, size(px(WINDOW.0), px(WINDOW.1)), cx);
    // Not exactly over the others.
    let step = px(28.) * ((windows.len() + cx.global::<WindowsToCome>().0) % 6) as f32;
    bounds.origin += point(step, step);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Still".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(14.))),
        }),
        window_min_size: Some(size(px(560.), px(360.))),
        app_id: Some(platform::APP_ID.into()),
        // Linux: let the window manager draw the frame where it can; the
        // title bar falls back to its own buttons where it can't.
        window_decorations: Some(WindowDecorations::Server),
        ..Default::default()
    };
    let initial = prefetched.or_else(|| path.map(|path| Prefetched::start(path, viewer::first_fit(WINDOW))));
    cx.global_mut::<WindowsToCome>().0 += 1;
    let opening = cx.open_window(options, |window, cx| {
        let view = cx.new(|cx| Viewer::new(initial, window, cx));
        let focus = view.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
        // The close button and Alt F4 ask about unsaved edits first, and so do
        // quitting and an update.
        let viewer = view.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            viewer.update(cx, |viewer, cx| viewer.should_close(window, cx)).unwrap_or(true)
        });
        let viewer = view.downgrade();
        quit::guard(window, cx, move |leave, window, cx| {
            let _ = viewer.update(cx, |viewer, cx| viewer.leave_then(window, cx, move |_, _, cx| leave.go(cx)));
        });
        view
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            cx.global_mut::<WindowsToCome>().0 -= 1;
            match opened {
                Ok(window) => {
                    let _ = window.update(cx, |_, window, _| window.activate_window());
                }
                Err(err) => eprintln!("still: could not open a window: {err}"),
            }
            quit_without_windows(cx);
        });
    })
    .detach();
}
