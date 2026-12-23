//! Turning a JPEG without loss.
//!
//! JPEG stores blocks of frequencies, not pixels. A turned or flipped picture is
//! the same frequencies in another order, some with their sign changed, so it can
//! be written without rounding anything again. That works when the sides that are
//! mirrored hold a whole number of blocks (nearly every camera's photos do);
//! where they don't, and for the rarer kinds of JPEG, [`turned`] gives `None` and
//! the picture is encoded again.

use crate::document::Pose;

/// The order a block's 64 frequencies are written in, as places in rows of 8.
const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54,
    47, 55, 62, 63,
];

type Block = [i16; 64];

/// One color channel.
struct Plane {
    id: u8,
    /// Blocks of it in one unit of the picture, across and down.
    h: usize,
    v: usize,
    quant: u8,
    /// Blocks in a row and in a column, whole units.
    cols: usize,
    rows: usize,
    blocks: Vec<Block>,
}

/// A code table for reading: what each 16-bit window starts with.
struct Codes {
    /// (length, value) by the first 9 bits; length 0 for longer codes.
    quick: [(u8, u8); 512],
    /// By length: one past the largest code, and where its values start.
    end: [i32; 18],
    first: [i32; 17],
    values: Vec<u8>,
}

impl Codes {
    fn new(counts: &[u8; 16], values: &[u8]) -> Option<Codes> {
        let mut codes = Codes { quick: [(0, 0); 512], end: [0; 18], first: [0; 17], values: values.to_vec() };
        let (mut code, mut index) = (0i32, 0usize);
        for len in 1..=16usize {
            let count = counts[len - 1] as usize;
            codes.first[len] = index as i32 - code;
            for _ in 0..count {
                if code >= 1 << len {
                    return None;
                }
                if len <= 9 {
                    let from = (code as usize) << (9 - len);
                    codes.quick[from..from + (1 << (9 - len))].fill((len as u8, *values.get(index)?));
                }
                code += 1;
                index += 1;
            }
            codes.end[len] = code;
            code <<= 1;
        }
        Some(codes)
    }
}

/// Bits out of a scan, with the zeros stuffed after 0xff left out.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
    held: u64,
    count: u32,
}

impl Bits<'_> {
    fn fill(&mut self) {
        while self.count <= 56 {
            let byte = match self.bytes.get(self.at) {
                Some(0xff) => match self.bytes.get(self.at + 1) {
                    Some(0) => {
                        self.at += 2;
                        0xff
                    }
                    // A marker: the scan's bits end here.
                    _ => return,
                },
                Some(&byte) => {
                    self.at += 1;
                    byte
                }
                None => return,
            };
            self.held |= (byte as u64) << (56 - self.count);
            self.count += 8;
        }
    }

    /// `None` when the bits ran out: the file is damaged or cut short.
    fn code(&mut self, codes: &Codes) -> Option<u8> {
        if self.count < 16 {
            self.fill();
        }
        let (len, value) = codes.quick[(self.held >> 55) as usize];
        if len > 0 {
            self.skip(len as u32)?;
            return Some(value);
        }
        for len in 10..=16usize {
            let code = (self.held >> (64 - len)) as i32;
            if code < codes.end[len] {
                self.skip(len as u32)?;
                return codes.values.get((code + codes.first[len]) as usize).copied();
            }
        }
        None
    }

    fn skip(&mut self, len: u32) -> Option<()> {
        self.count = self.count.checked_sub(len)?;
        self.held <<= len;
        Some(())
    }

    /// A signed number of `len` bits.
    fn number(&mut self, len: u32) -> Option<i32> {
        if len == 0 {
            return Some(0);
        }
        if self.count < len {
            self.fill();
        }
        let value = (self.held >> (64 - len)) as i32;
        self.skip(len)?;
        Some(if value < 1 << (len - 1) { value - (1 << len) + 1 } else { value })
    }

    /// Past the restart marker expected here.
    fn restart(&mut self) -> Option<()> {
        (self.held, self.count) = (0, 0);
        while *self.bytes.get(self.at)? != 0xff || matches!(self.bytes.get(self.at + 1)?, 0 | 0xff) {
            self.at += 1;
        }
        let found = (0xd0..=0xd7).contains(&self.bytes[self.at + 1]);
        self.at += 2;
        found.then_some(())
    }
}

/// `jpeg` posed, with `exif` (if any) in place of its own. `None` when it can't
/// be done without loss.
pub fn turned(jpeg: &[u8], pose: Pose, exif: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut quants: [Option<[u16; 64]>; 4] = [None; 4];
    let mut dc: [Option<Codes>; 4] = Default::default();
    let mut ac: [Option<Codes>; 4] = Default::default();
    let mut planes: Vec<Plane> = Vec::new();
    let (mut width, mut height) = (0usize, 0usize);
    let (mut restart, mut scanned) = (0usize, 0usize);
    let mut kept: Vec<&[u8]> = Vec::new();

    let mut at = 2;
    if !jpeg.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    loop {
        while jpeg.get(at..at + 2)? == [0xff, 0xff] {
            at += 1;
        }
        let kind = jpeg[at + 1];
        if jpeg[at] != 0xff {
            return None;
        }
        if kind == 0xd9 {
            break;
        }
        let len = u16::from_be_bytes(*jpeg.get(at + 2..)?.first_chunk()?) as usize;
        let segment = jpeg.get(at..at + 2 + len)?;
        let body = segment.get(4..)?;
        at += 2 + len;
        match kind {
            // Plain and extended JPEG, 8 bits a channel.
            0xc0 | 0xc1 => {
                if !planes.is_empty() || *body.first()? != 8 {
                    return None;
                }
                let number = |i: usize| Some(u16::from_be_bytes(*body.get(i..)?.first_chunk()?) as usize);
                (height, width) = (number(1)?, number(3)?);
                let parts = body.get(6..)?.as_chunks::<3>().0;
                if width == 0 || height == 0 || parts.len() != body[5] as usize || !(1..=4).contains(&parts.len()) {
                    return None;
                }
                for &[id, sampling, quant] in parts {
                    let (h, v) = ((sampling >> 4) as usize, (sampling & 15) as usize);
                    // With one channel there is nothing to be sampled against.
                    let (h, v) = if parts.len() == 1 { (1, 1) } else { (h, v) };
                    if !(1..=4).contains(&h) || !(1..=4).contains(&v) || quant > 3 {
                        return None;
                    }
                    planes.push(Plane { id, h, v, quant, cols: 0, rows: 0, blocks: Vec::new() });
                }
                let (h, v) = most(&planes);
                // Mirrored sides: the padding that fills the last unit would
                // come first.
                if (pose.flip_x && width % (8 * h) != 0) || (pose.flip_y && height % (8 * v) != 0) {
                    return None;
                }
                for plane in &mut planes {
                    (plane.cols, plane.rows) = (width.div_ceil(8 * h) * plane.h, height.div_ceil(8 * v) * plane.v);
                    plane.blocks = vec![[0; 64]; plane.cols * plane.rows];
                }
            }
            0xc4 => {
                let mut rest = body;
                while let Some((&which, after)) = rest.split_first() {
                    let counts: &[u8; 16] = after.first_chunk()?;
                    let total = counts.iter().map(|c| *c as usize).sum::<usize>();
                    let values = after.get(16..16 + total)?;
                    let codes = Codes::new(counts, values)?;
                    let tables = if which >> 4 == 0 { &mut dc } else { &mut ac };
                    *tables.get_mut((which & 15) as usize)? = Some(codes);
                    rest = &after[16 + total..];
                }
            }
            0xdb => {
                let mut rest = body;
                while let Some((&which, after)) = rest.split_first() {
                    let wide = which >> 4 == 1;
                    let len = if wide { 128 } else { 64 };
                    let raw = after.get(..len)?;
                    let mut quant = [0u16; 64];
                    for (i, place) in ZIGZAG.iter().enumerate() {
                        quant[*place as usize] =
                            if wide { u16::from_be_bytes([raw[2 * i], raw[2 * i + 1]]) } else { raw[i] as u16 };
                    }
                    *quants.get_mut((which & 15) as usize)? = Some(quant);
                    rest = &after[len..];
                }
            }
            0xdd => restart = u16::from_be_bytes(*body.first_chunk()?) as usize,
            0xda => {
                let parts = body.get(1..1 + 2 * *body.first()? as usize)?.as_chunks::<2>().0;
                let scan: Vec<(usize, usize, usize)> = parts
                    .iter()
                    .map(|&[id, tables]| {
                        let plane = planes.iter().position(|p| p.id == id)?;
                        Some((plane, (tables >> 4) as usize, (tables & 15) as usize))
                    })
                    .collect::<Option<_>>()?;
                scanned += scan.len();
                at = read_scan(jpeg, at, (width, height), &mut planes, &scan, (&dc, &ac), restart)?;
                // On to the next marker, past whatever fills the gap.
                while *jpeg.get(at)? != 0xff || matches!(jpeg.get(at + 1)?, 0 | 0xff) {
                    at += 1;
                }
            }
            // Every other way of coding pixels: progressive, lossless, arithmetic.
            0xc2..=0xcf => return None,
            0xe0..=0xef | 0xfe => {
                if keep(kind, body) {
                    kept.push(segment);
                }
            }
            _ => {}
        }
    }
    if planes.is_empty() || scanned != planes.len() {
        return None;
    }
    for plane in &mut planes {
        pose_plane(plane, pose);
    }
    if pose.swap {
        quants.iter_mut().flatten().for_each(|quant| {
            let old = *quant;
            (0..64).for_each(|i| quant[i] = old[(i % 8) * 8 + i / 8]);
        });
        std::mem::swap(&mut width, &mut height);
    }
    write(&planes, &quants, (width, height), &kept, exif)
}

/// The most blocks any channel has in a unit, across and down.
fn most(planes: &[Plane]) -> (usize, usize) {
    planes.iter().fold((1, 1), |(h, v), p| (h.max(p.h), v.max(p.v)))
}

/// Whether what a segment says is still true of the turned picture. Its EXIF is
/// written anew; pictures stored behind this one (a phone's second lens, a video,
/// brightness for HDR screens) don't come along, nor does what points to them.
fn keep(kind: u8, body: &[u8]) -> bool {
    let has = |text: &[u8]| body.windows(text.len()).any(|w| w == text);
    match kind {
        0xe0 => body.starts_with(b"JFIF\0") && body.get(12..14) == Some(&[0, 0]),
        0xe1 if body.starts_with(b"Exif\0\0") => false,
        0xe1 => ![&b"Orientation"[..], b"MotionPhoto", b"MicroVideo", b"hdrgm", b"Container"].iter().any(|t| has(t)),
        0xe2 => !body.starts_with(b"MPF\0"),
        _ => true,
    }
}

fn read_scan(
    jpeg: &[u8],
    at: usize,
    (width, height): (usize, usize),
    planes: &mut [Plane],
    scan: &[(usize, usize, usize)],
    (dc, ac): (&[Option<Codes>; 4], &[Option<Codes>; 4]),
    restart: usize,
) -> Option<usize> {
    let (h, v) = most(planes);
    let mut bits = Bits { bytes: jpeg, at, held: 0, count: 0 };
    let mut last = [0i32; 4];
    let tables =
        scan.iter().map(|&(_, d, a)| Some((dc.get(d)?.as_ref()?, ac.get(a)?.as_ref()?))).collect::<Option<Vec<_>>>()?;
    // A channel on its own is written block by block, without the padding.
    let alone = scan.len() == 1;
    let (cols, rows) = if let [(plane, ..)] = scan {
        let plane = &planes[*plane];
        ((width * plane.h).div_ceil(h * 8), (height * plane.v).div_ceil(v * 8))
    } else {
        (width.div_ceil(8 * h), height.div_ceil(8 * v))
    };
    for unit in 0..cols * rows {
        if restart > 0 && unit > 0 && unit % restart == 0 {
            bits.restart()?;
            last = [0; 4];
        }
        let (x, y) = (unit % cols, unit / cols);
        for (i, &(plane, ..)) in scan.iter().enumerate() {
            let plane = &mut planes[plane];
            let (across, down) = if alone { (1, 1) } else { (plane.h, plane.v) };
            for j in 0..across * down {
                let place = (y * down + j / across) * plane.cols + x * across + j % across;
                read_block(&mut bits, tables[i], &mut last[i], &mut plane.blocks[place])?;
            }
        }
    }
    // Bytes read ahead were never past the marker that ends the scan.
    Some(bits.at)
}

fn read_block(bits: &mut Bits, (dc, ac): (&Codes, &Codes), last: &mut i32, block: &mut Block) -> Option<()> {
    let len = bits.code(dc)?;
    if len > 15 {
        return None;
    }
    *last += bits.number(len as u32)?;
    block[0] = i16::try_from(*last).ok()?;
    let mut i = 1;
    while i < 64 {
        let code = bits.code(ac)?;
        let (zeros, len) = ((code >> 4) as usize, (code & 15) as u32);
        if len == 0 {
            if zeros != 15 {
                break;
            }
            i += 16;
            continue;
        }
        i += zeros;
        *block.get_mut(*ZIGZAG.get(i)? as usize)? = bits.number(len)? as i16;
        i += 1;
    }
    Some(())
}

fn pose_plane(plane: &mut Plane, pose: Pose) {
    use rayon::prelude::*;
    let Pose { swap, flip_x, flip_y } = pose;
    // Where each frequency comes from, and whether its sign changes: mirroring
    // turns over every wave with an odd number of half turns across the block.
    let from: [(u8, i16); 64] = std::array::from_fn(|i| {
        let (u, v) = if swap { (i / 8, i % 8) } else { (i % 8, i / 8) };
        let odd = (flip_x && u % 2 == 1) ^ (flip_y && v % 2 == 1);
        ((v * 8 + u) as u8, if odd { -1 } else { 1 })
    });
    let old = std::mem::take(&mut plane.blocks);
    let (cols, rows) = (plane.cols, plane.rows);
    if swap {
        std::mem::swap(&mut plane.cols, &mut plane.rows);
        std::mem::swap(&mut plane.h, &mut plane.v);
    }
    let across = plane.cols;
    let mut new = vec![[0i16; 64]; old.len()];
    new.par_chunks_mut(across).enumerate().for_each(|(y, line)| {
        for (x, block) in line.iter_mut().enumerate() {
            let (sx, sy) = if swap { (y, x) } else { (x, y) };
            let (sx, sy) = (if flip_x { cols - 1 - sx } else { sx }, if flip_y { rows - 1 - sy } else { sy });
            let source = &old[sy * cols + sx];
            for (to, (place, sign)) in block.iter_mut().zip(from) {
                *to = source[place as usize] * sign;
            }
        }
    });
    plane.blocks = new;
}

/// What a block is written as: codes with the bits that follow each. `put` gets
/// (table is for the first value, code, bits, number of bits).
fn block_codes(block: &Block, last: &mut i32, mut put: impl FnMut(bool, u8, u32, u32)) {
    let number = |value: i32| {
        let len = 32 - value.unsigned_abs().leading_zeros();
        let bits = if value < 0 { value - 1 } else { value } as u32 & ((1u32 << len) - 1);
        (bits, len)
    };
    let (bits, len) = number(block[0] as i32 - *last);
    *last = block[0] as i32;
    put(true, len as u8, bits, len);
    let mut zeros = 0;
    for place in &ZIGZAG[1..] {
        let value = block[*place as usize];
        if value == 0 {
            zeros += 1;
            continue;
        }
        while zeros > 15 {
            put(false, 0xf0, 0, 0);
            zeros -= 16;
        }
        let (bits, len) = number(value as i32);
        put(false, (zeros << 4) as u8 | len as u8, bits, len);
        zeros = 0;
    }
    if zeros > 0 {
        put(false, 0, 0, 0);
    }
}

/// Calls `each` for the blocks of the picture in the order they are written.
fn in_order(planes: &[Plane], mut each: impl FnMut(usize, &Block)) {
    let (cols, rows) = (planes[0].cols / planes[0].h, planes[0].rows / planes[0].v);
    for unit in 0..cols * rows {
        let (x, y) = (unit % cols, unit / cols);
        for (i, plane) in planes.iter().enumerate() {
            for j in 0..plane.h * plane.v {
                each(i, &plane.blocks[(y * plane.v + j / plane.h) * plane.cols + x * plane.h + j % plane.h]);
            }
        }
    }
}

/// The shortest codes for values that come up `counts` often: how many there are
/// of each length, the values in order, and (code, length) by value. JPEG allows
/// at most 16 bits and never a code of all ones.
fn shortest(counts: &[u32; 256]) -> ([u8; 16], Vec<u8>, [(u32, u32); 256]) {
    let mut freq = [0u64; 257];
    counts.iter().zip(&mut freq).for_each(|(c, f)| *f = *c as u64);
    // One that is never used takes the code of all ones.
    freq[256] = 1;
    let mut size = [0usize; 257];
    let mut other = [usize::MAX; 257];
    loop {
        let least = |not: usize| (0..257).filter(|i| freq[*i] > 0 && *i != not).min_by_key(|i| (freq[*i], 257 - *i));
        let Some(mut a) = least(usize::MAX) else { break };
        let Some(mut b) = least(a) else { break };
        freq[a] += freq[b];
        freq[b] = 0;
        loop {
            size[a] += 1;
            if other[a] == usize::MAX {
                break;
            }
            a = other[a];
        }
        other[a] = b;
        loop {
            size[b] += 1;
            if other[b] == usize::MAX {
                break;
            }
            b = other[b];
        }
    }
    let mut lengths = [0usize; 258];
    size.iter().filter(|s| **s > 0).for_each(|s| lengths[*s] += 1);
    // Codes longer than 16 bits: pair by pair, one goes under a shorter code.
    for i in (17..258).rev() {
        while lengths[i] > 0 {
            let j = (1..i - 1).rev().find(|j| lengths[*j] > 0).expect("a shorter code");
            lengths[i] -= 2;
            lengths[i - 1] += 1;
            lengths[j + 1] += 2;
            lengths[j] -= 1;
        }
    }
    if let Some(longest) = (1..=16).rev().find(|i| lengths[*i] > 0) {
        lengths[longest] -= 1;
    }
    let mut values: Vec<u8> = (0..=255u8).filter(|v| size[*v as usize] > 0).collect();
    values.sort_by_key(|v| (size[*v as usize], *v));
    let (mut codes, mut code, mut next) = ([(0, 0); 256], 0u32, values.iter());
    for len in 1..=16 {
        for value in next.by_ref().take(lengths[len]) {
            codes[*value as usize] = (code, len as u32);
            code += 1;
        }
        code <<= 1;
    }
    (std::array::from_fn(|i| lengths[i + 1] as u8), values, codes)
}

fn write(
    planes: &[Plane],
    quants: &[Option<[u16; 64]>; 4],
    (width, height): (usize, usize),
    kept: &[&[u8]],
    exif: Option<&[u8]>,
) -> Option<Vec<u8>> {
    // One pair of tables for the first channel (light), one for the others.
    let table = |plane: usize| plane.min(1);
    let mut counts = [[[0u32; 256]; 2]; 2];
    let mut last = [0; 4];
    in_order(planes, |i, block| {
        block_codes(block, &mut last[i], |dc, code, _, _| counts[table(i)][dc as usize][code as usize] += 1);
    });
    let tables = counts.map(|pair| pair.map(|counts| shortest(&counts)));

    let mut out = vec![0xff, 0xd8];
    let mut segment = |kind: u8, body: &[u8]| {
        out.extend([0xff, kind]);
        out.extend(u16::try_from(body.len() + 2).ok()?.to_be_bytes());
        out.extend(body);
        Some(())
    };
    let (jfif, others): (Vec<&[u8]>, Vec<&[u8]>) = kept.iter().partition(|s| s[1] == 0xe0);
    jfif.iter().try_for_each(|s| segment(s[1], &s[4..]))?;
    if let Some(exif) = exif {
        segment(0xe1, &[b"Exif\0\0", exif].concat())?;
    }
    others.iter().try_for_each(|s| segment(s[1], &s[4..]))?;
    for (i, quant) in quants.iter().enumerate() {
        let Some(quant) = quant.filter(|_| planes.iter().any(|p| p.quant as usize == i)) else { continue };
        let wide = quant.iter().any(|q| *q > 255);
        let mut body = vec![(wide as u8) << 4 | i as u8];
        for place in ZIGZAG {
            let value = quant[place as usize].to_be_bytes();
            body.extend(&value[!wide as usize..]);
        }
        segment(0xdb, &body)?;
    }
    let mut frame = vec![8];
    frame.extend(u16::try_from(height).ok()?.to_be_bytes());
    frame.extend(u16::try_from(width).ok()?.to_be_bytes());
    frame.push(planes.len() as u8);
    planes.iter().for_each(|p| frame.extend([p.id, (p.h << 4 | p.v) as u8, p.quant]));
    let wide = quants.iter().flatten().flatten().any(|q| *q > 255);
    segment(if wide { 0xc1 } else { 0xc0 }, &frame)?;
    for (i, pair) in tables.iter().take(planes.len()).enumerate() {
        for (dc, (lengths, values, _)) in pair.iter().enumerate() {
            let mut body = vec![((dc == 0) as u8) << 4 | i as u8];
            body.extend(lengths);
            body.extend(values);
            segment(0xc4, &body)?;
        }
    }
    let mut scan = vec![planes.len() as u8];
    planes.iter().enumerate().for_each(|(i, p)| scan.extend([p.id, (table(i) << 4 | table(i)) as u8]));
    scan.extend([0, 63, 0]);
    segment(0xda, &scan)?;

    let (mut held, mut count) = (0u64, 0u32);
    let mut push = |out: &mut Vec<u8>, bits: u32, len: u32| {
        held = held << len | bits as u64;
        count += len;
        while count >= 8 {
            count -= 8;
            let byte = (held >> count) as u8;
            out.push(byte);
            if byte == 0xff {
                out.push(0);
            }
        }
    };
    let mut last = [0; 4];
    in_order(planes, |i, block| {
        block_codes(block, &mut last[i], |dc, code, bits, len| {
            let (prefix, prefix_len) = tables[table(i)][dc as usize].2[code as usize];
            push(&mut out, prefix, prefix_len);
            push(&mut out, bits, len);
        });
    });
    // The last byte is filled up with ones.
    push(&mut out, 0x7f, 7);
    out.extend([0xff, 0xd9]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Turn, pose_image};
    use crate::exif;
    use image::{DynamicImage, ExtendedColorType, ImageEncoder, RgbImage, codecs::jpeg};

    fn poses() -> Vec<Pose> {
        let turns = [Turn::Right, Turn::Left, Turn::FlipH, Turn::FlipV];
        let mut all: Vec<Pose> = turns.map(Pose::from).to_vec();
        all.extend([
            Pose::of([Turn::Right, Turn::Right]),
            Pose::of([Turn::Right, Turn::FlipH]),
            Pose::of([Turn::Left, Turn::FlipH]),
        ]);
        all
    }

    /// Something with detail in every block, nowhere the same twice.
    fn picture(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
            let noise = x.wrapping_mul(7919).wrapping_add(y.wrapping_mul(104_729)) >> 3;
            image::Rgb([(x * 2 + noise % 23) as u8, (y * 3 + noise % 41) as u8, (x + y * 2) as u8])
        }))
    }

    fn jpeg(image: &DynamicImage, quality: u8) -> Vec<u8> {
        let mut out = Vec::new();
        jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode_image(image).unwrap();
        out
    }

    fn pixels(jpeg: &[u8]) -> DynamicImage {
        image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).unwrap()
    }

    #[test]
    fn turning_moves_pixels_and_changes_none() {
        for gray in [false, true] {
            let image = picture(96, 64);
            let image = if gray { DynamicImage::ImageLuma8(image.to_luma8()) } else { image };
            let from = jpeg(&image, 85);
            let before = pixels(&from);
            for pose in poses() {
                let to = turned(&from, pose, None).unwrap_or_else(|| panic!("{pose:?}"));
                let (after, expected) = (pixels(&to), pose_image(&before, pose));
                assert_eq!((after.width(), after.height()), (expected.width(), expected.height()));
                // The way back to pixels rounds once: off by one or two, not by JPEG's loss.
                let off = after.as_bytes().iter().zip(expected.as_bytes()).map(|(a, b)| a.abs_diff(*b)).max();
                assert!(off <= Some(3), "{pose:?}: {off:?}");
            }
        }
    }

    #[test]
    fn four_turns_are_the_same_frequencies_again() {
        let from = turned(&jpeg(&picture(160, 96), 92), Pose::UPRIGHT, None).unwrap();
        let mut now = from.clone();
        for _ in 0..4 {
            now = turned(&now, Turn::Right.into(), None).unwrap();
        }
        assert!(now == from);
        for flip in [Turn::FlipH, Turn::FlipV] {
            let there = turned(&from, flip.into(), None).unwrap();
            assert!(there != from && turned(&there, flip.into(), None).unwrap() == from);
        }
    }

    #[test]
    fn sides_with_part_of_a_block_are_left_to_the_encoder() {
        let from = jpeg(&picture(100, 64), 90);
        assert!(turned(&from, Turn::FlipH.into(), None).is_none());
        // Mirrors up and down only: the odd side stays at the end.
        let to = turned(&from, Turn::FlipV.into(), None).unwrap();
        assert_eq!(pixels(&to).width(), 100);
        let to = turned(&from, Turn::Right.into(), None).unwrap();
        assert_eq!((pixels(&to).width(), pixels(&to).height()), (64, 100));
        assert!(turned(&from, Turn::Left.into(), None).is_none());
    }

    #[test]
    fn what_the_camera_wrote_comes_along() {
        let mut from = Vec::new();
        let mut encoder = jpeg::JpegEncoder::new_with_quality(&mut from, 90);
        encoder.set_exif_metadata(exif::tests::sample(false, 6)).unwrap();
        encoder.set_icc_profile(b"a profile".to_vec()).unwrap();
        encoder.write_image(picture(64, 64).as_bytes(), 64, 64, ExtendedColorType::Rgb8).unwrap();
        let new = exif::updated(&exif::tests::sample(false, 6), (64, 64)).unwrap();
        let to = turned(&from, Turn::Right.into(), Some(&new)).unwrap();
        let source = crate::source::Source::from_bytes(to).unwrap();
        assert_eq!(source.exif, Some(new));
        assert_eq!(source.icc.as_deref(), Some(&b"a profile"[..]));
        assert_eq!(source.pose, Pose::UPRIGHT);
    }

    #[test]
    fn damaged_files_are_refused_not_fatal() {
        let from = jpeg(&picture(64, 48), 80);
        for len in 0..from.len() - 2 {
            assert!(turned(&from[..len], Turn::FlipH.into(), None).is_none(), "{len}");
        }
        for at in (2..from.len()).step_by(3) {
            let mut bad = from.clone();
            bad[at] ^= 0x5a;
            let _ = turned(&bad, Turn::Right.into(), None);
        }
    }

    /// Color stored at half the detail, as cameras do: files made by other
    /// encoders, with their restart markers.
    #[test]
    fn camera_like_sampling() {
        let samples: [&[u8]; 3] = [
            include_bytes!("../tests/data/half-both.jpg"),
            include_bytes!("../tests/data/half-across-restarts.jpg"),
            include_bytes!("../tests/data/half-down.jpg"),
        ];
        for from in samples {
            let before = pixels(from);
            for pose in poses() {
                let to = turned(from, pose, None).unwrap();
                let (after, expected) = (pixels(&to), pose_image(&before, pose));
                let off: u64 =
                    after.as_bytes().iter().zip(expected.as_bytes()).map(|(a, b)| a.abs_diff(*b) as u64).sum();
                // Spreading the color out again isn't the same both ways round.
                assert!(off < 3 * after.as_bytes().len() as u64, "{pose:?}: {off}");
            }
        }
        // Progressive files are encoded again instead.
        assert!(turned(include_bytes!("../tests/data/progressive.jpg"), Turn::Right.into(), None).is_none());
    }
}
