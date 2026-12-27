//! Everything that draws. Each file renders one region of the window:
//!
//! ```text
//! ┌──────────────────────── titlebar ────────────────────────┐
//! │                                                          │
//! │  stage: the image, crop overlay, empty / error states,   │
//! │         on-screen message                                │
//! │                                                          │
//! │     dock: browse, edit and view islands, or crop's own   │
//! └──────────────────────────────────────────────────────────┘
//! one bar (the theme's choice): the dock takes a row below the stage
//! full screen: the title bar's contents and the dock float over the stage (dock)
//! ```
//!
//! The widgets are [`crate::family::kit`]'s. Colors, shapes and fonts are in
//! [`crate::theme`]; the rules behind them in docs/DESIGN.md.

mod dialog;
mod dock;
pub mod leaving;
mod stage;
pub mod tiles;
mod titlebar;

use gpui::{prelude::*, *};

use crate::document::{self, Turn};
use crate::family::kit;
use crate::family::panel::Page;
use crate::source::Parts;
use crate::theme;
use crate::viewer::{Doc, Viewer};
use crate::viewer::keys::{
    ApplyCrop, CloseWindow, Copy, CycleAspect, DeleteFile, Escape, FlipH, FlipV, ImagesToPdf, Next, Open, Paste, Prev,
    Print, Redo, RotateCcw, RotateCw, Save, SaveAs, SwapAspect, ToggleCrop, ToggleFullscreen, TogglePlaying, ToggleSettings,
    ToggleShortcuts, Undo, ZoomActual, ZoomFit, ZoomIn, ZoomOut,
};
use crate::viewer::zoom::EntryKey;

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare_frame(window, cx);

        let fullscreen = self.fullscreen;
        let asking = self.question.is_some();
        // Islands are on the stage instead.
        let bar = if fullscreen || theme::islands() { None } else { self.render_dock(window, cx) };
        let this = cx.entity().downgrade();

        let typing = self.zoom_entry.is_some();
        let searching = self.settings_open && self.settings.read(cx).typing();

        kit::window_root("viewer", &self.focus_handle, window)
            // While a question is up or a zoom level is typed, the viewer's
            // shortcuts (1, 0, -, R…) are off: GPUI matches bindings before key listeners see the key.
            // The same while Settings is open, but for the few keys that are its own.
            .key_context(if asking {
                "Dialog"
            } else if typing {
                "ZoomEntry"
            } else if searching {
                "Searching"
            } else if self.settings_open {
                "Settings"
            } else {
                "Viewer"
            })
            .when(asking, |d| {
                d.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let stroke = &event.keystroke;
                    match stroke.key.as_str() {
                        "enter" => this.answer_usual(window, cx),
                        "escape" => this.answered(None, window, cx),
                        "s" if stroke.modifiers.secondary() && stroke.modifiers.shift => {
                            this.answer_called("Save as…", window, cx)
                        }
                        "s" if stroke.modifiers.secondary() => this.answer_called("Save", window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
            })
            .when(typing, |d| {
                d.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    let stroke = &event.keystroke;
                    let key = match stroke.key.as_str() {
                        "enter" => EntryKey::Enter,
                        "escape" => EntryKey::Escape,
                        "backspace" => EntryKey::Backspace,
                        _ if stroke.modifiers.control || stroke.modifiers.platform || stroke.modifiers.alt => return,
                        _ => match stroke.key_char.as_deref().and_then(|s| s.chars().next()) {
                            Some(c) => EntryKey::Char(c),
                            None => return,
                        },
                    };
                    cx.stop_propagation();
                    this.zoom_entry_key(key, window, cx);
                }))
            })
            .on_action(cx.listener(|this, _: &Open, window, cx| this.prompt_open(window, cx)))
            .on_action(cx.listener(|this, _: &Prev, window, cx| this.step_file(-1, window, cx)))
            .on_action(cx.listener(|this, _: &Next, window, cx| this.step_file(1, window, cx)))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| this.step_zoom(1, window, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| this.step_zoom(-1, window, cx)))
            .on_action(cx.listener(|this, _: &ZoomFit, window, cx| this.zoom_to(None, None, window, cx)))
            .on_action(cx.listener(|this, _: &ZoomActual, window, cx| this.zoom_to(Some(1.), None, window, cx)))
            .on_action(cx.listener(|this, _: &RotateCw, _, cx| this.turn(Turn::Right, cx)))
            .on_action(cx.listener(|this, _: &RotateCcw, _, cx| this.turn(Turn::Left, cx)))
            .on_action(cx.listener(|this, _: &FlipH, _, cx| this.turn(Turn::FlipH, cx)))
            .on_action(cx.listener(|this, _: &FlipV, _, cx| this.turn(Turn::FlipV, cx)))
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.undo(cx)))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.redo(cx)))
            .on_action(cx.listener(|this, _: &ToggleCrop, _, cx| this.toggle_crop(cx)))
            .on_action(cx.listener(|this, _: &ApplyCrop, _, cx| this.apply_crop(cx)))
            .on_action(cx.listener(|this, _: &CycleAspect, _, cx| this.cycle_aspect(cx)))
            .on_action(cx.listener(|this, _: &SwapAspect, _, cx| this.swap_aspect(cx)))
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save(window, cx)))
            .on_action(cx.listener(|this, _: &SaveAs, window, cx| this.save_as(window, cx)))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy_image(cx)))
            .on_action(cx.listener(|this, _: &Paste, window, cx| this.paste_image(window, cx)))
            .on_action(cx.listener(|this, _: &Print, window, cx| this.print(window, cx)))
            .on_action(cx.listener(|this, _: &ImagesToPdf, window, cx| this.images_to_pdf(window, cx)))
            .on_action(cx.listener(|this, _: &DeleteFile, _, cx| this.delete_file(cx)))
            .on_action(cx.listener(|this, _: &TogglePlaying, _, cx| this.toggle_playing(cx)))
            .on_action(cx.listener(|_, _: &ToggleFullscreen, window, _| window.toggle_fullscreen()))
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.escape(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleShortcuts, _, cx| this.toggle_settings(Page::Shortcuts, cx)))
            .on_action(cx.listener(|this, _: &ToggleSettings, _, cx| this.toggle_settings(Page::Look, cx)))
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| {
                this.leave_then(window, cx, |_, window, _| window.remove_window())
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if let Some(path) = paths.paths().first() {
                    this.open_checked(path.clone(), window, cx);
                }
            }))
            // Window-wide pointer tracking: drags keep working outside the stage.
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let on_move = this.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble {
                                on_move.update(cx, |viewer, cx| viewer.pointer_moved(event, window, cx)).ok();
                            }
                        });
                        let on_up = this.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble
                                && matches!(event.button, MouseButton::Left | MouseButton::Middle)
                            {
                                on_up.update(cx, |viewer, cx| viewer.mouse_up(cx)).ok();
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
            .when(!fullscreen, |d| d.child(self.render_titlebar(window, cx)))
            .child(self.render_stage(window, cx))
            .children(bar)
            .when(self.info_open, |d| {
                d.child(kit::dismiss_layer().on_any_mouse_down(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.info_open = false;
                    cx.notify();
                })))
            })
            .when(self.settings_open, |d| d.child(self.settings.clone()))
            .children(self.render_question(cx))
    }
}

impl Viewer {
    /// Per-frame bookkeeping before drawing: moving a zoom on, freeing replaced textures, noticing
    /// full screen, and keeping the window title in step.
    fn prepare_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.advance_glide(window) {
            window.request_animation_frame();
        }
        // Nothing drawn for a second: what images are sent to the graphics card
        // through can go (see patches/README.md).
        #[cfg(windows)]
        {
            self._still = Some(cx.spawn(async move |_, cx| {
                let mut wait = 1000;
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(wait)).await;
                    if !gpui::release_upload_memory() {
                        break;
                    }
                    wait = 100;
                }
            }));
        }
        // Textures that were replaced are no longer in the scene being built: free
        // their GPU memory, once that is safe (leaving.rs).
        if self.doc.is_none() {
            self.tiles.borrow_mut().clear();
        }
        self.retired.extend(self.tiles.borrow_mut().retired());
        let shown = self.doc.as_ref().map_or(&[][..], |doc| &doc.picture.levels);
        if let Some(batch) = self.leaving.render(std::mem::take(&mut self.retired), shown) {
            let viewer = cx.entity().downgrade();
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    let textures = viewer.update(cx, |viewer, _| viewer.leaving.free(batch)).unwrap_or_default();
                    for texture in textures {
                        cx.drop_image(texture, Some(window));
                    }
                });
            });
        }
        let scale = window.scale_factor();
        // Cropping leaves the image less room, for a moment.
        if self.crop.is_none() && self.stage.get().size.width > px(0.) {
            let (size, device) = (self.free_area().size, |side: Pixels| (f32::from(side) * scale - 0.01).ceil() as u32);
            self.screen = Some((device(size.width), device(size.height))).filter(|&(w, h)| w > 0 && h > 0);
        }

        self.play_on(cx);
        // Shown larger than what was decoded: zoomed in, or in a larger window.
        let shown = self.layout_now(window).map_or(0., |l| f32::from(l.rect.size.width) * scale);
        let too_small = |d: &Doc| d.picture.partial && document::level_size(&d.picture.levels[0]).0 as f32 + 1. < shown;
        if self.doc.as_ref().is_some_and(|d| too_small(d) && !d.no_whole) {
            self.need_whole(cx);
        }
        self.rest_whole(cx);

        let fullscreen = window.is_fullscreen();
        if fullscreen != self.fullscreen {
            self.fullscreen = fullscreen;
            self.chrome_visible = true;
            self.chrome_gen += 1;
            if fullscreen {
                self.reveal_chrome(cx);
            }
        }

        let title = if self.title.is_empty() { SharedString::from("Still") } else { self.title.clone() };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
    }

    /// Full screen with the controls gone: the cursor goes with them.
    pub(crate) fn cursor_hidden(&self) -> bool {
        self.fullscreen && !self.chrome_visible && self.question.is_none()
    }

    /// "4032×3024 · JPEG · 2.4 MB"
    pub(crate) fn details(&self) -> Option<String> {
        let doc = self.doc.as_ref()?;
        let (w, h) = doc.picture.size();
        let mut parts = vec![format!("{w}×{h}")];
        parts.push(doc.format.name().to_string());
        if doc.path.is_some() {
            parts.push(document::format_bytes(doc.stamp.len));
        }
        // Saved as something else since, the file holds only what is shown.
        match if doc.own { Parts::One } else { doc.source.parts } {
            Parts::One => {}
            Parts::Frames => parts.push("Animated".to_string()),
            Parts::Pages(pages) => parts.push(format!("Page 1 of {pages}")),
            Parts::Sizes(sizes) => parts.push(format!("Largest of {sizes} sizes")),
        }
        if doc.source.cut_short && !doc.own {
            parts.push("Cut short".to_string());
        }
        if doc.edited() {
            parts.push("Edited".to_string());
        }
        Some(parts.join("  ·  "))
    }
}
