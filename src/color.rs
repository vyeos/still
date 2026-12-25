//! Color profiles: from the space an image is in to sRGB, which is what the
//! window shows.

use moxcms::{ColorProfile, DataColorSpace, Layout, Transform8BitExecutor, TransformOptions};
use rayon::prelude::*;
use std::sync::Arc;

/// Pixels converted at a time by one core.
const RUN: usize = 4096;

/// From an embedded profile to sRGB, both 8 bits a channel.
pub struct ToSrgb {
    transform: Arc<Transform8BitExecutor>,
    gray: bool,
}

impl ToSrgb {
    /// `None` when there is nothing to do: the profile can't be read, isn't for
    /// RGB or gray pixels, or is sRGB as it is (most are).
    pub fn new(icc: &[u8]) -> Option<ToSrgb> {
        let profile = ColorProfile::new_from_slice(icc).ok()?;
        let gray = match profile.color_space {
            DataColorSpace::Rgb => false,
            DataColorSpace::Gray => true,
            _ => return None,
        };
        let from = if gray { Layout::Gray } else { Layout::Rgba };
        let srgb = ColorProfile::new_srgb();
        let transform = profile.create_transform_8bit(from, &srgb, Layout::Rgba, TransformOptions::default()).ok()?;
        let to_srgb = ToSrgb { transform, gray };
        (!to_srgb.changes_nothing()).then_some(to_srgb)
    }

    /// Tries colors from all over the space: a profile within a step of sRGB
    /// everywhere is sRGB, whatever it calls itself.
    fn changes_nothing(&self) -> bool {
        let steps = [0u8, 32, 64, 96, 128, 160, 192, 224, 255];
        let gray = self.gray;
        let mut colors: Vec<u8> = steps
            .iter()
            .flat_map(|&b| steps.map(|g| (b, g)))
            .flat_map(|(b, g)| steps.map(|r| (b, g, r)))
            .flat_map(|(b, g, r)| if gray { [r, r, r, 255] } else { [b, g, r, 255] })
            .collect();
        let before = colors.clone();
        self.bgra(&mut colors);
        colors.iter().zip(&before).all(|(a, b)| a.abs_diff(*b) <= 1)
    }

    /// Converts BGRA pixels in place, across cores. Alpha stays as it is.
    pub fn bgra(&self, pixels: &mut [u8]) {
        self.convert(pixels, true);
    }

    /// The same for RGBA pixels.
    pub fn rgba(&self, pixels: &mut [u8]) {
        self.convert(pixels, false);
    }

    fn convert(&self, pixels: &mut [u8], swapped: bool) {
        let channels = if self.gray { 1 } else { 4 };
        pixels.par_chunks_mut(RUN * 4).for_each_init(
            || (vec![0u8; RUN * channels], vec![0u8; RUN * 4]),
            |(from, to), run| {
                let run = run.as_chunks_mut::<4>().0;
                let (from, to) = (&mut from[..run.len() * channels], &mut to[..run.len() * 4]);
                if self.gray {
                    from.iter_mut().zip(run.iter()).for_each(|(f, p)| *f = p[0]);
                } else {
                    for (f, &[a, b, c, alpha]) in from.as_chunks_mut::<4>().0.iter_mut().zip(run.iter()) {
                        *f = if swapped { [c, b, a, alpha] } else { [a, b, c, alpha] };
                    }
                }
                if self.transform.transform(from, to).is_err() {
                    return;
                }
                for (p, &[r, g, b, _]) in run.iter_mut().zip(to.as_chunks::<4>().0) {
                    *p = if swapped { [b, g, r, p[3]] } else { [r, g, b, p[3]] };
                }
            },
        );
    }
}

/// Whether a profile is for pixels like these: gray ones, or RGB.
pub fn fits(icc: &[u8], gray: bool) -> bool {
    icc.get(16..20) == Some(if gray { b"GRAY" } else { b"RGB " })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_is_left_alone() {
        let icc = ColorProfile::new_srgb().encode().unwrap();
        assert!(ToSrgb::new(&icc).is_none());
        assert!(fits(&icc, false) && !fits(&icc, true));
        assert!(ToSrgb::new(b"not a profile").is_none());
    }

    #[test]
    fn wide_colors_are_converted_and_alpha_kept() {
        let icc = ColorProfile::new_display_p3().encode().unwrap();
        let p3 = ToSrgb::new(&icc).expect("Display P3 isn't sRGB");
        // Display P3's (200, 100, 100) is a stronger red in sRGB: about (215, 93, 97).
        let mut rgba = [200u8, 100, 100, 7].repeat(RUN + 3);
        let mut bgra = [100u8, 100, 200, 7].repeat(RUN + 3);
        p3.rgba(&mut rgba);
        p3.bgra(&mut bgra);
        for (p, q) in rgba.as_chunks::<4>().0.iter().zip(bgra.as_chunks::<4>().0) {
            assert!(p[0].abs_diff(215) <= 3 && p[1].abs_diff(93) <= 3 && p[2].abs_diff(97) <= 3, "{p:?}");
            assert_eq!((p[3], [q[2], q[1], q[0]]), (7, [p[0], p[1], p[2]]));
        }
        // Gray has no color to gain.
        let mut gray = [128u8, 128, 128, 255];
        p3.rgba(&mut gray);
        assert!(gray[..3].iter().all(|v| v.abs_diff(128) <= 1));
    }
}
