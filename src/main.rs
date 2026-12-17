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
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions, point, px,
    size,
};

use crate::assets::Assets;
use crate::viewer::Viewer;

/// Still as the shared code ([`family`]) knows it.
pub static APP: family::AppInfo =
    family::AppInfo { name: "Still", slug: "still", repo: "vyeos/still", accent: theme::ACCENT };

fn main() {
    let initial = std::env::args_os().nth(1).map(PathBuf::from);

    let app = Application::new().with_assets(Assets);

    // On macOS, "Open with Still" and double-clicking an image arrive as an
    // event, not as an argument. Queue them until the window is there.
    let (open_tx, open_rx) = flume::unbounded::<Vec<String>>();
    app.on_open_urls(move |urls| {
        let _ = open_tx.send(urls);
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
        cx.on_action(|_: &viewer::Quit, cx| cx.quit());
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1120.), px(740.)), cx);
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

        let window = cx
            .open_window(options, |window, cx| {
                let view = cx.new(|cx| Viewer::new(initial, cx));
                let focus = view.read(cx).focus_handle.clone();
                window.focus(&focus);
                // The close button and Alt F4 ask about unsaved edits first.
                let viewer = view.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    viewer.update(cx, |viewer, cx| viewer.should_close(window, cx)).unwrap_or(true)
                });
                view
            })
            .expect("failed to open window");
        cx.activate(true);

        cx.spawn(async move |cx| {
            while let Ok(urls) = open_rx.recv_async().await {
                let Some(path) = urls.iter().find_map(|url| platform::file_url_to_path(url)) else {
                    continue;
                };
                let _ = window.update(cx, |viewer, window, cx| viewer.open_checked(path, window, cx));
            }
        })
        .detach();
    });
}
