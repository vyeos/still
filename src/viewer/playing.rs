//! Showing an animation: the next frame is waited for only once the last one was
//! painted, so a window that isn't drawn (minimized, hidden) does nothing.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::*;

use super::Viewer;
use crate::animation::{self, Frame};
use crate::document::{Edit, Picture};
use crate::source::{Parts, Source};

/// Later than this, an animation goes on from now.
const LATE: Duration = Duration::from_millis(50);

pub struct Playing {
    frames: flume::Receiver<Frame>,
    pub paused: bool,
    /// The file asks for no more rounds.
    ended: bool,
    /// The frame shown, from 0.
    pub index: usize,
    /// When it came up, and for how long.
    since: Instant,
    shown_for: Duration,
    next: Option<Task<()>>,
}

impl Playing {
    /// For a file with more than one frame.
    pub fn new(source: &Arc<Source>) -> Option<Self> {
        (source.parts == Parts::Frames).then(|| Self {
            frames: animation::play(source.clone()),
            paused: false,
            ended: false,
            index: 0,
            since: Instant::now(),
            shown_for: Duration::ZERO,
            next: None,
        })
    }

    pub fn running(&self) -> bool {
        !self.paused && !self.ended
    }
}

impl Viewer {
    /// Space: stops the animation, or lets it go on (from the start once it is over).
    pub(crate) fn toggle_playing(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_mut() else { return };
        let Some(playing) = doc.playing.as_mut() else { return };
        if playing.ended {
            doc.playing = Playing::new(&doc.source);
        } else {
            playing.paused = !playing.paused;
            playing.next = None;
        }
        cx.notify();
    }

    /// Once a frame is painted: waits for its time to be over, then shows the next.
    pub(crate) fn play_on(&mut self, cx: &mut Context<Self>) {
        // A crop is drawn on one frame.
        if self.crop.is_some() {
            return;
        }
        let Some(playing) = self.doc.as_mut().and_then(|d| d.playing.as_mut()) else { return };
        if !playing.running() || playing.next.is_some() {
            return;
        }
        let (frames, wait) = (playing.frames.clone(), playing.shown_for.saturating_sub(playing.since.elapsed()));
        let generation = self.load_gen;
        playing.next = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let frame = frames.recv_async().await.ok();
            let edits = this.read_with(cx, |viewer, _| viewer.doc.as_ref().map(|d| d.history.clone()));
            let Ok(edits) = edits.map(Option::unwrap_or_default) else { return };
            let frame = cx
                .background_executor()
                .spawn(async move {
                    let frame = frame?;
                    let picture = if edits.is_empty() { frame.picture.clone() } else { frame.picture.edited(&edits) };
                    Some((frame, edits, picture))
                })
                .await;
            this.update(cx, |viewer, cx| {
                if viewer.load_gen == generation {
                    viewer.show_frame(frame, cx);
                }
            })
            .ok();
        }));
    }

    /// A frame, and it with the edits there were a moment ago.
    fn show_frame(&mut self, frame: Option<(Frame, Vec<Edit>, Picture)>, cx: &mut Context<Self>) {
        let cropping = self.crop.is_some();
        let Some(doc) = self.doc.as_mut() else { return };
        let Some(playing) = doc.playing.as_mut() else { return };
        playing.next = None;
        cx.notify();
        let Some((frame, edits, picture)) = frame else {
            playing.ended = true;
            return;
        };
        if cropping {
            return;
        }
        playing.index = frame.index;
        // On time from when it was due, not from now: waiting for the screen would
        // add up. A frame that is really late doesn't make the ones after it hurry.
        let (now, due) = (Instant::now(), playing.since + playing.shown_for);
        playing.since = if now.duration_since(due) < LATE { due } else { now };
        playing.shown_for = frame.shown_for;
        // The whole picture is this frame now, with the edits made so far.
        // One made just now is caught up with as ever.
        let behind = doc.history != edits;
        self.running = None;
        self.show_edited(edits, picture, cx);
        if behind {
            self.catch_up(cx);
        }
    }
}
