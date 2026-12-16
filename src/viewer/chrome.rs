//! Everything around the image: the on-screen message, the full-screen bars
//! that hide when the pointer rests, the help panel, and Escape.

use std::time::{Duration, Instant};

use gpui::*;

use super::Viewer;

const CHROME_HIDE_AFTER: Duration = Duration::from_millis(2200);
const OSD_FOR: Duration = Duration::from_millis(1200);

impl Viewer {
    /// Closes the topmost thing: help or settings, then crop mode, then full screen.
    pub(crate) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.info_open {
            self.info_open = false;
        } else if self.help {
            self.help = false;
        } else if self.settings_open {
            self.settings_open = false;
        } else if self.crop.is_some() {
            self.crop = None;
            self.drag = None;
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        cx.notify();
    }

    pub(crate) fn toggle_help(&mut self, cx: &mut Context<Self>) {
        self.help = !self.help;
        self.settings_open = false;
        cx.notify();
    }

    pub(crate) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        self.help = false;
        cx.notify();
    }

    pub(crate) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = false;
        cx.notify();
    }

    pub(crate) fn close_help(&mut self, cx: &mut Context<Self>) {
        self.help = false;
        cx.notify();
    }

    /// A short message in the corner of the stage.
    pub(crate) fn show_osd(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.osd = Some(text.into());
        self.osd_gen += 1;
        let generation = self.osd_gen;
        self.osd_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OSD_FOR).await;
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

    /// Full screen only: shows the bars and restarts the hide countdown.
    pub(crate) fn reveal_chrome(&mut self, cx: &mut Context<Self>) {
        if !self.fullscreen {
            return;
        }
        if !self.chrome_visible {
            self.chrome_visible = true;
            self.chrome_gen += 1;
            cx.notify();
        }
        self.last_poke = Instant::now();
        self.hide_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHROME_HIDE_AFTER).await;
            this.update(cx, |viewer, cx| {
                let idle = viewer.fullscreen
                    && !viewer.controls_hovered
                    && !viewer.help
                    && !viewer.settings_open
                    && viewer.drag.is_none()
                    && viewer.crop.is_none()
                    && viewer.zoom_entry.is_none()
                    && viewer.leaving.is_none();
                if idle && viewer.chrome_visible {
                    viewer.chrome_visible = false;
                    viewer.chrome_gen += 1;
                    cx.notify();
                }
            })
            .ok();
        }));
    }
}
