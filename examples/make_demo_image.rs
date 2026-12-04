//! Writes the procedural dusk landscape the README screenshots were taken with.
//!
//! cargo run --release --example make_demo_image -- dusk.jpg

use image::{ImageBuffer, Rgb};

const W: u32 = 3600;
const H: u32 = 2400;

fn main() -> anyhow::Result<()> {
    let out = std::env::args().nth(1).unwrap_or_else(|| "dusk.jpg".into());
    let mut img = ImageBuffer::<Rgb<u8>, Vec<u8>>::new(W, H);
    draw(&mut img);
    img.save(&out)?;
    println!("wrote {out}");
    Ok(())
}

type Color = [f32; 3];

fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn hex(c: u32) -> Color {
    [((c >> 16) & 255) as f32, ((c >> 8) & 255) as f32, (c & 255) as f32]
}

fn hash(x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

/// Height (0 = top, 1 = bottom) of a mountain ridge at `x`.
fn ridge(x: f32, base: f32, amp: f32, freq: f32, seed: f32) -> f32 {
    let u = x * freq;
    let shape = (u + seed).sin() * 0.55 + (u * 2.3 + seed * 1.7).sin() * 0.3 + (u * 5.1 + seed * 0.4).sin() * 0.15;
    base - amp * shape
}

/// Dusk over a still lake: three layers of hills, a low sun, stars, and the
/// whole sky mirrored and darkened below the shoreline.
fn draw(img: &mut ImageBuffer<Rgb<u8>, Vec<u8>>) {
    let (w, h) = (W as f32, H as f32);
    let horizon = 0.58;
    let shore = 0.80;
    let sun = (0.66, horizon - 0.07, 0.045);

    let zenith = hex(0x0f1626);
    let mid = hex(0x2b3456);
    let glow = hex(0xd9774a);
    let haze = hex(0xf0b27a);
    let sun_core = hex(0xfff0d6);
    let layers = [
        (0.60, 0.07, 3.0, 0.4, hex(0x4c4060)),
        (0.68, 0.08, 4.4, 2.1, hex(0x2c2840)),
        (0.78, 0.09, 6.0, 4.2, hex(0x15141d)),
    ];

    let sky = |x: u32, y: u32, gx: f32, gy: f32, ridges: &[f32]| -> Color {
        let mut c = if gy < 0.32 {
            mix(zenith, mid, gy / 0.32)
        } else {
            mix(mid, glow, ((gy - 0.32) / (horizon - 0.32)).powf(1.7))
        };
        c = mix(c, haze, ((gy - horizon + 0.05) / 0.07).max(0.0));

        if gy < 0.38 && hash(x, y) % 2600 == 0 {
            c = mix(c, [255.0, 246.0, 232.0], (1.0 - gy / 0.38) * (0.5 + (hash(y, x) % 50) as f32 / 100.0));
        }

        let (dx, dy) = ((gx - sun.0) * w / h, gy - sun.1);
        let d = (dx * dx + dy * dy).sqrt();
        c = if d < sun.2 { sun_core } else { mix(c, haze, (0.55 * (-(d - sun.2) * 8.0).exp()).min(0.55)) };

        for (i, &(_, _, _, _, color)) in layers.iter().enumerate() {
            if gy >= ridges[i] {
                let depth = ((gy - ridges[i]) * 6.0).min(1.0);
                let rim = mix(color, glow, 0.3 * (1.0 - depth) * (1.0 - i as f32 / 3.0));
                c = mix(rim, color, depth);
            }
        }
        c
    };

    for x in 0..W {
        let gx = x as f32 / w;
        let ridges: Vec<f32> = layers.iter().map(|&(base, amp, freq, seed, _)| ridge(gx, base, amp, freq, seed)).collect();
        for y in 0..H {
            let gy = y as f32 / h;
            let mut c = if gy < shore {
                sky(x, y, gx, gy, &ridges)
            } else {
                // The lake: the scene above, mirrored, with ripples and a darker tint.
                let ripple = ((gy - shore) * 900.0).sin() * 0.002 * (gy - shore) * 10.0;
                let my = (2.0 * shore - gy + ripple).max(0.0);
                let reflected = sky(x, (my * h) as u32, gx, my, &ridges);
                mix(reflected, hex(0x0c1018), 0.35 + (gy - shore) * 1.2)
            };

            let (vx, vy) = (gx - 0.5, gy - 0.5);
            let v = 1.0 - (vx * vx + vy * vy) * 0.5;
            c = [c[0] * v, c[1] * v, c[2] * v];
            img.put_pixel(x, y, Rgb(c.map(|ch| ch.clamp(0.0, 255.0) as u8)));
        }
    }
}
