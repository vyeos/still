//! Everything around the image: the on-screen message, the full-screen controls
//! that hide when the pointer rests, Settings, and Escape.

use std::time::{Duration, Instant};

use gpui::*;

use super::Viewer;
use crate::family::panel::Page;
use crate::platform;

const CHROME_HIDE_AFTER: Duration = Duration::from_millis(2200);
/// How long a message stays: one that says what just happened, and one that
/// has to be read (as in Leaf and Reel).
const OSD_FOR: Duration = Duration::from_millis(1200);
const NOTE_FOR: Duration = Duration::from_millis(4500);

impl Viewer {
    /// Closes the topmost thing: the file info or Settings, then crop mode, then full screen.
    pub(crate) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.info_open {
            self.info_open = false;
            self.reveal_chrome(window, cx);
        } else if self.settings_open {
            self.settings_open = false;
        } else if self.crop.is_some() {
            self.cancel_crop(cx);
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        cx.notify();
    }

    /// Opens or closes the panel under the file's name. In full screen the name
    /// is on the controls, which come up for it.
    pub(crate) fn toggle_info(&mut self, cx: &mut Context<Self>) {
        self.info_open = !self.info_open && (self.doc.is_some() || self.path.is_some());
        if self.info_open && !self.chrome_visible {
            self.chrome_visible = true;
            self.chrome_gen += 1;
        }
        cx.notify();
    }

    /// Opens Settings at `page`, or closes it when it is there already.
    pub(crate) fn toggle_settings(&mut self, page: Page, cx: &mut Context<Self>) {
        let open = self.settings_open;
        self.settings_open = self.settings.update(cx, |settings, cx| settings.toggle(page, open, cx));
        self.info_open = false;
        cx.notify();
    }

    pub(crate) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = false;
        cx.notify();
    }

    /// A short message at the top of the stage.
    pub(crate) fn show_osd(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.show_message(text.into(), OSD_FOR, cx);
    }

    /// One that takes a moment to read.
    pub(crate) fn show_note(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.show_message(text.into(), NOTE_FOR, cx);
    }

    /// What went wrong.
    pub(crate) fn show_error(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.show_note(text, cx);
    }

    fn show_message(&mut self, text: SharedString, stays: Duration, cx: &mut Context<Self>) {
        self.osd = Some(text);
        self.osd_gen += 1;
        let generation = self.osd_gen;
        self.osd_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(stays).await;
            this.update(cx, |viewer, cx| {
                if viewer.osd_gen == generation {
                    viewer.osd = None;
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// Full screen only: shows the controls and restarts the hide countdown.
    pub(crate) fn reveal_chrome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.fullscreen {
            return;
        }
        if !self.chrome_visible {
            self.chrome_visible = true;
            self.chrome_gen += 1;
            cx.notify();
        }
        self.last_poke = Instant::now();
        self.hide_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(CHROME_HIDE_AFTER).await;
            this.update_in(cx, |viewer, window, cx| {
                let idle = viewer.fullscreen
                    && !viewer.controls_hovered
                    && !viewer.info_open
                    && !viewer.settings_open
                    && viewer.drag.is_none()
                    && viewer.crop.is_none()
                    && viewer.zoom_entry.is_none()
                    && viewer.question.is_none();
                if idle && viewer.chrome_visible {
                    viewer.chrome_visible = false;
                    viewer.chrome_gen += 1;
                    // The cursor goes with them, once this view is free again.
                    window.defer(cx, platform::hide_cursor);
                    cx.notify();
                }
            })
            .ok();
        }));
    }
}
