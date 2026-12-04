use std::path::PathBuf;

use gpui::{prelude::*, *};

use crate::theme::{self, MONO_FONT, UI_FONT};
use crate::ui::{brand_mark, ghost_button, icon_button, kbd, label, primary_button, tip};

actions!(viewer, [Open, ToggleFullscreen, Escape, ToggleHelp, Quit]);

const OPEN_KEYS: &str = if cfg!(target_os = "macos") { "Cmd O" } else { "Ctrl O" };
const FORMATS: &str = "PNG  JPEG  GIF  WEBP  BMP  TIFF  ICO";

/// (key, description) pairs shown in the shortcuts panel, grouped.
const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[(
    "View",
    &[("F / F11", "Full screen"), (OPEN_KEYS, "Open file"), ("?", "This panel")],
)];

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Viewer");
    cx.bind_keys([
        KeyBinding::new("secondary-o", Open, ctx),
        KeyBinding::new("f", ToggleFullscreen, ctx),
        KeyBinding::new("f11", ToggleFullscreen, ctx),
        KeyBinding::new("escape", Escape, ctx),
        KeyBinding::new("shift-/", ToggleHelp, ctx),
        KeyBinding::new("?", ToggleHelp, ctx),
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-w", Quit, None),
    ]);
}

pub struct Viewer {
    pub focus_handle: FocusHandle,
    title: SharedString,
    window_title: SharedString,
    help: bool,
}

impl Viewer {
    pub fn new(initial: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut viewer =
            Self { focus_handle: cx.focus_handle(), title: SharedString::default(), window_title: SharedString::default(), help: false };
        if let Some(path) = initial {
            viewer.open(path, cx);
        }
        viewer
    }

    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.title = file_name(&path).into();
        self.help = false;
        cx.notify();
    }

    fn prompt_open(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |viewer, cx| viewer.open(path, cx)).ok();
                }
            }
        })
        .detach();
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.help {
            self.help = false;
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        cx.notify();
    }

    fn toggle_help(&mut self, cx: &mut Context<Self>) {
        self.help = !self.help;
        cx.notify();
    }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned())
}

// ----- rendering -------------------------------------------------------------

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.title.is_empty() { SharedString::from("Glint") } else { self.title.clone() };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        let fullscreen = window.is_fullscreen();

        div()
            .id("viewer")
            .key_context("Viewer")
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::stage())
            .font_family(UI_FONT)
            .text_size(px(theme::UI_SIZE))
            .text_color(theme::text())
            .on_action(cx.listener(|this, _: &Open, _, cx| this.prompt_open(cx)))
            .on_action(cx.listener(|_, _: &ToggleFullscreen, window, _| window.toggle_fullscreen()))
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.escape(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleHelp, _, cx| this.toggle_help(cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    this.open(path.clone(), cx);
                }
            }))
            .when(!fullscreen, |d| d.child(self.render_titlebar(window, cx)))
            .child(self.render_stage(cx))
    }
}

impl Viewer {
    fn render_titlebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Who draws the window controls:
        // - Windows: we do, as hit-test areas the OS treats as native caption buttons.
        // - macOS: the system, as traffic lights over our bar (leave room on the left).
        // - Linux: the window manager when it can; otherwise (GNOME on Wayland) we
        //   draw the buttons and start window moves ourselves.
        let mac = cfg!(target_os = "macos");
        let own_buttons = cfg!(windows)
            || (cfg!(target_os = "linux") && matches!(window.window_decorations(), Decorations::Client { .. }));
        let manual_controls = !cfg!(windows) && own_buttons;

        let caption = |id: &'static str, icon: &'static str, area: WindowControlArea, close: bool| {
            div()
                .id(id)
                .group(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(46.))
                .h_full()
                .occlude()
                .window_control_area(area)
                .hover(move |s| if close { s.bg(theme::danger()) } else { s.bg(theme::hover()) })
                .when(manual_controls, |d| {
                    d.on_click(move |_, window, _| match area {
                        WindowControlArea::Min => window.minimize_window(),
                        WindowControlArea::Max => window.zoom_window(),
                        WindowControlArea::Close => window.remove_window(),
                        WindowControlArea::Drag => {}
                    })
                })
                .child(
                    svg()
                        .path(format!("icons/{icon}.svg"))
                        .size(px(16.))
                        .text_color(theme::text_muted())
                        .group_hover(id, |s| s.text_color(gpui::white())),
                )
        };

        div()
            .id("titlebar")
            .flex_none()
            .h(px(if mac { 38. } else { 34. }))
            .flex()
            .items_center()
            .bg(theme::chrome())
            .border_b_1()
            .border_color(theme::border())
            .window_control_area(WindowControlArea::Drag)
            .when(mac, |d| {
                d.on_click(|event, window, _| {
                    if event.click_count() == 2 {
                        window.titlebar_double_click();
                    }
                })
            })
            .when(manual_controls, |d| {
                d.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .on_mouse_down(MouseButton::Right, |event, window, _| window.show_window_menu(event.position))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pl(px(if mac { 80. } else { 12. }))
                    .min_w_0()
                    .flex_1()
                    .child(brand_mark())
                    .child(
                        div()
                            .truncate()
                            .text_color(if self.title.is_empty() { theme::text_faint() } else { theme::text() })
                            .child(if self.title.is_empty() { SharedString::from("No file open") } else { self.title.clone() }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .pr(px(8.))
                    .child(
                        icon_button("tb-open", "folder", false, true)
                            .occlude()
                            .tooltip(tip("Open file", Some(OPEN_KEYS)))
                            .on_click(cx.listener(|this, _, _, cx| this.prompt_open(cx))),
                    )
                    .child(
                        icon_button("tb-help", "keyboard", self.help, true)
                            .occlude()
                            .tooltip(tip("Keyboard shortcuts", Some("?")))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_help(cx))),
                    ),
            )
            .when(own_buttons, |d| {
                d.child(
                    div()
                        .flex()
                        .h_full()
                        .child(caption("cap-min", "win-min", WindowControlArea::Min, false))
                        .child(caption(
                            "cap-max",
                            if window.is_maximized() { "win-restore" } else { "win-max" },
                            WindowControlArea::Max,
                            false,
                        ))
                        .child(caption("cap-close", "win-close", WindowControlArea::Close, true)),
                )
            })
    }

    fn render_stage(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("stage")
            // Focus lives on the stage, not the window root: GPUI marks mouse-downs inside a
            // focusable element as handled, which on Windows would swallow the title bar's
            // non-client press and stop the OS from dragging the window.
            .track_focus(&self.focus_handle)
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(theme::stage())
            .border_2()
            .border_color(gpui::transparent_black())
            .drag_over::<ExternalPaths>(|style, _, _, _| style.border_color(theme::accent()).bg(theme::accent_subtle()))
            .child(self.render_empty(cx))
            .when(self.help, |d| d.child(self.render_help(cx)))
    }

    fn render_empty(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .child(
                // Oversized picture outline as quiet texture, pushed off to the right.
                div()
                    .absolute()
                    .right(relative(0.08))
                    .top(relative(0.18))
                    .child(svg().path("icons/picture.svg").size(px(240.)).text_color(theme::hover())),
            )
            .child(
                div()
                    .pl(relative(0.09))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .max_w(px(460.))
                    .child(label("No image").text_color(theme::accent()))
                    .child(
                        div()
                            .text_size(px(28.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child("Open an image to view it"),
                    )
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .line_height(px(20.))
                            .child("Drop a file anywhere in this window, or browse for one. Press ? to see every shortcut."),
                    )
                    .child(
                        div()
                            .mt(px(8.))
                            .flex()
                            .gap(px(8.))
                            .child(
                                primary_button("open-file", "folder", "Open file", Some(OPEN_KEYS))
                                    .on_click(cx.listener(|this, _, _, cx| this.prompt_open(cx))),
                            )
                            .child(
                                ghost_button("show-help", "Shortcuts", None)
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_help(cx))),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(18.))
                            .font_family(MONO_FONT)
                            .text_size(px(11.))
                            .text_color(theme::text_faint())
                            .child(FORMATS),
                    ),
            )
    }

    fn render_help(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("help-scrim")
            .absolute()
            .inset_0()
            .bg(theme::scrim())
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.help = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("help-panel")
                    .absolute()
                    .top(px(16.))
                    .bottom(px(16.))
                    .right(px(16.))
                    .w(px(340.))
                    .flex()
                    .flex_col()
                    .bg(theme::elevated())
                    .border_1()
                    .border_color(theme::border_strong())
                    .rounded(px(4.))
                    .overflow_y_scroll()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .px(px(16.))
                            .h(px(44.))
                            .border_b_1()
                            .border_color(theme::border())
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Keyboard shortcuts"))
                            .child(icon_button("help-close", "close", false, true).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.help = false;
                                    cx.notify();
                                },
                            ))),
                    )
                    .children(SHORTCUTS.iter().map(|(group, rows)| {
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(label(group).text_color(theme::text_faint()))
                            .children(rows.iter().map(|(keys, what)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().text_color(theme::text_muted()).child(*what))
                                    .child(kbd(keys))
                            }))
                    })),
            )
    }
}
