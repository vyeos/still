//! Textures on their way out. Freeing one at once would crash on Linux: a key
//! press draws without presenting, so the texture's upload can still be waiting,
//! and GPUI 0.2 panics when a texture goes before its upload.
//!
//! What a render retires is presented without it, and every waiting upload made,
//! by the end of the next tick. The tick after that frees it.

use std::sync::Arc;

use gpui::RenderImage;

#[derive(Default)]
pub struct Leaving {
    textures: Vec<(usize, Arc<RenderImage>)>,
    /// How many renders have retired something.
    batches: usize,
}

impl Leaving {
    /// Call on every render, before painting. `shown` are the textures it may
    /// paint: one of them that was leaving (undo can bring it back) stays.
    /// Returns the batch to free two ticks from now, if anything is in it.
    pub fn render(&mut self, retired: Vec<Arc<RenderImage>>, shown: &[Arc<RenderImage>]) -> Option<usize> {
        let before = self.batches;
        if !retired.is_empty() {
            self.batches += 1;
            self.textures.extend(retired.into_iter().map(|texture| (self.batches, texture)));
        }
        self.textures.retain(|(_, texture)| !shown.iter().any(|s| Arc::ptr_eq(s, texture)));
        (self.batches != before).then_some(self.batches)
    }

    /// The textures to free now that `batch` had its two ticks.
    pub fn free(&mut self, batch: usize) -> Vec<Arc<RenderImage>> {
        self.textures.extract_if(.., |(of, _)| *of <= batch).map(|(_, texture)| texture).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::RenderImage;
    use image::{Frame, RgbaImage};

    use super::Leaving;

    fn texture() -> Arc<RenderImage> {
        Arc::new(RenderImage::new([Frame::new(RgbaImage::new(1, 1))]))
    }

    fn same(a: &[Arc<RenderImage>], b: &[&Arc<RenderImage>]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
    }

    #[test]
    fn each_batch_waits_for_its_own_turn() {
        let (a, b) = (texture(), texture());
        let mut leaving = Leaving::default();
        assert_eq!(leaving.render(vec![], &[]), None);
        let first = leaving.render(vec![a.clone()], &[]).unwrap();
        let second = leaving.render(vec![b.clone()], &[]).unwrap();
        assert!(same(&leaving.free(first), &[&a]));
        assert!(same(&leaving.free(second), &[&b]));
        // Nothing is held on to.
        assert_eq!((Arc::strong_count(&a), Arc::strong_count(&b)), (1, 1));
    }

    #[test]
    fn a_texture_that_comes_back_is_not_freed_under_the_picture() {
        let a = texture();
        let mut leaving = Leaving::default();
        let first = leaving.render(vec![a.clone()], &[]).unwrap();
        // Undone before its time was up, then replaced again.
        assert_eq!(leaving.render(vec![], std::slice::from_ref(&a)), None);
        let second = leaving.render(vec![a.clone()], &[]).unwrap();
        assert!(leaving.free(first).is_empty());
        assert!(same(&leaving.free(second), &[&a]));
        // Gone and back between two renders.
        let third = leaving.render(vec![a.clone()], std::slice::from_ref(&a)).unwrap();
        assert!(leaving.free(third).is_empty());
    }
}
