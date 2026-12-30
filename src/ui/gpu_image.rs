//! Pictures that are only on the graphics card.

use std::sync::Arc;

use gpui::{Bounds, Corners, Pixels, RenderImage, Window, point, px, size};
use image::{Frame, RgbaImage};

/// An image whose pixels leave the memory once it was painted.
///
/// GPUI copies them into a texture then, and finds that by the image's id from
/// there on, but the image keeps its pixels too. So after the first paint this
/// swaps the image for an empty one with the same id.
///
/// To GPUI the image is gone then: it frees the texture after the first frame
/// that did without it. So a frame that doesn't paint an image that is to stay
/// has to [`hold`](GpuImage::hold) it, and dropping this is all it takes to let
/// go of the texture.
pub struct GpuImage(Arc<RenderImage>);

/// The texture is gone (the graphics card was reset): it has to be made again.
pub struct Lost;

impl GpuImage {
    pub fn new(image: Arc<RenderImage>) -> Self {
        Self(image)
    }

    fn in_memory(&self) -> bool {
        self.0.as_bytes(0).is_some_and(|bytes| !bytes.is_empty())
    }

    /// Paints it. Only while its window draws.
    pub fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window) -> Result<(), Lost> {
        // An empty image without its texture can't be painted, which GPUI reports.
        window.paint_image(bounds, bounds, Corners::default(), self.0.clone(), 0, false).map_err(|_| Lost)?;
        if self.in_memory() {
            let mut empty = RenderImage::new(vec![Frame::new(RgbaImage::new(0, 0))]);
            empty.id = self.0.id;
            self.0 = Arc::new(empty);
        }
        Ok(())
    }

    /// Keeps the texture for another frame without showing it.
    pub fn hold(&mut self, window: &mut Window) -> Result<(), Lost> {
        if self.in_memory() {
            return Ok(());
        }
        // Far outside the window: GPUI counts it as painted, then clips it away.
        self.paint(Bounds::new(point(px(-9999.), px(-9999.)), size(px(1.), px(1.))), window)
    }
}
