//! Still: a minimal, fast image viewer.
//!
//! - [`viewer`]: what is open and how it is shown (files, edits, crop, zoom, pointer)
//! - [`ui`]: drawing the window, one file per region
//! - [`document`]: decoding, display textures, edits and saving (no UI)
//! - [`crop`]: crop rectangle geometry (handles, aspect ratios)
//! - [`theme`]: the look, from the theme file
//! - [`family`]: what Still shares with Reel and Leaf: the look, the widgets, Settings, updates
//! - [`platform`]: app id, macOS menu bar and Dock icon, "Open with" paths
//! - [`assets`]: embedded icons and fonts

// Release builds on Windows are GUI apps: no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod assets;
mod crop;
mod document;
#[allow(dead_code)] // The same in every app, and not every app uses all of it.
mod family;
mod platform;
mod theme;
mod ui;
mod viewer;

use std::path::PathBuf;

use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowDecorations, WindowHandle, WindowOptions, point,
    px, size,
};

use crate::assets::Assets;
use crate::family::instance::{self, Launch};
use crate::family::quit;
use crate::viewer::Viewer;

/// Still as the shared code ([`family`]) knows it.
pub static APP: family::AppInfo =
    family::AppInfo { name: "Still", slug: "still", repo: "vyeos/still", accent: theme::ACCENT, library: None };

fn main() {
    family::free_large_buffers_at_once();

    // Images opened while Still runs go to the one running.
    let launch = Launch::from_args();
    let (open_tx, open_rx) = flume::unbounded();
    if !instance::claim(&APP, family::app_dir(&APP), &launch, open_tx.clone()) {
        return;
    }

    let app = Application::new().with_assets(Assets);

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
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        open(launch.paths, cx);
        cx.spawn(async move |cx| {
            while let Ok(paths) = open_rx.recv_async().await {
                let _ = cx.update(|cx| open(paths, cx));
            }
        })
        .detach();
    });
}

/// Shows `paths`, each in a window of its own; without any, an empty window.
/// Of several from one folder only the first: Left and Right go to the others.
fn open(paths: Vec<PathBuf>, cx: &mut App) {
    let mut firsts: Vec<PathBuf> = Vec::new();
    for path in paths {
        if !firsts.iter().any(|f| f.parent() == path.parent()) {
            firsts.push(path);
        }
    }
    if firsts.is_empty() {
        show(None, cx);
    }
    for path in firsts {
        show(Some(path), cx);
    }
    cx.activate(true);
}

fn show(path: Option<PathBuf>, cx: &mut App) {
    let windows: Vec<WindowHandle<Viewer>> = cx.windows().iter().filter_map(|w| w.downcast()).collect();
    // The window that has it, or one with nothing in it.
    let there = windows.iter().find(|w| {
        w.read(cx).is_ok_and(|v| v.path.is_none() || path.is_some() && v.path == path)
    });
    if let Some(window) = there {
        let _ = window.update(cx, |viewer, window, cx| {
            window.activate_window();
            if let Some(path) = path.filter(|_| viewer.path.is_none()) {
                viewer.open_checked(path, window, cx);
            }
        });
        return;
    }

    let mut bounds = Bounds::centered(None, size(px(1120.), px(740.)), cx);
    // Not exactly over the others.
    let step = px(28.) * (windows.len() % 6) as f32;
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
    let opened = cx.open_window(options, |window, cx| {
        let view = cx.new(|cx| Viewer::new(path, window, cx));
        let focus = view.read(cx).focus_handle.clone();
        window.focus(&focus);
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
    match opened {
        Ok(window) => {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        // Without the first window there is nothing to run for.
        Err(err) if windows.is_empty() => panic!("failed to open window: {err}"),
        Err(err) => eprintln!("still: could not open another window: {err}"),
    }
}
