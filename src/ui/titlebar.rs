//! The title bar: brand mark, file name and details, the update button when
//! there is one, Open, Help and Settings, and the window controls where the
//! system doesn't draw them.

use gpui::{prelude::*, *};

use super::info;
use super::widgets::{brand_mark, icon_button, tip};
use crate::family;
use crate::theme;
use crate::viewer::Viewer;
use crate::viewer::keys::{OPEN_KEYS, Quit, SETTINGS_KEYS};

impl Viewer {
    pub(crate) fn render_titlebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                    d.on_click(move |_, window, cx| match area {
                        WindowControlArea::Min => window.minimize_window(),
                        WindowControlArea::Max => window.zoom_window(),
                        // Through Quit, so unsaved edits are asked about first.
                        WindowControlArea::Close => window.dispatch_action(Box::new(Quit), cx),
                        WindowControlArea::Drag => {}
                    })
                })
                .child(
                    svg()
                        .path(format!("icons/{icon}.svg"))
                        .size(px(16.))
                        .text_color(theme::text_muted())
                        .group_hover(id, move |s| s.text_color(if close { gpui::white() } else { theme::text() })),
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
                    .child(self.render_name(cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .pr(px(8.))
                    .when_some(family::panel::update_button(&self.settings, cx), |d, button| {
                        d.child(div().mr(px(6.)).child(button))
                    })
                    .child(
                        icon_button("tb-open", "folder", false, true)
                            .occlude()
                            .tooltip(tip("Open file", Some(OPEN_KEYS)))
                            .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
                    )
                    .child(
                        icon_button("tb-help", "keyboard", self.help, true)
                            .occlude()
                            .tooltip(tip("Keyboard shortcuts", Some("?")))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_help(cx))),
                    )
                    .child(
                        icon_button("tb-settings", "settings", self.settings_open, true)
                            .occlude()
                            .tooltip(tip("Theme and updates", Some(SETTINGS_KEYS)))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(cx))),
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

    /// The name in the title bar. With a file open it is a button that opens
    /// the file's info: full path, details, Copy path, Show in folder.
    pub(crate) fn render_name(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let path = self.doc.as_ref().map(|d| d.path.clone());
        let open = self.info_open && path.is_some();
        let name = if self.title.is_empty() { SharedString::from("No file open") } else { self.title.clone() };
        div()
            .relative()
            .min_w_0()
            .flex_shrink()
            .child(info::name_button(name, path.is_some(), open).when(path.is_some(), |d| {
                d.tooltip(tip("File info", None)).on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.info_open = !this.info_open;
                    cx.notify();
                }))
            }))
            .when_some(path.filter(|_| open), |d, path| {
                let full = path.to_string_lossy().into_owned();
                d.child(info::popover(
                    info::panel(&full, self.details())
                        .child(info::row("info-copy", "Copy path").on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
                            this.info_open = false;
                            cx.notify();
                        })))
                        .child(info::row("info-show", info::SHOW_IN_FOLDER).on_click(cx.listener(move |this, _, _, cx| {
                            cx.reveal_path(&path);
                            this.info_open = false;
                            cx.notify();
                        }))),
                ))
            })
    }
}
