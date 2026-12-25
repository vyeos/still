//! The title bar: the file's name and info at the left, the update button when
//! there is one, Open, Shortcuts and Settings at the right.

use gpui::{prelude::*, *};

use crate::family::kit::{self, SHOW_IN_FOLDER, cluster, icon_button, info_panel, menu_row, name_button, popover, tip};
use crate::family::panel::{Page, update_button};
use crate::viewer::Viewer;
use crate::viewer::keys::{OPEN_KEYS, Quit, SETTINGS_KEYS};

impl Viewer {
    pub(crate) fn render_titlebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let left = cluster().child(self.render_name(cx));
        let right = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(update_button(&self.settings, cx))
            .child(cluster().child(self.render_actions(cx)));
        // Through Quit, so unsaved edits are asked about first.
        kit::titlebar(window, left, right, |window, cx| window.dispatch_action(Box::new(Quit), cx))
    }

    /// Open, Shortcuts and Settings.
    pub(super) fn render_actions(&self, cx: &mut Context<Self>) -> Div {
        let page = self.settings_open.then(|| self.settings.read(cx).page());
        div()
            .flex()
            .items_center()
            .child(
                icon_button("tb-open", "folder", false, true)
                    .tooltip(tip("Open file", Some(OPEN_KEYS)))
                    .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
            )
            .child(
                icon_button("tb-shortcuts", "keyboard", page == Some(Page::Shortcuts), true)
                    .tooltip(tip("Shortcuts", Some("?")))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(Page::Shortcuts, cx))),
            )
            .child(
                icon_button("tb-settings", "settings", page.is_some_and(|p| p != Page::Shortcuts), true)
                    .tooltip(tip("Settings", Some(SETTINGS_KEYS)))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(Page::Look, cx))),
            )
    }

    /// The file's name. With a file open it is a button that opens its info:
    /// full path, details, Copy path, Show in folder.
    pub(super) fn render_name(&self, cx: &mut Context<Self>) -> Div {
        let path = self.doc.as_ref().and_then(|d| d.path.clone());
        let open = self.info_open && path.is_some();
        let name = if self.title.is_empty() { SharedString::from("No file open") } else { self.title.clone() };
        div()
            .relative()
            .min_w_0()
            .child(name_button(name, path.is_some(), open).when(path.is_some(), |d| {
                d.when(!open, |d| d.tooltip(tip("File info", None))).on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.info_open = !this.info_open;
                    cx.notify();
                }))
            }))
            .when_some(path.filter(|_| open), |d, path| {
                let full = path.to_string_lossy().into_owned();
                let panel = info_panel(&full, self.details());
                let copy = cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
                    this.info_open = false;
                    cx.notify();
                });
                let show = cx.listener(move |this, _, _, cx| {
                    cx.reveal_path(&path);
                    this.info_open = false;
                    cx.notify();
                });
                d.child(popover(
                    Corner::BottomLeft,
                    Corner::TopLeft,
                    panel
                        .child(menu_row("info-copy", "Copy path", None, true, None).on_click(copy))
                        .child(menu_row("info-show", SHOW_IN_FOLDER, None, true, None).on_click(show)),
                ))
            })
    }
}
