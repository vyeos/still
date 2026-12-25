//! What a HEIC or AVIF file says about its picture: which way up it is, its
//! colors, and its EXIF. The pixels are someone else's work ([`crate::avif`],
//! [`crate::heic`]); not all of those hand this on.
//!
//! Both are HEIF files: boxes in boxes, each a length, a four-letter name and
//! what is in it.

use image::DynamicImage;
use moxcms::{CicpProfile, ColorProfile, MatrixCoefficients};

use crate::document::{Pose, Turn};

/// A picture from such a file, as the decoder left it.
pub struct Found {
    pub image: DynamicImage,
    /// How it still has to turn.
    pub pose: Pose,
    pub icc: Option<Vec<u8>>,
    pub exif: Option<Vec<u8>>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Notes {
    pub pose: Pose,
    pub icc: Option<Vec<u8>>,
    pub exif: Option<Vec<u8>>,
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.rest.split_at_checked(len)?;
        self.rest = rest;
        Some(taken)
    }

    fn number(&mut self, len: usize) -> Option<usize> {
        Some(self.take(len)?.iter().fold(0, |sum, byte| sum << 8 | *byte as usize))
    }

    /// The version of a box that has one; its flags are left out.
    fn version(&mut self) -> Option<usize> {
        self.number(4).map(|n| n >> 24)
    }
}

/// The boxes in `bytes`: names and contents.
fn boxes(bytes: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut reader = Reader { rest: bytes };
    std::iter::from_fn(move || {
        let all = reader.rest;
        let (len, name) = (reader.number(4)?, reader.take(4)?);
        let (len, head) = match len {
            0 => (all.len(), 8),
            1 => (reader.number(8)?, 16),
            len => (len, 8),
        };
        let body = all.get(head..len)?;
        reader.rest = &all[len..];
        Some((name, body))
    })
}

fn find<'a>(bytes: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(bytes).find(|(found, _)| found == name).map(|(_, body)| body)
}

/// The size of the main picture as stored, before any turn, without what is cut
/// off its edges (HEVC stores whole blocks).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn stored_size(file: &[u8]) -> Option<(u32, u32)> {
    let meta = find(file, b"meta")?.get(4..)?;
    let properties = properties(meta, main_item(meta)?)?;
    let body = |wanted: &[u8; 4]| properties.iter().find(|(name, _)| *name == wanted).map(|(_, body)| *body);
    if let Some(cut) = body(b"clap") {
        // Fractions, but for whole pixels.
        let mut reader = Reader { rest: cut };
        let mut side = || Some((reader.number(4)? as u32).checked_div(reader.number(4)? as u32)?);
        return Some((side()?, side()?));
    }
    let mut reader = Reader { rest: body(b"ispe")?.get(4..)? };
    Some((reader.number(4)? as u32, reader.number(4)? as u32))
}

/// Everything it says about the main picture. What can't be read is left out.
pub fn notes(file: &[u8]) -> Notes {
    let mut notes = Notes::default();
    let Some(meta) = find(file, b"meta").and_then(|m| m.get(4..)) else { return notes };
    if let Some(main) = main_item(meta) {
        for (name, body) in properties(meta, main).unwrap_or_default() {
            let first = body.first().copied().unwrap_or(0);
            match name {
                b"irot" => notes.pose = (0..first & 3).fold(notes.pose, |pose, _| pose.then(Turn::Left.into())),
                b"imir" => notes.pose = notes.pose.then(if first & 1 == 0 { Turn::FlipV } else { Turn::FlipH }.into()),
                b"colr" => match body.get(..4) {
                    Some(b"prof" | b"rICC") => notes.icc = Some(body[4..].to_vec()),
                    // Numbers for a well-known space, unless there is a profile too.
                    Some(b"nclx") if notes.icc.is_none() => notes.icc = known_space(&body[4..]),
                    _ => {}
                },
                _ => {}
            }
        }
        notes.exif = exif(file, meta, main);
    }
    notes
}

/// Whether the boxes the file is made of are all there.
pub fn complete(file: &[u8]) -> bool {
    let mut rest = file;
    while !rest.is_empty() {
        let mut reader = Reader { rest };
        let len = match (reader.number(4), reader.number(4)) {
            (Some(1), Some(_)) => reader.number(8),
            // The last one goes to the end of the file.
            (Some(0), Some(_)) => return true,
            (len, Some(_)) => len,
            _ => None,
        };
        match len.filter(|len| *len >= 8).and_then(|len| rest.get(len..)) {
            Some(after) => rest = after,
            None => return false,
        }
    }
    true
}

fn main_item(meta: &[u8]) -> Option<usize> {
    let mut reader = Reader { rest: find(meta, b"pitm")? };
    let wide = reader.version()? > 0;
    reader.number(if wide { 4 } else { 2 })
}

/// The boxes that describe `item`, in the order they apply.
fn properties(meta: &[u8], item: usize) -> Option<Vec<(&[u8], &[u8])>> {
    let all = find(meta, b"iprp")?;
    let list: Vec<_> = boxes(find(all, b"ipco")?).collect();
    let mut found = Vec::new();
    for (_, body) in boxes(all).filter(|(name, _)| *name == b"ipma") {
        let long = body.get(3)? & 1 == 1;
        let mut reader = Reader { rest: body };
        let id_len = if reader.version()? > 0 { 4 } else { 2 };
        for _ in 0..reader.number(4)? {
            let id = reader.number(id_len)?;
            for _ in 0..reader.number(1)? {
                // The top bit says a reader has to understand it.
                let index = if long { reader.number(2)? & 0x7fff } else { reader.number(1)? & 0x7f };
                if id == item {
                    found.extend(index.checked_sub(1).and_then(|i| list.get(i)));
                }
            }
        }
    }
    Some(found)
}

/// A profile for the color space that ITU's numbers in `nclx` name. `None` for
/// sRGB, and for the HDR ones, which can't be shown as they are meant anyway.
fn known_space(nclx: &[u8]) -> Option<Vec<u8>> {
    let mut reader = Reader { rest: nclx };
    let (primaries, transfer) = (reader.number(2)? as u8, reader.number(2)? as u8);
    if primaries <= 2 || transfer <= 2 || matches!(transfer, 16 | 18) {
        return None;
    }
    let profile = ColorProfile::new_from_cicp(CicpProfile {
        color_primaries: primaries.try_into().ok()?,
        transfer_characteristics: transfer.try_into().ok()?,
        matrix_coefficients: MatrixCoefficients::Identity,
        full_range: true,
    });
    profile.encode().ok()
}

/// The EXIF written about `main`: an item of its own that refers to it.
fn exif(file: &[u8], meta: &[u8], main: usize) -> Option<Vec<u8>> {
    let mut reader = Reader { rest: find(meta, b"iinf")? };
    let wide = reader.version()? > 0;
    reader.number(if wide { 4 } else { 2 })?;
    let items = boxes(reader.rest).filter(|(name, _)| *name == b"infe").filter_map(|(_, body)| {
        let mut reader = Reader { rest: body };
        let version = reader.version()?;
        let id = reader.number(if version > 2 { 4 } else { 2 })?;
        reader.number(2)?;
        (version >= 2 && reader.take(4)? == b"Exif").then_some(id)
    });
    let about = |item: &usize| match find(meta, b"iref") {
        Some(refs) => {
            let id_len = if refs.first().is_some_and(|version| *version > 0) { 4 } else { 2 };
            boxes(refs.get(4..).unwrap_or_default()).filter(|(name, _)| *name == b"cdsc").any(|(_, body)| {
                let mut reader = Reader { rest: body };
                let mut next = |len| reader.number(len);
                next(id_len) == Some(*item) && (0..next(2).unwrap_or(0)).any(|_| next(id_len) == Some(main))
            })
        }
        None => true,
    };
    let bytes = place(file, meta, items.into_iter().find(about)?)?;
    // It starts with how far in the TIFF header is.
    let skip = Reader { rest: &bytes }.number(4)?;
    bytes.get(skip.checked_add(4)?..).map(<[u8]>::to_vec)
}

/// The bytes of an item, wherever in the file they are.
fn place(file: &[u8], meta: &[u8], item: usize) -> Option<Vec<u8>> {
    let mut reader = Reader { rest: find(meta, b"iloc")? };
    let version = reader.version()?;
    let lens = reader.number(2)?;
    let (offset_len, len_len, base_len) = (lens >> 12, lens >> 8 & 15, lens >> 4 & 15);
    let index_len = if version > 0 { lens & 15 } else { 0 };
    let id_len = if version > 1 { 4 } else { 2 };
    for _ in 0..reader.number(id_len)? {
        let id = reader.number(id_len)?;
        let from_meta = version > 0 && reader.number(2)? & 15 == 1;
        reader.number(2)?;
        let base = reader.number(base_len)?;
        let mut bytes = Vec::new();
        for _ in 0..reader.number(2)? {
            reader.number(index_len)?;
            let (offset, len) = (reader.number(offset_len)?, reader.number(len_len)?);
            if id == item {
                let from = if from_meta { find(meta, b"idat")? } else { file };
                let start = base.checked_add(offset)?;
                bytes.extend_from_slice(from.get(start..start.checked_add(len)?)?);
            }
        }
        if id == item {
            return Some(bytes);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{color, exif};

    #[test]
    fn a_phones_photo_has_its_turn_colors_and_exif() {
        let file = include_bytes!("../tests/data/turned.heic");
        let notes = notes(file);
        assert_eq!((notes.pose, stored_size(file)), (Turn::Right.into(), Some((64, 48))));
        assert!(color::fits(&notes.icc.unwrap(), false));
        assert!(exif::updated(&notes.exif.unwrap(), (1, 1)).unwrap().windows(7).any(|w| w == b"TestCam"));
        // Cut short or damaged, it says less, and never fails.
        for len in 0..file.len() {
            super::notes(&file[..len]);
            let mut bad = file.to_vec();
            bad[len] = !bad[len];
            super::notes(&bad);
        }
    }

    #[test]
    fn spaces_known_by_number() {
        // Display P3 with sRGB's curve, as phones write it.
        let icc = known_space(&[0, 12, 0, 13, 0, 6, 0x80]).unwrap();
        assert!(color::ToSrgb::new(&icc).is_some());
        assert!(known_space(&[0, 1, 0, 13, 0, 6, 0x80]).is_none());
        assert!(known_space(&[0, 9, 0, 16, 0, 9, 0x80]).is_none());
    }
}
