//! Rotate, flip, crop, undo and redo.
//!
//! An edit is made the moment it is asked for: it goes into [`Doc::history`],
//! and from then on the image counts as edited, whatever is on screen. The
//! picture follows in the background ([`Viewer::catch_up`]), several edits at a
//! time if they came in quickly.

use std::sync::Arc;

use anyhow::Result;
use gpui::*;

use super::{Doc, Viewer};
use crate::animation;
use crate::document::{self, Edit, Picture, Pose, Turn};
use crate::source::{Parts, Source};

/// Whole pictures kept from before the last crops, for a quick undo. Older ones
/// are made again from the file.
const KEPT: usize = 2;
/// And how much memory they may take together: one of 24 megapixels.
const KEPT_BYTES: usize = 128 << 20;

/// How a picture with other edits is made from what there is.
enum Route {
    /// Every texture turned.
    Turn(Picture, Pose),
    /// The same for a picture nothing else needs, without having it twice.
    TurnOver(Picture, Pose),
    /// Edits made on top of an earlier picture.
    Onward(Picture, Vec<Edit>),
    /// All over again, from the file.
    Source(Arc<Source>, usize, Vec<Edit>),
}

impl Route {
    fn run(self) -> Result<Picture> {
        match self {
            Route::Turn(picture, pose) => Ok(picture.posed(pose)),
            Route::TurnOver(picture, pose) => Ok(picture.turned_over(pose)),
            Route::Onward(picture, edits) => Ok(picture.edited(&edits)),
            Route::Source(source, frame, edits) => {
                let picture = match source.parts {
                    Parts::Frames => source.frame(animation::frame(&source, frame)?),
                    _ => source.whole()?,
                };
                Ok(picture.edited(&edits))
            }
        }
    }
}

impl Doc {
    /// The quickest way to the whole picture with all the edits.
    fn route(&self) -> Route {
        // A kept picture may be of another frame of an animation.
        let kept = self.kept.iter().filter(|_| self.playing.is_none());
        let there: Vec<_> = self.whole.iter().chain(kept.rev()).collect();
        if let Some((turns, picture)) =
            there.iter().find_map(|(edits, picture)| Some((document::turns_between(edits, &self.history)?, picture)))
        {
            return Route::Turn(picture.clone(), Pose::of(turns));
        }
        let onward =
            there.iter().filter(|(edits, _)| self.history.starts_with(edits)).max_by_key(|(edits, _)| edits.len());
        match onward {
            Some((edits, picture)) => Route::Onward(picture.clone(), self.history[edits.len()..].to_vec()),
            None => Route::Source(self.source.clone(), self.frame(), self.history.clone()),
        }
    }

    /// The same for the picture that takes the place of the whole one, which
    /// goes along if it only has to be turned.
    fn onward_route(&mut self) -> Route {
        let spare = self.playing.is_none() && self.can_replay();
        let turns = self.whole.as_ref().and_then(|(edits, _)| document::turns_between(edits, &self.history));
        match turns.map(Pose::of).filter(|pose| spare && *pose != Pose::UPRIGHT) {
            Some(pose) => Route::TurnOver(self.whole.take().expect("just looked at").1, pose),
            None => self.route(),
        }
    }

    /// A new whole picture: the one from before a crop is kept.
    fn set_whole(&mut self, edits: Vec<Edit>, picture: Picture) {
        let old = self.whole.replace((edits, picture));
        let (now, _) = self.whole.as_ref().expect("just set");
        let cropped =
            |old: &[Edit]| now.starts_with(old) && now[old.len()..].iter().any(|e| matches!(e, Edit::Crop { .. }));
        if let Some(old) = old.filter(|(edits, _)| cropped(edits)) {
            self.kept.retain(|(edits, _)| *edits != old.0);
            self.kept.push(old);
            while self.kept.len() > KEPT || self.kept.iter().map(|(_, p)| p.bytes()).sum::<usize>() > KEPT_BYTES {
                self.kept.remove(0);
            }
        }
    }

    /// Everything about the picture on screen, to make a whole one elsewhere:
    /// for copying and printing.
    pub(super) fn whole_picture(&self) -> impl FnOnce() -> Result<Picture> + Send + 'static {
        let route = self.route();
        move || route.run()
    }
}

impl Viewer {
    /// The picture on screen hasn't caught up with the edits yet.
    pub(crate) fn busy(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.shown != d.history)
    }

    /// Makes an edit, and shows it as soon as it can.
    pub(crate) fn edit(&mut self, edit: Edit, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        let Some(doc) = self.doc.as_mut() else { return };
        // A new edit leaves nothing to redo.
        doc.undone.clear();
        doc.history.push(edit);
        self.catch_up(cx);
    }

    /// Decodes the shown image in full, if it isn't yet: for zooming in or a crop.
    pub(crate) fn need_whole(&mut self, cx: &mut Context<Self>) {
        if let Some(doc) = self.doc.as_mut().filter(|d| !d.want_whole) {
            doc.want_whole = true;
            self.catch_up(cx);
        }
    }

    /// Brings the picture on screen in line with the edits, in the background.
    ///
    /// Turns are shown at once from the texture the window needs, which takes a
    /// millisecond or so whatever the size of the image; the large ones follow.
    /// A crop is cut from the whole picture, undoing one goes back to the
    /// picture from before it.
    pub(crate) fn catch_up(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || !self.ready() {
            return;
        }
        let Some(doc) = self.doc.as_mut() else { return };
        let edits = doc.history.clone();
        let turns = (doc.shown != edits).then(|| document::turns_between(&doc.shown, &edits));
        let work = match turns {
            Some(Some(turns)) => {
                let (picture, fit, pose) = (doc.picture.clone(), self.screen, Pose::of(turns));
                cx.background_executor().spawn(async move {
                    let quick = fit.map_or_else(|| picture.clone(), |fit| picture.trimmed(fit));
                    Ok(quick.posed(pose))
                })
            }
            None if !doc.picture.partial || !(doc.want_whole || doc.whole.is_some()) => return,
            _ => {
                let route = doc.onward_route();
                cx.background_executor().spawn(async move { route.run() })
            }
        };
        let generation = self.load_gen;
        self._rest = None;
        self.running = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |viewer, cx| {
                if viewer.load_gen != generation {
                    return;
                }
                viewer.running = None;
                match result {
                    Ok(picture) => viewer.show_edited(edits, picture, cx),
                    Err(err) => viewer.cannot_edit(err, cx),
                }
                viewer.catch_up(cx);
                viewer.crop_after_edits(cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Puts a picture with `edits` on screen.
    pub(super) fn show_edited(&mut self, edits: Vec<Edit>, picture: Picture, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_mut() else { return };
        let mut size = doc.picture.size();
        let old = std::mem::replace(&mut doc.picture, picture.clone());
        let before = std::mem::replace(&mut doc.shown, edits.clone());
        let kept = |level: &Arc<RenderImage>| picture.levels.iter().any(|l| Arc::ptr_eq(l, level));
        // What undo goes back to is in memory: the graphics card needn't have it too.
        for level in old.levels.into_iter().filter(|level| !kept(level)) {
            cx.drop_image(level, None);
        }
        let changed = before != edits;
        if !picture.partial {
            doc.set_whole(edits.clone(), picture);
        }
        if !changed {
            // The same, only sharper.
            return;
        }
        // Turning or flipping while cropping takes the crop rectangle along.
        if let (Some(crop), Some(turns)) = (self.crop.as_mut(), document::turns_between(&before, &edits)) {
            for turn in turns {
                crop.rect = crop.rect.turned(turn, (size.0 as f32, size.1 as f32));
                crop.portrait ^= turn.swaps_sides();
                size = Pose::from(turn).size(size);
            }
        }
        self.finish_glide();
        self.pan = (0., 0.);
    }

    /// The file can't be decoded in full after all (it is gone, or changed):
    /// the edits that needed that are taken back.
    fn cannot_edit(&mut self, err: anyhow::Error, cx: &mut Context<Self>) {
        if let Some(doc) = self.doc.as_mut() {
            doc.history = doc.shown.clone();
            doc.undone.clear();
            doc.want_whole = false;
            doc.no_whole = true;
        }
        self.show_error(format!("Couldn't load the full image. {err}"), cx);
    }

    pub(crate) fn turn(&mut self, turn: Turn, cx: &mut Context<Self>) {
        self.edit(Edit::Turn(turn), cx);
    }

    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) {
        // Undo inside crop mode backs out of the crop first.
        if self.crop.is_some() {
            self.cancel_crop(cx);
            return;
        }
        let undone = self.ready().then(|| self.doc.as_mut()).flatten().and_then(|doc| {
            let edit = doc.history.pop()?;
            doc.undone.push(edit);
            Some(())
        });
        if undone.is_some() {
            self.show_osd("Undo", cx);
            self.catch_up(cx);
        } else if !self.bring_back(cx) {
            self.show_osd("Nothing to undo", cx);
        }
    }

    pub(crate) fn redo(&mut self, cx: &mut Context<Self>) {
        // Not under an unfinished crop: the edit redone could be a crop itself.
        if self.crop.is_some() || !self.ready() {
            return;
        }
        let redone = self.doc.as_mut().and_then(|doc| {
            let edit = doc.undone.pop()?;
            doc.history.push(edit);
            Some(())
        });
        self.show_osd(if redone.is_some() { "Redo" } else { "Nothing to redo" }, cx);
        self.catch_up(cx);
    }

    /// The open image has turns, flips or crops that aren't in any file yet.
    pub(crate) fn unsaved(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.edited())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Doc, KEPT, Route};
    use crate::document::{self, Edit, Pose, Turn};
    use crate::source::tests::{animation, encoded, photo};
    use crate::source::{Decoded, Format, Source};

    const RIGHT: Edit = Edit::Turn(Turn::Right);
    const CROP: Edit = Edit::Crop { x: 10, y: 5, w: 100, h: 200 };

    fn doc(partial: bool) -> Doc {
        let source = Arc::new(Source::from_bytes(encoded(&photo(400, 300), Format::Png)).unwrap());
        let picture = source.whole().unwrap();
        let picture = if partial { picture.trimmed((100, 100)) } else { picture };
        Doc::new(Some("a.png".into()), Decoded { source, picture })
    }

    /// Whatever the way there, the picture is the one a save would write.
    fn check(doc: &Doc) {
        let made = doc.route().run().unwrap();
        let expected = document::replay(doc.source.pixels().unwrap(), Pose::UPRIGHT, &doc.history);
        assert!(!made.partial);
        assert_eq!(made.image(), expected);
    }

    #[test]
    fn every_way_to_a_picture_ends_at_the_same_one() {
        for partial in [false, true] {
            let mut doc = doc(partial);
            assert!(matches!(doc.route(), Route::Source(..)) == partial);
            for step in [&[RIGHT][..], &[RIGHT, CROP], &[RIGHT, CROP, RIGHT], &[RIGHT], &[], &[CROP]] {
                doc.history = step.to_vec();
                check(&doc);
                let made = doc.route().run().unwrap();
                doc.set_whole(doc.history.clone(), made);
            }
        }
    }

    #[test]
    fn undoing_a_crop_starts_from_the_picture_before_it() {
        let mut doc = doc(false);
        doc.history = vec![RIGHT, CROP];
        let cropped = doc.route().run().unwrap();
        doc.set_whole(doc.history.clone(), cropped);
        assert_eq!(doc.kept.len(), 1);
        doc.history = vec![RIGHT];
        assert!(matches!(doc.route(), Route::Turn(..)));
        check(&doc);
        // Only so many are kept.
        for n in 1..6 {
            doc.history =
                [vec![RIGHT], (0..n).map(|i| Edit::Crop { x: 1, y: 1, w: 90 - 2 * i, h: 90 - 2 * i }).collect()]
                    .concat();
            let made = doc.route().run().unwrap();
            doc.set_whole(doc.history.clone(), made);
        }
        assert!(doc.kept.len() <= KEPT);
    }

    #[test]
    fn what_is_let_go_of_comes_back_the_same() {
        let mut doc = doc(false);
        let fit = (100, 100);
        assert!(doc.can_shed(fit));
        let before = doc.picture.clone();
        doc.shed(&before.fitted(fit), fit);
        assert!(doc.picture.partial && doc.whole.is_none());
        assert_eq!(document::level_size(&doc.picture.levels[0]).0, 100);
        // Already as small as it gets.
        assert!(!doc.can_shed(fit));
        check(&doc);
        assert_eq!(doc.route().run().unwrap().image(), before.image());
        doc.history = vec![RIGHT, CROP];
        check(&doc);
    }

    #[test]
    fn only_what_the_file_has_is_let_go_of() {
        let fit = (100, 100);
        let with = |change: fn(&mut Doc)| {
            let mut doc = doc(false);
            change(&mut doc);
            doc.can_shed(fit)
        };
        assert!(!with(|d| d.path = None), "a pasted image is nowhere else");
        assert!(!with(|d| d.history = vec![RIGHT]), "not on screen yet");
        let slow = |d: &mut Doc| {
            let mut source = d.source.without_data();
            source.format = Format::Heic;
            d.source = Arc::new(source);
        };
        assert!(!with(slow), "slow to decode again");
        // The edits can be made again, from the bytes of the file as it was.
        let edited = |d: &mut Doc| (d.shown, d.history) = (vec![RIGHT], vec![RIGHT]);
        assert!(with(edited) && with(|d| d.undone = vec![CROP]) && with(|d| d.own = true));
        // The window needs all of it.
        assert!(!doc(false).can_shed((4000, 3000)));
    }

    /// A document of a file on disk, whose bytes can be let go of.
    fn doc_of_file(folder: &str) -> (std::path::PathBuf, Doc) {
        let dir = crate::save::tests::folder(folder);
        let path = dir.join("a.bmp");
        // Over what is always kept in memory.
        std::fs::write(&path, encoded(&photo(1500, 1000), Format::Bmp)).unwrap();
        let source = Arc::new(Source::read(&path).unwrap());
        let picture = source.whole().unwrap();
        (dir, Doc::new(Some(path), Decoded { source, picture }))
    }

    #[test]
    fn the_file_is_let_go_of_only_while_nothing_was_done_to_it() {
        let (dir, mut doc) = doc_of_file("let-go");
        let fit = (100, 100);
        assert!(doc.source.held() > super::super::SMALL_FILE);
        // Even when the window needs every pixel.
        assert!(doc.can_shed((4000, 3000)));
        // Edited, or saved over: the bytes stay, the pixels go.
        for change in [|d: &mut Doc| (d.shown, d.history) = (vec![CROP], vec![CROP]), |d: &mut Doc| d.own = true] {
            let decoded = Decoded { source: doc.source.clone(), picture: doc.picture.clone() };
            let mut doc = Doc::new(doc.path.clone(), decoded);
            change(&mut doc);
            let picture = doc.picture.edited(&doc.history);
            doc.set_whole(doc.history.clone(), picture.clone());
            doc.picture = picture;
            doc.shed(&doc.picture.fitted(fit), fit);
            assert!(doc.picture.partial && doc.whole.is_none() && doc.kept.is_empty());
            assert!(doc.source.held() > 0);
            std::fs::rename(dir.join("a.bmp"), dir.join("b.bmp")).unwrap();
            check(&doc);
            doc.history.clear();
            check(&doc);
            std::fs::rename(dir.join("b.bmp"), dir.join("a.bmp")).unwrap();
        }
        doc.shed(&doc.picture.fitted(fit), fit);
        assert!(doc.source.held() == 0 && !doc.can_shed(fit));
        // Without them, an edited picture isn't let go of: the file may change.
        let mut edited = doc_of_file("let-go-2").1;
        edited.source = Arc::new(edited.source.without_data());
        (edited.shown, edited.history) = (vec![RIGHT], vec![RIGHT]);
        assert!(!edited.can_shed(fit));
        // They are read again for what needs them.
        check(&doc);
        assert!(doc.source.held() > 0);
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(edited.path.unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn a_whole_picture_is_turned_without_keeping_the_old_one() {
        let mut doc = doc(false);
        doc.history = vec![RIGHT];
        let route = doc.onward_route();
        assert!(matches!(route, Route::TurnOver(..)) && doc.whole.is_none());
        let turned = route.run().unwrap();
        assert_eq!(turned.image(), document::replay(doc.source.pixels().unwrap(), Pose::UPRIGHT, &doc.history));
        doc.set_whole(doc.history.clone(), turned);
        // Nothing to turn, or a crop: it stays.
        assert!(matches!(doc.onward_route(), Route::Turn(..)) && doc.whole.is_some());
        doc.history.push(CROP);
        assert!(matches!(doc.onward_route(), Route::Onward(..)) && doc.whole.is_some());
    }

    #[test]
    fn edited_is_what_differs_from_the_file() {
        let mut doc = doc(false);
        assert!(!doc.edited());
        doc.history = vec![RIGHT, Edit::Turn(Turn::Left)];
        assert!(!doc.edited(), "right and left again is the file");
        doc.history = vec![RIGHT];
        assert!(doc.edited());
        // Saved: undoing that is a change now, and redoing it none.
        doc.saved = doc.history.clone();
        assert!(!doc.edited());
        doc.history.clear();
        assert!(doc.edited());
        doc.path = None;
        doc.history = doc.saved.clone();
        assert!(doc.edited(), "a pasted image isn't in a file");
    }

    #[test]
    fn an_animations_frame_is_edited_not_its_first() {
        let source = Arc::new(Source::from_bytes(animation(3)).unwrap());
        let picture = source.whole().unwrap();
        let mut doc = Doc::new(Some("a.gif".into()), Decoded { source, picture });
        doc.playing.as_mut().unwrap().index = 2;
        doc.whole = None;
        doc.history = vec![RIGHT];
        let made = doc.route().run().unwrap();
        assert_eq!(made.size(), (8, 12));
        assert!(made.image().to_rgb8().get_pixel(2, 2).0[0].abs_diff(100) < 6);
    }
}
