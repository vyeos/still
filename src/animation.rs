//! Animated GIF, WebP and PNG files, frame by frame.
//!
//! A long animation can take gigabytes unpacked, so only the next frames are
//! ever ready: a thread of its own decodes them and waits while [`AHEAD`] of
//! them haven't been shown yet. It ends once no one takes them any more.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
use image::metadata::LoopCount;
use image::{AnimationDecoder, DynamicImage, Frames};

use crate::document::Picture;
use crate::source::{Format, Source};

/// Frames decoded before they are due.
const AHEAD: usize = 2;

/// One frame, ready to show.
pub struct Frame {
    pub picture: Picture,
    /// How long it stays.
    pub shown_for: Duration,
    /// Its place in the file, from 0.
    pub index: usize,
}

/// The frames of an animation in order, over and over as often as the file asks for.
pub fn play(source: Arc<Source>) -> flume::Receiver<Frame> {
    let (send, frames) = flume::bounded(AHEAD);
    let run = move || {
        let Ok(data) = source.data() else { return };
        let mut round = 0;
        // A GIF that doesn't say plays once; `image` takes that for "forever".
        let once =
            source.format == Format::Gif && !data.windows(11).any(|w| w == b"NETSCAPE2.0" || w == b"ANIMEXTS1.0");
        loop {
            let Ok((decoded, count)) = decode(&data, source.format) else { return };
            let mut shown = 0;
            for (index, frame) in decoded.map_while(Result::ok).enumerate() {
                let shown_for = shown_for(frame.delay());
                let picture = source.frame(DynamicImage::ImageRgba8(frame.into_buffer()));
                if send.send(Frame { picture, shown_for, index }).is_err() {
                    return;
                }
                shown += 1;
            }
            round += 1;
            let over = matches!(count, LoopCount::Finite(times) if round >= times.get()) || once;
            // A single frame has nothing to repeat.
            if over || shown < 2 {
                return;
            }
        }
    };
    // Without a thread for it, it stays a still picture.
    let _ = std::thread::Builder::new().name("animation".into()).spawn(run);
    frames
}

/// A frame's pixels as the file has them.
pub fn frame(source: &Source, index: usize) -> Result<DynamicImage> {
    let data = source.data()?;
    let (mut frames, _) = decode(&data, source.format)?;
    let frame = frames.nth(index).context("The animation ends before this frame.")?;
    Ok(DynamicImage::ImageRgba8(frame.map_err(|err| anyhow!("{err}"))?.into_buffer()))
}

fn decode(data: &[u8], format: Format) -> Result<(Frames<'_>, LoopCount)> {
    let data = Cursor::new(data);
    fn frames<'a>(decoder: impl AnimationDecoder<'a>) -> (Frames<'a>, LoopCount) {
        let count = decoder.loop_count();
        (decoder.into_frames(), count)
    }
    Ok(match format {
        Format::Gif => frames(GifDecoder::new(data)?),
        Format::WebP => frames(WebPDecoder::new(data)?),
        Format::Png => frames(PngDecoder::new(data)?.apng()?),
        _ => bail!("Not an animation."),
    })
}

/// Files that ask for no time at all mean "as fast as is usual": a tenth of a
/// second, as every browser has it.
fn shown_for(delay: image::Delay) -> Duration {
    let asked = Duration::from(delay);
    if asked < Duration::from_millis(20) { Duration::from_millis(100) } else { asked }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::tests::animation;

    #[test]
    fn frames_come_in_order_and_start_over() {
        let source = Arc::new(Source::from_bytes(animation(3)).unwrap());
        let frames = play(source.clone());
        // `GifEncoder` writes no loop count, which means once.
        let all: Vec<Frame> = frames.iter().collect();
        assert_eq!(all.iter().map(|f| f.index).collect::<Vec<_>>(), [0, 1, 2]);
        assert!(all.iter().all(|f| f.shown_for == Duration::from_millis(40) && f.picture.size() == (12, 8)));
        for (i, f) in all.iter().enumerate() {
            let there = f.picture.image().to_rgb8().get_pixel(4, 4).0[0];
            assert!(there.abs_diff(i as u8 * 50) < 6);
            assert_eq!(frame(&source, i).unwrap().to_rgb8().get_pixel(4, 4).0[0], there);
        }
        assert!(frame(&source, 3).is_err());
    }

    #[test]
    fn a_looping_file_loops_and_never_runs_ahead() {
        let mut out = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(&mut out, 30);
            encoder.set_repeat(image::codecs::gif::Repeat::Infinite).unwrap();
            for i in 0..2u8 {
                let frame = image::RgbaImage::from_pixel(4, 4, image::Rgba([i * 200, 0, 0, 255]));
                encoder.encode_frame(image::Frame::new(frame)).unwrap();
            }
        }
        let frames = play(Arc::new(Source::from_bytes(out).unwrap()));
        let order: Vec<_> = frames.iter().take(7).map(|f| (f.index, f.shown_for.as_millis())).collect();
        assert_eq!(order.iter().map(|o| o.0).collect::<Vec<_>>(), [0, 1, 0, 1, 0, 1, 0]);
        assert_eq!(order[0].1, 100, "no time given");
        std::thread::sleep(Duration::from_millis(50));
        assert!(frames.len() <= AHEAD);
    }
}
