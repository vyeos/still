//! Prints an image to a file through the system's printing, without a dialog.
//! macOS prints only from the main thread, which the usual test harness keeps for
//! itself, so this is a program of its own.

#[cfg(target_os = "macos")]
#[path = "../src/print/macos.rs"]
#[allow(dead_code)]
mod system;

/// What `src/print/macos.rs` needs of `src/print/mod.rs`.
#[cfg(target_os = "macos")]
pub struct Job {
    pub title: String,
    pub pixels: image::RgbImage,
}

#[cfg(target_os = "macos")]
#[allow(dead_code)]
pub enum Outcome {
    Cancelled,
}

#[cfg(target_os = "macos")]
fn main() {
    use image::Rgb;

    let dir = std::env::temp_dir().join(format!("still-print-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Red over blue, higher than wide.
    let color = |y| if y < 300 { Rgb([220, 20, 20]) } else { Rgb([20, 20, 220]) };
    let job = Job { title: "a".into(), pixels: image::RgbImage::from_fn(300, 600, |_, y| color(y)) };
    let (pdf, png) = (dir.join("page.pdf"), dir.join("page.png"));
    assert!(system::print_to_file(&job, &pdf).unwrap());

    let drawn = std::process::Command::new("sips")
        .args(["-s", "format", "png"])
        .arg(&pdf)
        .arg("--out")
        .arg(&png)
        .output()
        .unwrap();
    assert!(drawn.status.success(), "{drawn:?}");
    let page = image::open(&png).unwrap().to_rgba8();
    let (w, h) = page.dimensions();
    assert!(h > w, "the paper stands");
    let is = |x: u32, y: u32, r: bool, b: bool| {
        // Where nothing is printed there is paper.
        let p = page.get_pixel(x, y).0;
        let p = if p[3] == 0 { [255; 4] } else { p };
        assert!((p[0] > 150, p[2] > 150) == (r, b), "{x},{y} of {w}x{h}: {p:?}");
    };
    is(w / 2, h / 4, true, false);
    is(w / 2, h * 3 / 4, false, true);
    is(2, h / 2, true, true);
    std::fs::remove_dir_all(dir).unwrap();
    println!("printed to a file");
}

#[cfg(not(target_os = "macos"))]
fn main() {
    println!("only on macOS");
}
