//! The title bar: the file's name and info at the left, with what was done to it
//! and Save beside them; the update button when there is one, Open, Shortcuts
//! and Settings at the right.

use gpui::{prelude::*, *};

use crate::family::kit::{
    self, Kind, SHOW_IN_FOLDER, appear, button, cluster, group, icon_button, menu_row, menu_separator, mono,
    name_button, one_line, path_tip, popover, tip,
};
use crate::family::panel::{Page, update_button};
use crate::theme::{self, fs, r, round};
use crate::viewer::Viewer;
use crate::viewer::keys::{OPEN_KEYS, Quit, REDO_KEYS, SAVE_AS_KEYS, SAVE_KEYS, SETTINGS_KEYS, UNDO_KEYS};

/// Narrower than this, Save as… is only in the menu.
const ROOM_FOR_SAVE_AS: f32 = 720.;

impl Viewer {
    pub(crate) fn render_titlebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // Without a file there is nothing to name.
        let left = (!self.title.is_empty()).then(|| {
            div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(8.))
                // A long name leaves something of the bar to move the window by.
                .child(cluster().max_w(window.viewport_size().width * 0.42).child(self.render_name(cx)))
                .children(self.render_edits(true, window, cx))
        });
        let right = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(update_button(&self.settings, cx))
            .child(cluster().child(self.render_actions(cx)));
        // Through Quit, so unsaved edits are asked about first.
        kit::titlebar(window, div().flex().min_w_0().children(left), right, |window, cx| {
            window.dispatch_action(Box::new(Quit), cx)
        })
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

    /// Undo, redo and Save, while there is something to undo, redo or save. They
    /// belong to the file, so they are at its name, and come and go without
    /// moving anything in the dock. `boxed`: on a cluster, for the title bar.
    pub(super) fn render_edits(&self, boxed: bool, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // A crop is finished first.
        if self.crop.is_some() {
            return None;
        }
        let done = self.doc.as_ref().is_some_and(|d| !d.history.is_empty());
        let undone = self.doc.as_ref().is_some_and(|d| !d.undone.is_empty());
        let unsaved = self.unsaved();
        let deleted = self.deleted.last().filter(|_| !done && !unsaved);
        if !(done || undone || unsaved || deleted.is_some()) {
            return None;
        }
        let undo = match deleted {
            Some(trashed) => format!("Bring back {}", crate::viewer::file_name(&trashed.path)),
            None => "Undo".to_string(),
        };
        let steps = done || undone || deleted.is_some();
        let steps = steps.then(|| {
            (if boxed { cluster() } else { group() })
                .flex_none()
                .child(icon_button("undo", "undo", false, done || deleted.is_some()).when(done || deleted.is_some(), |d| {
                    d.tooltip(tip(undo, Some(UNDO_KEYS))).on_click(cx.listener(|this, _, _, cx| this.undo(cx)))
                }))
                .child(icon_button("redo", "redo", false, undone).when(undone, |d| {
                    d.tooltip(tip("Redo", Some(REDO_KEYS))).on_click(cx.listener(|this, _, _, cx| this.redo(cx)))
                }))
        });
        // What can't go over its file asks for a name anyway.
        let over = self.can_save_over();
        let save = button("save", if over { "Save" } else { "Save as…" }, Kind::Primary, true)
            .tooltip(if over { tip("Save over the file", Some(SAVE_KEYS)) } else { tip("Save as a new file", Some(SAVE_KEYS)) })
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let room = f32::from(window.viewport_size().width) >= f32::from(fs(ROOM_FOR_SAVE_AS));
        let save_as = (over && room).then(|| {
            button("save-as", "Save as…", Kind::Quiet, true)
                .tooltip(tip("Save as a new file", Some(SAVE_AS_KEYS)))
                .on_click(cx.listener(|this, _, window, cx| this.save_as(window, cx)))
        });
        let row = div().flex().flex_none().items_center().gap(px(if boxed { 8. } else { 4. })).children(steps).when(
            unsaved,
            |d| d.child(div().flex().items_center().gap(px(2.)).child(save).children(save_as)),
        );
        Some(appear("edits", row))
    }

    /// The file's name: a button that opens its info.
    pub(super) fn render_name(&self, cx: &mut Context<Self>) -> Div {
        let known = self.path.is_some() || self.doc.is_some();
        let open = self.info_open && known;
        div()
            .relative()
            .min_w_0()
            .child(name_button(self.title.clone(), known, open).when(known, |d| {
                d.when(!open, |d| d.tooltip(tip("File info", Some("I")))).on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_info(cx);
                }))
            }))
            .when(open, |d| d.child(popover(Anchor::BottomLeft, Anchor::TopLeft, self.render_info(cx))))
    }

    /// The panel under the name: what the file is called and where it is, what
    /// is in it, Copy path and Show in folder.
    fn render_info(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let folder = self.path.as_ref().and_then(|p| p.parent()).map(|p| p.to_string_lossy().into_owned());
        let facts = self.facts().into_iter().map(|(what, value)| {
            div()
                .flex()
                .justify_between()
                .gap(px(16.))
                .py(px(4.))
                .child(div().flex_none().text_color(theme::text_muted()).child(what))
                .child(one_line(value))
        });
        let facts: Vec<_> = facts.collect();
        kit::menu("file-info")
            .w(fs(300.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .px(px(9.))
                    .pt(px(7.))
                    .pb(px(9.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).line_height(relative(1.35)).child(self.title.clone()))
                    // One line whatever its length, its end being what tells folders apart.
                    .when_some(folder, |d, folder| {
                        d.child(
                            mono(11.)
                                .id("info-folder")
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis_start()
                                .text_color(theme::text_faint())
                                .tooltip(path_tip(folder.clone()))
                                .child(folder),
                        )
                    }),
            )
            .when(!facts.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(r(round::ROW))
                        .bg(theme::fill())
                        .text_size(fs(12.))
                        .children(facts),
                )
            })
            .when_some(self.path.clone(), |d, path| {
                let full = path.to_string_lossy().into_owned();
                let copy = cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
                    this.info_open = false;
                    this.show_osd("Path copied", cx);
                });
                let show = cx.listener(move |this, _, _, cx| {
                    cx.reveal_path(&path);
                    this.info_open = false;
                    cx.notify();
                });
                d.child(menu_separator())
                    .child(menu_row("info-copy", "Copy path", None, true, None).on_click(copy))
                    .child(menu_row("info-show", SHOW_IN_FOLDER, None, true, None).on_click(show))
            })
    }
}
