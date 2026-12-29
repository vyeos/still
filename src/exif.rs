//! EXIF on its way from the opened file to the saved one: everything the camera
//! wrote stays, except what an edit makes wrong. The orientation goes back to
//! upright (the pixels are turned), the size follows, and the small preview,
//! which would still show the picture from before, is dropped.
//!
//! EXIF is a small TIFF file: a header, then directories of 12-byte entries.

/// Tags in the first directory of a TIFF file that describe the picture rather
/// than how its pixels are stored: description, camera, software, dates,
/// author, copyright, and the camera's own directory and the place.
const KEPT: &[u16] = &[0x010d, 0x010e, 0x010f, 0x0110, 0x0131, 0x0132, 0x013b, 0x8298, EXIF_DIR, GPS_DIR];
const PROFILE: u16 = 0x8773;
const ORIENTATION: u16 = 0x0112;
const EXIF_DIR: u16 = 0x8769;
const GPS_DIR: u16 = 0x8825;
const INTEROP_DIR: u16 = 0xa005;
const PIXEL_WIDTH: u16 = 0xa002;
const PIXEL_HEIGHT: u16 = 0xa003;

struct Tiff<'a> {
    bytes: &'a [u8],
    big: bool,
}

/// One entry of a directory: where it is, and what it says.
#[derive(Clone, Copy)]
struct Entry {
    at: usize,
    tag: u16,
    kind: u16,
    count: u32,
}

impl Entry {
    /// Bytes its value takes.
    fn len(&self) -> Option<usize> {
        let each = match self.kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => return None,
        };
        (self.count as usize).checked_mul(each)
    }
}

impl<'a> Tiff<'a> {
    fn new(bytes: &'a [u8]) -> Option<Self> {
        let big = match bytes.get(..4)? {
            b"II*\0" => false,
            b"MM\0*" => true,
            _ => return None,
        };
        Some(Self { bytes, big })
    }

    fn u16(&self, at: usize) -> Option<u16> {
        let b = *self.bytes.get(at..)?.first_chunk()?;
        Some(if self.big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b = *self.bytes.get(at..)?.first_chunk()?;
        Some(if self.big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    }

    /// The entries of the directory at `at`, and where its "next directory" is written.
    fn directory(&self, at: usize) -> Option<(Vec<Entry>, usize)> {
        let count = self.u16(at)? as usize;
        let entries = (0..count)
            .map(|i| {
                let at = at + 2 + i * 12;
                self.bytes.get(at..at + 12)?;
                Some(Entry { at, tag: self.u16(at)?, kind: self.u16(at + 2)?, count: self.u32(at + 4)? })
            })
            .collect::<Option<Vec<_>>>()?;
        Some((entries, at + 2 + count * 12))
    }

    fn value(&self, entry: &Entry) -> Option<&'a [u8]> {
        let len = entry.len()?;
        let at = if len <= 4 { entry.at + 8 } else { self.u32(entry.at + 8)? as usize };
        self.bytes.get(at..at.checked_add(len)?)
    }
}

fn put_u16(out: &mut [u8], at: usize, big: bool, value: u16) {
    out[at..at + 2].copy_from_slice(&if big { value.to_be_bytes() } else { value.to_le_bytes() });
}

fn put_u32(out: &mut [u8], at: usize, big: bool, value: u32) {
    out[at..at + 4].copy_from_slice(&if big { value.to_be_bytes() } else { value.to_le_bytes() });
}

/// EXIF as it is for the saved picture, upright and `size` large. `None` when it
/// can't be read: better none than one that turns the picture again.
pub fn updated(exif: &[u8], size: (u32, u32)) -> Option<Vec<u8>> {
    // Some writers keep JPEG's marker in front of it elsewhere too.
    let exif = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    let tiff = Tiff::new(exif)?;
    let (entries, next) = tiff.directory(tiff.u32(4)? as usize)?;
    let mut out = exif.to_vec();
    let big = tiff.big;
    let number = |out: &mut Vec<u8>, entry: &Entry, value: u32| match entry.kind {
        3 => {
            put_u16(out, entry.at + 8, big, value.min(u16::MAX as u32) as u16);
        }
        4 => put_u32(out, entry.at + 8, big, value),
        _ => {}
    };
    for entry in &entries {
        match entry.tag {
            ORIENTATION => number(&mut out, entry, 1),
            EXIF_DIR => {
                for entry in tiff.directory(tiff.u32(entry.at + 8)? as usize).iter().flat_map(|(entries, _)| entries) {
                    match entry.tag {
                        PIXEL_WIDTH => number(&mut out, entry, size.0),
                        PIXEL_HEIGHT => number(&mut out, entry, size.1),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    // The second directory is the small preview, usually at the very end.
    if let Some(preview) = tiff.u32(next).filter(|at| *at != 0) {
        put_u32(&mut out, next, big, 0);
        let (entries, _) = tiff.directory(preview as usize).unwrap_or_default();
        let number = |tag: u16| entries.iter().find(|e| e.tag == tag).and_then(|e| tiff.u32(e.at + 8));
        if let (Some(at), Some(len)) = (number(0x0201), number(0x0202)) {
            let (at, end) = (at as usize, (at as usize).saturating_add(len as usize).min(out.len()));
            if at < end && at > next {
                if end == out.len() { out.truncate(at) } else { out[at..end].fill(0) }
            }
        }
    }
    Some(out)
}

/// What the camera wrote about the shot, as the file info says it. What it left
/// out, or what makes no sense, is `None`.
#[derive(Debug, Default, PartialEq)]
pub struct Shot {
    pub taken: Option<String>,
    pub camera: Option<String>,
    pub exposure: Option<String>,
}

pub fn shot(exif: &[u8]) -> Option<Shot> {
    let tiff = Tiff::new(exif.strip_prefix(b"Exif\0\0").unwrap_or(exif))?;
    let (first, _) = tiff.directory(tiff.u32(4)? as usize)?;
    let own = first.iter().find(|e| e.tag == EXIF_DIR).and_then(|e| tiff.directory(tiff.u32(e.at + 8)? as usize));
    let own = own.map(|(entries, _)| entries).unwrap_or_default();
    let text = |entries: &[Entry], tag: u16| {
        let value = tiff.value(entries.iter().find(|e| e.tag == tag && e.kind == 2)?)?;
        let value = String::from_utf8_lossy(value.split(|b| *b == 0).next()?);
        let value: String = value.chars().filter(|c| !c.is_control()).take(80).collect();
        Some(value.trim().to_string()).filter(|v| !v.is_empty())
    };
    let number = |tag: u16| {
        let entry = own.iter().find(|e| e.tag == tag)?;
        let value = tiff.value(entry)?;
        let at = value.as_ptr() as usize - tiff.bytes.as_ptr() as usize;
        let number = match entry.kind {
            3 => tiff.u16(at)? as f64,
            4 => tiff.u32(at)? as f64,
            5 => tiff.u32(at)? as f64 / tiff.u32(at + 4)? as f64,
            _ => return None,
        };
        Some(number).filter(|n| n.is_finite() && *n > 0.)
    };
    let exposure: Vec<String> = [
        number(0x829a).map(exposure_time),
        number(0x829d).map(|n| format!("f/{}", short(n))),
        number(0x8827).map(|iso| format!("ISO {iso}")),
        number(0x920a).map(|mm| format!("{} mm", short(mm))),
    ]
    .into_iter()
    .flatten()
    .collect();
    Some(Shot {
        // When it was taken, or a slide scanned. Not the date in the first
        // directory: that is when a program last wrote the file.
        taken: text(&own, 0x9003).or_else(|| text(&own, 0x9004)).and_then(|t| date(&t)),
        camera: camera(text(&first, 0x010f), text(&first, 0x0110)),
        exposure: (!exposure.is_empty()).then(|| exposure.join("  ")),
    })
}

/// "2024:05:12 14:31:08" as "12 May 2024, 14:31".
fn date(text: &str) -> Option<String> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mut numbers = text.split([':', ' ', '-', 'T']).map(|n| n.trim().parse::<usize>());
    let mut next = || numbers.next()?.ok();
    let (year, month, day) = (next()?, next()?, next()?);
    let month = MONTHS.get(month.checked_sub(1)?)?;
    if year == 0 || !(1..=31).contains(&day) {
        return None;
    }
    let time = next().zip(next()).filter(|(h, m)| *h < 24 && *m < 60);
    let time = time.map(|(h, m)| format!(", {h:02}:{m:02}")).unwrap_or_default();
    Some(format!("{day} {month} {year}{time}"))
}

/// The maker's name only where the model doesn't have it already: "Canon EOS
/// R5", but "Apple iPhone 15".
fn camera(make: Option<String>, model: Option<String>) -> Option<String> {
    let (Some(make), Some(model)) = (&make, &model) else { return model.or(make) };
    let first = make.split_whitespace().next().unwrap_or(make);
    let said = model.to_lowercase().starts_with(&first.to_lowercase());
    Some(if said { model.clone() } else { format!("{make} {model}") })
}

/// "1/250 s", "0.5 s", "30 s".
fn exposure_time(seconds: f64) -> String {
    if seconds < 0.3 { format!("1/{:.0} s", 1. / seconds) } else { format!("{} s", short(seconds)) }
}

/// One decimal, where there is one.
fn short(number: f64) -> String {
    let text = format!("{number:.1}");
    text.strip_suffix(".0").map(str::to_string).unwrap_or(text)
}

/// The EXIF a TIFF file holds, as other formats carry it: TIFF spreads it over
/// its own directory, among how the pixels are stored.
pub fn from_tiff(file: &[u8]) -> Option<Vec<u8>> {
    let tiff = Tiff::new(file)?;
    let (entries, _) = tiff.directory(tiff.u32(4)? as usize)?;
    let kept: Vec<Entry> = entries.into_iter().filter(|e| KEPT.contains(&e.tag)).collect();
    if kept.is_empty() {
        return None;
    }
    let mut out = file[..4].to_vec();
    out.extend([0; 4]);
    put_u32(&mut out, 4, tiff.big, 8);
    copy_directory(&tiff, &kept, tiff.big, &mut out)?;
    Some(out)
}

/// Appends a directory and everything it points to, in the byte order `big`
/// says. Entries that make no sense are left out.
fn copy_directory(tiff: &Tiff, entries: &[Entry], big: bool, out: &mut Vec<u8>) -> Option<()> {
    let entries: Vec<(&Entry, &[u8])> = entries.iter().filter_map(|e| Some((e, tiff.value(e)?))).collect();
    let start = out.len();
    out.resize(start + 2 + entries.len() * 12 + 4, 0);
    put_u16(out, start, big, entries.len() as u16);
    for (i, (entry, value)) in entries.iter().enumerate() {
        let at = start + 2 + i * 12;
        put_u16(out, at, big, entry.tag);
        put_u16(out, at + 2, big, entry.kind);
        put_u32(out, at + 4, big, entry.count);
        if matches!(entry.tag, EXIF_DIR | GPS_DIR | INTEROP_DIR) {
            let here = out.len() as u32;
            put_u32(out, at + 8, big, here);
            // No deeper than a TIFF nests: a directory that names itself would never end.
            let deeper = entry.tag == EXIF_DIR;
            let (inner, _) = tiff.directory(tiff.u32(entry.at + 8)? as usize)?;
            let inner: Vec<Entry> = inner
                .into_iter()
                .filter(|e| (e.tag != INTEROP_DIR || deeper) && !matches!(e.tag, EXIF_DIR | GPS_DIR))
                .collect();
            copy_directory(tiff, &inner, big, out)?;
            continue;
        }
        let mut value = value.to_vec();
        if big != tiff.big {
            let unit = match entry.kind {
                3 | 8 => 2,
                4 | 5 | 9 | 10 | 11 | 13 => 4,
                12 => 8,
                _ => 1,
            };
            value.chunks_exact_mut(unit).for_each(<[u8]>::reverse);
        }
        if value.len() <= 4 {
            out[at + 8..at + 8 + value.len()].copy_from_slice(&value);
        } else {
            let here = out.len() as u32;
            put_u32(out, at + 8, big, here);
            out.extend_from_slice(&value);
            if out.len() % 2 == 1 {
                out.push(0);
            }
        }
    }
    Some(())
}

/// The color profile in a TIFF file. `image` gives up on one that is large next
/// to the picture.
pub fn tiff_profile(file: &[u8]) -> Option<Vec<u8>> {
    let tiff = Tiff::new(file)?;
    let (entries, _) = tiff.directory(tiff.u32(4)? as usize)?;
    tiff.value(entries.iter().find(|e| e.tag == PROFILE)?).map(<[u8]>::to_vec)
}

/// Puts EXIF into a TIFF file of one page, where such a file has it: among the
/// entries about the pixels. The file comes back as it was if that can't be done.
pub fn into_tiff(file: Vec<u8>, exif: &[u8]) -> Vec<u8> {
    let added = (|| {
        let exif = Tiff::new(exif)?;
        let (theirs, _) = exif.directory(exif.u32(4)? as usize)?;
        let tiff = Tiff::new(&file)?;
        let (mine, _) = tiff.directory(tiff.u32(4)? as usize)?;
        let theirs: Vec<Entry> =
            theirs.into_iter().filter(|e| KEPT.contains(&e.tag) && mine.iter().all(|m| m.tag != e.tag)).collect();
        // Theirs with all they point to, then one directory that names both.
        let big = tiff.big;
        let mut out = file.clone();
        out.resize(out.len().next_multiple_of(2), 0);
        let copied = out.len();
        copy_directory(&exif, &theirs, big, &mut out)?;
        let count = Tiff::new(&out)?.u16(copied)? as usize;
        let mut lines: Vec<[u8; 12]> = mine.iter().map(|e| *out[e.at..].first_chunk().expect("read before")).collect();
        lines.extend((0..count).map(|i| *out[copied + 2 + i * 12..].first_chunk::<12>().expect("just written")));
        let tag = |line: &[u8; 12]| {
            let tag = [line[0], line[1]];
            if big { u16::from_be_bytes(tag) } else { u16::from_le_bytes(tag) }
        };
        lines.sort_by_key(tag);
        out.resize(out.len().next_multiple_of(2), 0);
        let here = out.len();
        out.resize(here + 2, 0);
        put_u16(&mut out, here, big, lines.len() as u16);
        out.extend(lines.as_flattened());
        out.extend([0; 4]);
        put_u32(&mut out, 4, big, u32::try_from(here).ok()?);
        Some(out)
    })();
    added.unwrap_or(file)
}

/// The orientation it gives, 1 to 8.
#[cfg(test)]
pub fn orientation(exif: &[u8]) -> Option<u8> {
    let tiff = Tiff::new(exif.strip_prefix(b"Exif\0\0").unwrap_or(exif))?;
    let (entries, _) = tiff.directory(tiff.u32(4)? as usize)?;
    let entry = entries.iter().find(|e| e.tag == ORIENTATION && e.kind == 3)?;
    tiff.u16(entry.at + 8).map(|v| v as u8)
}

/// How many pictures a TIFF file holds, one after the other. Smaller copies of
/// a page don't count.
pub fn tiff_pages(file: &[u8]) -> usize {
    // Files past 4 GB have wider numbers: of the entries, an entry, a place.
    let (big, wide) = match file.get(..4) {
        Some(b"II*\0") => (false, false),
        Some(b"MM\0*") => (true, false),
        Some(b"II+\0") => (false, true),
        Some(b"MM\0+") => (true, true),
        _ => return 1,
    };
    let number = |at: usize, len: usize| -> Option<usize> {
        let bytes = file.get(at..at.checked_add(len)?)?;
        let add = |sum: usize, byte: &u8| sum << 8 | *byte as usize;
        Some(if big { bytes.iter().fold(0, add) } else { bytes.iter().rev().fold(0, add) })
    };
    let (count_len, entry_len, place_len) = if wide { (8, 20, 8) } else { (2, 12, 4) };
    let (mut pages, mut seen) = (0, Vec::new());
    let mut at = number(if wide { 8 } else { 4 }, place_len).unwrap_or(0);
    while at != 0 && !seen.contains(&at) && seen.len() < 10_000 {
        seen.push(at);
        let Some(count) = number(at, count_len).filter(|count| *count <= u16::MAX as usize) else { break };
        let first = at + count_len;
        let small = (0..count).map(|i| first + i * entry_len).any(|entry| {
            number(entry, 2) == Some(0x00fe)
                && number(entry + entry_len - place_len, 4).is_some_and(|kind| kind & 1 == 1)
        });
        pages += !small as usize;
        let Some(next) = number(first + count * entry_len, place_len) else { break };
        at = next;
    }
    pages.max(1)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// EXIF with a camera name, an orientation, a size and a small preview.
    pub fn sample(big: bool, orientation: u16) -> Vec<u8> {
        let mut out = if big { b"MM\0*".to_vec() } else { b"II*\0".to_vec() };
        out.resize(200, 0);
        let mut entry = |at: usize, tag: u16, kind: u16, count: u32, value: u32| {
            put_u16(&mut out, at, big, tag);
            put_u16(&mut out, at + 2, big, kind);
            put_u32(&mut out, at + 4, big, count);
            if kind == 3 { put_u16(&mut out, at + 8, big, value as u16) } else { put_u32(&mut out, at + 8, big, value) }
        };
        entry(10, 0x010f, 2, 8, 120);
        entry(22, ORIENTATION, 3, 1, orientation as u32);
        entry(34, EXIF_DIR, 4, 1, 60);
        entry(62, PIXEL_WIDTH, 4, 1, 4000);
        entry(74, PIXEL_HEIGHT, 3, 1, 3000);
        entry(132, 0x0201, 4, 1, 180);
        entry(144, 0x0202, 4, 1, 20);
        put_u32(&mut out, 4, big, 8);
        put_u16(&mut out, 8, big, 3);
        put_u32(&mut out, 46, big, 130);
        put_u16(&mut out, 60, big, 2);
        put_u16(&mut out, 130, big, 2);
        out[120..128].copy_from_slice(b"TestCam\0");
        out[180..].fill(0xaa);
        out
    }

    #[test]
    fn upright_with_the_new_size_and_no_preview() {
        for big in [false, true] {
            let exif = sample(big, 6);
            assert_eq!(orientation(&exif), Some(6));
            let new = updated(&exif, (3000, 4000)).unwrap();
            assert_eq!(orientation(&new), Some(1));
            assert_eq!(new.len(), 180, "the preview at the end is cut off");
            assert_eq!(&new[120..128], b"TestCam\0");
            let tiff = Tiff::new(&new).unwrap();
            assert_eq!((tiff.u32(70), tiff.u16(82), tiff.u32(46)), (Some(3000), Some(4000), Some(0)));
        }
        assert!(updated(b"nonsense", (1, 1)).is_none());
        // Cut short anywhere, it is refused or shortened, never a crash.
        let exif = sample(false, 6);
        for len in 0..exif.len() {
            let _ = updated(&exif[..len], (1, 1));
            let _ = from_tiff(&exif[..len]);
            let _ = tiff_pages(&exif[..len]);
        }
    }

    /// EXIF as a camera writes it: who made it, and the shot.
    pub fn sample_shot(big: bool) -> Vec<u8> {
        let mut out = if big { b"MM\0*".to_vec() } else { b"II*\0".to_vec() };
        out.resize(8, 0);
        put_u32(&mut out, 4, big, 8);
        let ratio = |a: u32, b: u32| {
            let mut value = vec![0; 8];
            put_u32(&mut value, 0, big, a);
            put_u32(&mut value, 4, big, b);
            value
        };
        let mut iso = vec![0; 2];
        put_u16(&mut iso, 0, big, 200);
        let own: Vec<(u16, u16, Vec<u8>)> = vec![
            (0x829a, 5, ratio(1, 250)),
            (0x829d, 5, ratio(28, 10)),
            (0x8827, 3, iso),
            (0x9003, 2, b"2024:05:12 14:31:08\0".to_vec()),
            (0x920a, 5, ratio(350, 10)),
        ];
        let first: Vec<(u16, u16, Vec<u8>)> =
            vec![(0x010f, 2, b"TestCam\0".to_vec()), (0x0110, 2, b"Model One\0".to_vec()), (EXIF_DIR, 4, vec![0; 4])];
        for (last, entries) in [(false, first), (true, own)] {
            let start = out.len();
            out.resize(start + 2 + entries.len() * 12 + 4, 0);
            put_u16(&mut out, start, big, entries.len() as u16);
            for (i, (tag, kind, value)) in entries.iter().enumerate() {
                let at = start + 2 + i * 12;
                let unit = match kind { 5 => 8, 3 => 2, 4 => 4, _ => 1 };
                put_u16(&mut out, at, big, *tag);
                put_u16(&mut out, at + 2, big, *kind);
                put_u32(&mut out, at + 4, big, (value.len() / unit) as u32);
                if value.len() <= 4 {
                    out[at + 8..at + 8 + value.len()].copy_from_slice(value);
                } else {
                    let here = out.len() as u32;
                    put_u32(&mut out, at + 8, big, here);
                    out.extend(value);
                    out.resize(out.len().next_multiple_of(2), 0);
                }
            }
            if !last {
                // The camera's own directory comes next: its entry says where.
                let here = out.len() as u32;
                put_u32(&mut out, start + 2 + 2 * 12 + 8, big, here);
            }
        }
        out
    }

    #[test]
    fn the_shot_as_the_file_info_says_it() {
        for big in [false, true] {
            let exif = sample_shot(big);
            let shot = shot(&exif).unwrap();
            assert_eq!(shot.taken.as_deref(), Some("12 May 2024, 14:31"));
            assert_eq!(shot.camera.as_deref(), Some("TestCam Model One"));
            assert_eq!(shot.exposure.as_deref(), Some("1/250 s  f/2.8  ISO 200  35 mm"));
            for len in 0..exif.len() {
                let _ = super::shot(&exif[..len]);
            }
        }
        // Only a maker: the rest is left out.
        let shot = shot(&sample(false, 6)).unwrap();
        assert_eq!(shot, Shot { camera: Some("TestCam".into()), ..Shot::default() });
    }

    #[test]
    fn odd_values_are_left_out_or_shortened() {
        assert_eq!(date("0000:00:00 00:00:00"), None);
        assert_eq!(date("    :  :     :  :  "), None);
        assert_eq!(date("2024:13:01 10:00:00"), None);
        assert_eq!(date("2024:01:02").as_deref(), Some("2 Jan 2024"));
        let camera = |make: &str, model: &str| camera(Some(make.into()), Some(model.into())).unwrap();
        assert_eq!(camera("Canon", "Canon EOS R5"), "Canon EOS R5");
        assert_eq!(camera("NIKON CORPORATION", "NIKON Z 6"), "NIKON Z 6");
        assert_eq!(camera("Apple", "iPhone 15"), "Apple iPhone 15");
        assert_eq!([0.004, 0.5, 30., 1.3].map(exposure_time), ["1/250 s", "0.5 s", "30 s", "1.3 s"]);
    }

    #[test]
    fn a_tiff_files_own_tags_become_exif() {
        let exif = from_tiff(&sample(true, 6)).unwrap();
        // Orientation is about the pixels: it stays behind.
        assert_eq!(orientation(&exif), None);
        let tiff = Tiff::new(&exif).unwrap();
        let (entries, _) = tiff.directory(8).unwrap();
        assert_eq!(entries.iter().map(|e| e.tag).collect::<Vec<_>>(), [0x010f, EXIF_DIR]);
        assert_eq!(tiff.value(&entries[0]), Some(&b"TestCam\0"[..]));
        let (inner, _) = tiff.directory(tiff.u32(entries[1].at + 8).unwrap() as usize).unwrap();
        assert_eq!(inner.iter().map(|e| e.tag).collect::<Vec<_>>(), [PIXEL_WIDTH, PIXEL_HEIGHT]);
    }

    #[test]
    fn exif_goes_into_a_tiff_in_its_byte_order() {
        let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(6, 4, image::Rgb([9, 200, 40])));
        let file = crate::source::tests::encoded(&image, crate::source::Format::Tiff);
        for big in [false, true] {
            let with = into_tiff(file.clone(), &sample(big, 6));
            assert_eq!(image::load_from_memory(&with).unwrap(), image);
            assert_eq!(tiff_pages(&with), 1);
            let back = from_tiff(&with).unwrap();
            let tiff = Tiff::new(&back).unwrap();
            let (entries, _) = tiff.directory(8).unwrap();
            assert_eq!(entries.iter().map(|e| e.tag).collect::<Vec<_>>(), [0x010f, EXIF_DIR]);
            let (inner, _) = tiff.directory(tiff.u32(entries[1].at + 8).unwrap() as usize).unwrap();
            assert_eq!(tiff.u32(inner[0].at + 8), Some(4000));
        }
        assert_eq!(into_tiff(file.clone(), b"nonsense"), file);
    }
}
