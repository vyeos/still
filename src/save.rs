//! Writing an image: pixels from the opened file with the edits made to them,
//! in the format asked for, then onto the disk without ever risking the file
//! that is there.
//!
//! A save starts from the file as it was opened, not from what is on screen: 16
//! bits a channel stay 16, and colors stay in the file's own space. What the
//! camera wrote (EXIF) and the color profile come along.
//!
//! On disk ([`put`]) the new file is written beside the old one, in full, and
//! checked; only then does the old one go to the Recycle Bin or Trash and the
//! new one take its name.

use std::borrow::Cow;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context as _, Result, anyhow, bail};
use image::codecs::{gif::GifEncoder, jpeg::JpegEncoder, png::PngEncoder, tiff::TiffEncoder, webp::WebPEncoder};
use image::{DynamicImage, ImageEncoder};

use crate::color::{self, ToSrgb};
use crate::document::{self, Edit, Move, Pose};
use crate::source::{Format, Source, Stamp};
use crate::trash::{self, Trashed};
use crate::{animation, exif, jpeg_turn};

const JPEG_QUALITY: u8 = 100;
/// 1 to 30: how roughly GIF's 256 colors are picked. At 10 it takes a fifth of
/// the time of 1, and looks the same.
const GIF_SPEED: i32 = 10;

/// The image as a file in `format`, with `edits` made to it. `frame` is the one
/// shown, for an animation.
///
/// Without edits, saving in the same format copies the file. A JPEG that was
/// only turned or flipped keeps its pixels as they are where that is possible
/// (see [`jpeg_turn`]).
pub fn encode(source: &Source, edits: &[Edit], frame: usize, format: Format) -> Result<Vec<u8>> {
    let changes = document::moves(Pose::UPRIGHT, edits);
    if changes.is_empty() && format == source.format && !source.cut_short {
        return Ok(source.data()?.to_vec());
    }
    let size = changes.iter().fold(source.size, |size, change| match *change {
        Move::Pose(pose) => pose.size(size),
        Move::Crop { w, h, .. } => (w, h),
    });
    let exif = source.exif.as_deref().and_then(|exif| exif::updated(exif, size));
    if format == Format::Jpeg && source.format == Format::Jpeg && !source.cut_short {
        let turn = match changes[..] {
            [Move::Pose(pose)] => Some(source.pose.then(pose)),
            _ => None,
        };
        if let Some(jpeg) = turn.and_then(|pose| jpeg_turn::turned(&source.data().ok()?, pose, exif.as_deref())) {
            return Ok(jpeg);
        }
    }
    let image = if frame > 0 { animation::frame(source, frame)? } else { source.pixels()? };
    let image = document::replay(image, source.pose, edits);
    write_image(image, format, source.icc.clone(), exif)
}

/// `image` in `format`, with the profile its colors are in and its EXIF, as far
/// as the format has room for them.
fn write_image(image: DynamicImage, format: Format, icc: Option<Vec<u8>>, exif: Option<Vec<u8>>) -> Result<Vec<u8>> {
    let mut image = fitting(image, format);
    let gray = !image.color().has_color();
    let icc = icc.filter(|icc| color::fits(icc, gray));
    let room = matches!(format, Format::Png | Format::Jpeg | Format::WebP | Format::Tiff);
    if let Some(icc) = icc.as_deref().filter(|_| !room) {
        // Without its profile the file would be read as sRGB: make it that.
        if let Some(to_srgb) = ToSrgb::new(icc) {
            let mut rgba = image.to_rgba8();
            to_srgb.rgba(&mut rgba);
            image = fitting(DynamicImage::ImageRgba8(rgba), format);
        }
    }
    let mut out = Cursor::new(Vec::new());
    let (w, h, color) = (image.width(), image.height(), image.color().into());
    fn add(encoder: &mut impl ImageEncoder, icc: Option<Vec<u8>>, exif: Option<Vec<u8>>) {
        // Refused only where there is no room for it.
        icc.map(|icc| encoder.set_icc_profile(icc).ok());
        exif.map(|exif| encoder.set_exif_metadata(exif).ok());
    }
    let written = match format {
        Format::Png => {
            let mut encoder = PngEncoder::new(&mut out);
            add(&mut encoder, icc, exif);
            encoder.write_image(image.as_bytes(), w, h, color)
        }
        Format::Jpeg => {
            let mut encoder = JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY);
            add(&mut encoder, icc, exif);
            encoder.write_image(image.as_bytes(), w, h, color)
        }
        Format::WebP => {
            let mut encoder = WebPEncoder::new_lossless(&mut out);
            add(&mut encoder, icc, exif);
            encoder.write_image(image.as_bytes(), w, h, color)
        }
        Format::Tiff => {
            let mut encoder = TiffEncoder::new(&mut out);
            add(&mut encoder, icc, None);
            let written = encoder.write_image(image.as_bytes(), w, h, color);
            if let (Ok(()), Some(exif)) = (&written, exif) {
                return Ok(exif::into_tiff(out.into_inner(), &exif));
            }
            written
        }
        Format::Gif => GifEncoder::new_with_speed(&mut out, GIF_SPEED).encode(image.as_bytes(), w, h, color),
        Format::Bmp | Format::Ico => image.write_to(&mut out, format.for_image().expect("written by `image`")),
        Format::Avif | Format::Heic => {
            bail!("Still can't save {} files. Pick another ending, such as .png or .jpg.", format.name())
        }
    };
    written.map_err(|err| anyhow!("The image doesn't fit in a {} file: {err}.", format.name()))?;
    Ok(out.into_inner())
}

/// The pixels in a layout `format` can hold.
fn fitting(image: DynamicImage, format: Format) -> DynamicImage {
    let color = image.color();
    let deep = color.bytes_per_pixel() / color.channel_count() > 1;
    match format {
        // No transparency, 8 bits.
        Format::Jpeg => match color.has_color() {
            _ if !color.has_alpha() && !deep => image,
            true => DynamicImage::ImageRgb8(image.to_rgb8()),
            false => DynamicImage::ImageLuma8(image.to_luma8()),
        },
        Format::Gif | Format::Ico => DynamicImage::ImageRgba8(image.to_rgba8()),
        Format::WebP | Format::Bmp if color.has_alpha() => DynamicImage::ImageRgba8(image.to_rgba8()),
        Format::WebP | Format::Bmp => DynamicImage::ImageRgb8(image.to_rgb8()),
        // PNG has no floating point; TIFF no gray with transparency.
        Format::Png if matches!(image, DynamicImage::ImageRgb32F(_)) => DynamicImage::ImageRgb16(image.to_rgb16()),
        Format::Png if matches!(image, DynamicImage::ImageRgba32F(_)) => DynamicImage::ImageRgba16(image.to_rgba16()),
        Format::Tiff if color.has_alpha() && !color.has_color() => {
            if deep {
                DynamicImage::ImageRgba16(image.to_rgba16())
            } else {
                DynamicImage::ImageRgba8(image.to_rgba8())
            }
        }
        _ => image,
    }
}

/// Why a file wasn't written.
#[derive(Debug)]
pub enum Refused {
    /// Another program changed the file since Still read it.
    Changed,
    /// The file there can't go to the Recycle Bin or Trash (a network drive may
    /// have none): writing would lose it for good.
    NoTrash(String),
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for Refused {
    fn from(err: anyhow::Error) -> Self {
        Refused::Failed(err)
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Changed => f.write_str("Another program changed the file."),
            Refused::NoTrash(why) => f.write_str(why),
            Refused::Failed(err) => write!(f, "{err}"),
        }
    }
}

/// What may happen to a file that is in the way.
#[derive(Clone, Copy, Debug, Default)]
pub struct Replace {
    /// The file as Still knows it; anything else there is someone's change.
    pub expected: Option<Stamp>,
    /// What is there is only Still's own last save, or was agreed to be lost.
    pub for_good: bool,
}

/// Writes `bytes` to `path`, and returns the file's stamp. A file that is there
/// goes to the Recycle Bin or Trash first, unless `replace` lets it go.
///
/// Whatever fails, one of the two files is there whole.
pub fn put(path: &Path, bytes: &[u8], replace: Replace) -> Result<Stamp, Refused> {
    put_with(path, bytes, replace, |path| trash::delete(path).map(Some))
}

fn put_with(
    path: &Path,
    bytes: &[u8],
    replace: Replace,
    discard: impl Fn(&Path) -> Result<Option<Trashed>>,
) -> Result<Stamp, Refused> {
    // A link stays one: the file it leads to is replaced.
    let path: Cow<Path> = match fs::symlink_metadata(path) {
        Ok(found) if found.is_symlink() => {
            Cow::Owned(fs::canonicalize(path).context("The link leads to a file that isn't there.")?)
        }
        _ => Cow::Borrowed(path),
    };
    let path = path.as_ref();
    let old = match fs::metadata(path) {
        Ok(found) => Some(found),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(Refused::Failed(anyhow!("Can't reach the file: {}.", plain(&err)))),
    };
    if let Some(old) = &old {
        if old.is_dir() {
            return Err(Refused::Failed(anyhow!("A folder with this name is in the way.")));
        }
        writable(path, old)?;
    }
    check(path, replace)?;

    let temp = Temp::write(path, bytes, old.as_ref())?;
    // Writing took a while: look again before anything is touched.
    check(path, replace)?;
    let trashed = match old {
        Some(_) if !replace.for_good => discard(path).map_err(|err| Refused::NoTrash(err.to_string()))?,
        _ => None,
    };
    temp.rename(path, || trashed.is_some_and(|trashed| trashed.restore().is_ok()))?;
    // The new name reaches the disk too. Not every system or drive can do this.
    #[cfg(unix)]
    if let Some(folder) = path.parent() {
        let _ = File::open(folder).and_then(|folder| folder.sync_all());
    }
    Ok(Stamp::of(path).context("The file was saved, but can't be read back.")?)
}

/// Whether the file is still the one that is to be replaced.
pub fn check(path: &Path, replace: Replace) -> Result<(), Refused> {
    match (replace.expected, Stamp::of(path)) {
        (Some(expected), Ok(now)) if now != expected => Err(Refused::Changed),
        _ => Ok(()),
    }
}

fn writable(path: &Path, found: &fs::Metadata) -> Result<()> {
    if found.permissions().readonly() {
        bail!("The file is read-only. Use Save as, or allow changes to it first.");
    }
    match OpenOptions::new().write(true).open(path) {
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            bail!("You don't have permission to change this file. Use Save as to save it somewhere else.")
        }
        Err(err) => bail!("The file is in use or can't be changed: {}.", plain(&err)),
    }
}

/// An error of the system without its number.
fn plain(err: &std::io::Error) -> String {
    let text = err.to_string();
    text.split(" (os error").next().unwrap_or(&text).trim_end_matches('.').to_string()
}

/// The new file under a name of its own, beside the one it will take. Dropping
/// it removes it.
struct Temp {
    path: PathBuf,
    done: bool,
}

impl Temp {
    fn write(target: &Path, bytes: &[u8], old: Option<&fs::Metadata>) -> Result<Temp> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let (path, file) = loop {
            let n = COUNT.fetch_add(1, Ordering::Relaxed);
            let path = target.with_file_name(format!(".still-{}-{n}.tmp", std::process::id()));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => break (path, file),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => bail!("Can't write to this folder: {}.", plain(&err)),
            }
        };
        let temp = Temp { path, done: false };
        temp.fill(file, bytes).map_err(|err| match err.kind() {
            std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => {
                anyhow!("The disk is full. The file wasn't changed.")
            }
            _ => anyhow!("Can't write the file: {}. It wasn't changed.", plain(&err)),
        })?;
        if let Some(old) = old {
            // Who may read and change it stays as it was, where the drive knows.
            let _ = fs::set_permissions(&temp.path, old.permissions());
        }
        Ok(temp)
    }

    fn fill(&self, mut file: File, bytes: &[u8]) -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        if file.metadata()?.len() != bytes.len() as u64 {
            return Err(std::io::Error::other("part of it is missing"));
        }
        Ok(())
    }

    /// Puts the file in place of the target. If that fails, `undo` puts back what
    /// was there.
    fn rename(mut self, target: &Path, undo: impl FnOnce() -> bool) -> Result<()> {
        if let Err(err) = fs::rename(&self.path, target) {
            if undo() {
                bail!("Can't replace the file: {}.", plain(&err));
            }
            // With the old file gone, this is the only copy here.
            self.done = !target.exists();
            let kept =
                if self.done { format!(" The saved image is in {}.", self.path.display()) } else { String::new() };
            bail!("Can't replace the file: {}.{kept}", plain(&err));
        }
        self.done = true;
        Ok(())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        if !self.done {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::document::Turn;
    use crate::source::Parts;
    use crate::source::tests::{animation, encoded, photo};
    use std::cell::Cell;

    /// An empty folder of the test's own.
    pub fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("still-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn gone(path: &Path) -> Result<Option<Trashed>> {
        fs::remove_file(path)?;
        Ok(None)
    }

    fn no_trash(_: &Path) -> Result<Option<Trashed>> {
        bail!("This drive has no trash.")
    }

    #[test]
    fn what_was_there_comes_back_if_the_new_file_cant_take_its_place() {
        let dir = folder("back");
        let (new, target) = (dir.join("new.png"), dir.join("a.png"));
        // Nothing can take the place of a folder with something in it.
        fs::create_dir_all(target.join("x")).unwrap();
        for undone in [true, false] {
            let temp = Temp::write(&new, b"new", None).unwrap();
            let kept = temp.path.clone();
            let elsewhere = if undone { target.clone() } else { dir.join("none/a.png") };
            let mut asked = false;
            let err = temp.rename(&elsewhere, || {
                asked = true;
                undone
            });
            assert!(asked);
            // The only copy is kept, and the message says where.
            assert_eq!(kept.exists(), !undone);
            assert_eq!(err.unwrap_err().to_string().contains(&*kept.to_string_lossy()), !undone);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    const RIGHT: &[Edit] = &[Edit::Turn(Turn::Right)];
    const CROP: &[Edit] = &[Edit::Crop { x: 3, y: 2, w: 20, h: 10 }];

    #[test]
    fn every_format_comes_back_as_it_was_saved() {
        let source = Source::from_bytes(encoded(&photo(48, 32), Format::Png)).unwrap();
        for format in [Format::Png, Format::Jpeg, Format::Gif, Format::WebP, Format::Bmp, Format::Tiff, Format::Ico] {
            for (edits, size) in [(RIGHT, (32, 48)), (CROP, (20, 10))] {
                let bytes = encode(&source, edits, 0, format).unwrap();
                let back = Source::from_bytes(bytes).unwrap();
                assert_eq!((back.format, back.size), (format, size));
                let expected = document::replay(photo(48, 32), Pose::UPRIGHT, edits).to_rgb8();
                let off =
                    back.pixels().unwrap().to_rgb8().iter().zip(expected.iter()).map(|(a, b)| a.abs_diff(*b)).max();
                let allowed = match format {
                    Format::Jpeg => 40,
                    // 256 colors for all of it.
                    Format::Gif => 80,
                    _ => 0,
                };
                assert!(off.unwrap() <= allowed, "{format:?}: {off:?}");
            }
        }
        assert!(encode(&source, RIGHT, 0, Format::Heic).unwrap_err().to_string().contains("HEIC"));
    }

    #[test]
    fn nothing_to_change_copies_the_file() {
        let animated = animation(3);
        let source = Source::from_bytes(animated.clone()).unwrap();
        assert!(encode(&source, &[], 0, Format::Gif).unwrap() == animated);
        let undone = [Edit::Turn(Turn::Right), Edit::Turn(Turn::Left)];
        assert!(encode(&source, &undone, 0, Format::Gif).unwrap() == animated);
        // Edited, it is the frame shown.
        let one = Source::from_bytes(encode(&source, RIGHT, 2, Format::Gif).unwrap()).unwrap();
        assert_eq!((one.parts, one.size), (Parts::One, (8, 12)));
        assert!(one.pixels().unwrap().to_rgb8().get_pixel(3, 3).0[0].abs_diff(100) < 6);
    }

    #[test]
    fn depth_profile_and_exif_are_kept() {
        let deep = DynamicImage::ImageRgb16(image::ImageBuffer::from_fn(20, 10, |x, y| {
            image::Rgb([x as u16 * 3001, y as u16 * 77, 5])
        }));
        let icc = moxcms::ColorProfile::new_display_p3().encode().unwrap();
        let exif = exif::tests::sample(true, 6);
        let png = write_image(deep.clone(), Format::Png, Some(icc.clone()), Some(exif)).unwrap();
        let source = Source::from_bytes(png).unwrap();
        assert_eq!(source.size, (10, 20), "shown upright");
        for format in [Format::Png, Format::Tiff, Format::Jpeg, Format::WebP] {
            let back = Source::from_bytes(encode(&source, CROP, 0, format).unwrap());
            let back = match back {
                Ok(back) => back,
                Err(err) => panic!("{format:?}: {err}"),
            };
            assert_eq!(back.icc.as_ref(), Some(&icc), "{format:?}");
            assert_eq!(back.pose, Pose::UPRIGHT, "{format:?}: the pixels are turned, not marked");
            let exif = back.exif.expect("EXIF");
            assert!(exif.windows(7).any(|w| w == b"TestCam"), "{format:?}");
            if matches!(format, Format::Png | Format::Tiff) {
                let expected = document::replay(deep.clone(), Turn::Right.into(), CROP);
                assert_eq!(
                    Source::from_bytes(encode(&source, CROP, 0, format).unwrap()).unwrap().pixels().unwrap(),
                    expected
                );
            }
        }
        // No room for a profile: the colors become sRGB instead.
        let bmp = Source::from_bytes(encode(&source, RIGHT, 0, Format::Bmp).unwrap()).unwrap();
        let shown = source.whole().unwrap().edited(RIGHT).image().to_rgb8();
        assert!(bmp.pixels().unwrap().to_rgb8().iter().zip(shown.iter()).all(|(a, b)| a.abs_diff(*b) <= 2));
    }

    #[test]
    fn a_new_file_and_one_in_its_place() {
        let dir = folder("put");
        let path = dir.join("photo.png");
        let first = put_with(&path, b"first", Replace::default(), |_| panic!("nothing to throw away")).unwrap();
        assert_eq!(first, Stamp::of(&path).unwrap());
        let thrown = Cell::new(0);
        let count = |path: &Path| {
            thrown.set(thrown.get() + 1);
            assert_eq!(fs::read(path)?, b"first");
            gone(path)
        };
        let second = put_with(&path, b"second one", Replace { expected: Some(first), for_good: false }, count).unwrap();
        assert_eq!((fs::read(&path).unwrap(), second.len, thrown.get()), (b"second one".to_vec(), 10, 1));
        // Over Still's own last save nothing more goes to the trash.
        put_with(&path, b"third", Replace { expected: Some(second), for_good: true }, |_| panic!("kept")).unwrap();
        assert_eq!((fs::read(&path).unwrap(), names(&dir)), (b"third".to_vec(), vec!["photo.png".to_string()]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_changed_by_someone_else_is_not_replaced() {
        let dir = folder("changed");
        let path = dir.join("a.png");
        fs::write(&path, b"opened").unwrap();
        let expected = Some(Stamp::of(&path).unwrap());
        fs::write(&path, b"changed since").unwrap();
        for for_good in [false, true] {
            let refused = put_with(&path, b"mine", Replace { expected, for_good }, gone).unwrap_err();
            assert!(matches!(refused, Refused::Changed));
        }
        assert_eq!((fs::read(&path).unwrap(), names(&dir).len()), (b"changed since".to_vec(), 1));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn without_a_trash_the_file_stays_until_agreed() {
        let dir = folder("no-trash");
        let path = dir.join("a.png");
        fs::write(&path, b"old").unwrap();
        let refused = put_with(&path, b"new", Replace::default(), no_trash).unwrap_err();
        assert!(matches!(refused, Refused::NoTrash(_)));
        assert_eq!((fs::read(&path).unwrap(), names(&dir).len()), (b"old".to_vec(), 1));
        put_with(&path, b"new", Replace { expected: None, for_good: true }, no_trash).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn read_only_files_are_refused() {
        let dir = folder("read-only");
        let path = dir.join("a.png");
        fs::write(&path, b"old").unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        let refused = put_with(&path, b"new", Replace { expected: None, for_good: true }, gone).unwrap_err();
        assert!(refused.to_string().contains("read-only"), "{refused}");
        assert_eq!((fs::read(&path).unwrap(), names(&dir).len()), (b"old".to_vec(), 1));
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
        // Nor is a folder ever replaced, or written to when it isn't there.
        assert!(put_with(&dir, b"new", Replace::default(), gone).is_err());
        assert!(put_with(&dir.join("none/a.png"), b"new", Replace::default(), gone).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_and_permissions_stay() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = folder("link");
        let (real, link) = (dir.join("real.png"), dir.join("link.png"));
        fs::write(&real, b"old").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
        symlink("real.png", &link).unwrap();
        put_with(&link, b"new", Replace::default(), gone).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read(&real).unwrap(), b"new");
        assert_eq!(fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o640);
        fs::remove_dir_all(dir).unwrap();
    }

    /// A disk with no room: /dev/full takes nothing.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_is_an_error() {
        let temp = Temp { path: "/dev/full".into(), done: true };
        let file = OpenOptions::new().write(true).open("/dev/full").unwrap();
        assert_eq!(temp.fill(file, b"bytes").unwrap_err().kind(), std::io::ErrorKind::StorageFull);
    }
}
