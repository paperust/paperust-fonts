//! The structure of `.epdfont` files, versions 1 and 2 (little-endian; README.md has the
//! specification): where the tables lie, checked against the length of the file, and the
//! decoding of their records. Both the bytes in memory and a file read in place go through
//! [`ReadAt`].

use std::num::{NonZeroU8, NonZeroU32};

use crate::epdfont::{FontError, Glyph};

pub(crate) const MAGIC: [u8; 4] = *b"EPDF";
pub(crate) const HEADER_SIZE: usize = 16;

/// Version 1: a fixed header, metrics and three tables one after the other.
pub(crate) const V1: u16 = 1;
const V1_METRICS_SIZE: usize = 18;
pub(crate) const V1_INTERVAL_SIZE: u8 = 12;
pub(crate) const V1_GLYPH_SIZE: u8 = 14;

/// Version 2: a directory of tagged sections.
pub(crate) const V2: u16 = 2;
pub(crate) const DIRECTORY_ENTRY_SIZE: usize = 12;
/// More sections than this is damage: a version 2 file has six kinds today.
pub(crate) const MAX_SECTIONS: u16 = 64;
pub(crate) const TAG_METRICS: [u8; 4] = *b"METR";
pub(crate) const TAG_CMAP: [u8; 4] = *b"CMAP";
pub(crate) const TAG_GLYPHS: [u8; 4] = *b"GLYF";
pub(crate) const TAG_BITMAPS: [u8; 4] = *b"BITS";
pub(crate) const TAG_KERNING: [u8; 4] = *b"KERN";
pub(crate) const TAG_NAMES: [u8; 4] = *b"NAME";
/// The fields of `METR` this reader knows; a longer section has fields of later writers.
pub(crate) const METRICS_SIZE: u32 = 12;
/// The header of the record arrays `CMAP` and `GLYF`: record size, reserved, count.
pub(crate) const ARRAY_HEADER_SIZE: u32 = 8;
pub(crate) const INTERVAL_SIZE: u32 = 12;
pub(crate) const GLYPH_SIZE: u32 = 16;
/// The header of `KERN`: cell size, reserved, left and right class counts.
pub(crate) const KERNING_HEADER_SIZE: u32 = 8;
/// The header of `NAME` (count, reserved) and its entries (id, length, offset).
pub(crate) const NAMES_HEADER_SIZE: u32 = 4;
pub(crate) const NAME_ENTRY_SIZE: u32 = 8;
/// The tallest line a font may have: the height of the largest screen, about.
pub(crate) const MAX_LINE_HEIGHT: u16 = 1024;
/// Advances and kerning of version 2 are in sixteenths of a pixel.
pub(crate) const UNITS_PER_PIXEL: u16 = 16;

/// Reads bytes at an offset: from the bytes of a font in memory, or from its file.
pub(crate) trait ReadAt {
    /// Fills `buf` from `offset`; a range past the end is [`FontError::Corrupt`].
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), FontError>;
}

impl ReadAt for &[u8] {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), FontError> {
        let start = usize::try_from(offset).map_err(|_| FontError::Corrupt)?;
        let bytes = start.checked_add(buf.len()).and_then(|end| self.get(start..end)).ok_or(FontError::Corrupt)?;
        buf.copy_from_slice(bytes);
        Ok(())
    }
}

pub(crate) fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

pub(crate) fn i16_at(bytes: &[u8], offset: usize) -> i16 {
    i16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

pub(crate) fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
}

/// An array of fixed-size records in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Records {
    pub(crate) offset: u32,
    pub(crate) count: u32,
    /// The size of one record in the file, at least the size this reader decodes; at most 255
    /// bytes (records of 12 and 16 bytes leave room to grow).
    pub(crate) size: u8,
}

impl Records {
    pub(crate) fn at(&self, index: u32) -> u64 {
        u64::from(self.offset) + u64::from(index) * u64::from(self.size)
    }
}

/// The class kerning of version 2: a matrix of left by right classes (format 0), or its rows
/// with only the pairs that kern (format 1, sparse).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kerning {
    /// The cells (format 0) or the index of the rows (format 1).
    pub(crate) offset: u32,
    /// 1 or 2 bytes, signed.
    pub(crate) cell_size: NonZeroU8,
    pub(crate) left_classes: u16,
    pub(crate) right_classes: u16,
    /// Format 1: `left_classes + 1` u16 starts of the rows in the pairs that follow them, then
    /// the pairs, a u8 right class and a cell each, sorted by the right class in each row.
    pub(crate) sparse: bool,
}

impl Kerning {
    /// The kerning of two classes in sixteenths of a pixel, read with `read` (an offset in the
    /// file and the bytes to fill); 0 for class 0, a class past the matrix, a pair that does not
    /// kern or a failed read.
    pub(crate) fn find(&self, left: u8, right: u8, read: &mut dyn FnMut(u64, &mut [u8]) -> Option<()>) -> i16 {
        let size = usize::from(self.cell_size.get());
        let mut cell = [0; 3];
        if !self.sparse {
            let Some(at) = self.cell(left, right) else { return 0 };
            return read(at, &mut cell[..size]).map_or(0, |()| self.decode(&cell));
        }
        let (left, right_class) = (u16::from(left), right);
        if left == 0 || right == 0 || left > self.left_classes || u16::from(right) > self.right_classes {
            return 0;
        }
        let mut bounds = [0; 4];
        let row = u64::from(self.offset) + u64::from(left - 1) * 2;
        if read(row, &mut bounds).is_none() {
            return 0;
        }
        let (mut low, mut high) = (u64::from(u16_at(&bounds, 0)), u64::from(u16_at(&bounds, 2)));
        let pairs = u64::from(self.offset) + (u64::from(self.left_classes) + 1) * 2;
        let entry = 1 + size as u64;
        while low < high {
            let middle = low + (high - low) / 2;
            if read(pairs + middle * entry, &mut cell[..1 + size]).is_none() {
                return 0;
            }
            match cell[0].cmp(&right_class) {
                std::cmp::Ordering::Equal => return self.decode(&cell[1..]),
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
            }
        }
        0
    }

    /// Where the cell of two classes is, `None` for class 0 (no kerning) or a class past the
    /// matrix.
    pub(crate) fn cell(&self, left: u8, right: u8) -> Option<u64> {
        let (left, right) = (u16::from(left), u16::from(right));
        if left == 0 || right == 0 || left > self.left_classes || right > self.right_classes {
            return None;
        }
        let index = u64::from(left - 1) * u64::from(self.right_classes) + u64::from(right - 1);
        Some(u64::from(self.offset) + index * u64::from(self.cell_size.get()))
    }

    pub(crate) fn decode(&self, cell: &[u8]) -> i16 {
        if self.cell_size.get() == 1 { i16::from(cell[0] as i8) } else { i16_at(cell, 0) }
    }

    /// The bytes of the dense matrix (format 0).
    pub(crate) fn bytes(&self) -> u64 {
        u64::from(self.left_classes) * u64::from(self.right_classes) * u64::from(self.cell_size.get())
    }
}

/// Where the parts of a font lie in its file, and its metrics; checked against the file's
/// length when parsed, so that every record and bitmap read stays inside the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tables {
    pub(crate) version: u16,
    pub(crate) two_bit: bool,
    pub(crate) line_height: u16,
    pub(crate) ascender: i16,
    pub(crate) descender: i16,
    // The arrays of intervals and glyphs, flat so that the font stays small (see `intervals`).
    intervals_at: (u32, u32),
    glyphs_at: (u32, u32),
    interval_size: u8,
    glyph_size: u8,
    /// Offset and length of the bitmaps. Offsets are of 32 bits, as the file is at most 4 GiB,
    /// to keep a font small: the families of the reader hold dozens.
    pub(crate) bitmaps: (u32, u32),
    pub(crate) kerning: Option<Kerning>,
    /// Offset and length of the names.
    pub(crate) names: Option<(u32, NonZeroU32)>,
}

fn records(offset: u64, count: u64, size: u8, end_of: u64) -> Result<Records, FontError> {
    let bytes = count.checked_mul(u64::from(size)).ok_or(FontError::Corrupt)?;
    if offset.checked_add(bytes).is_none_or(|end| end > end_of) {
        return Err(FontError::Corrupt);
    }
    Ok(Records { offset: narrow(offset)?, count: u32::try_from(count).map_err(|_| FontError::Corrupt)?, size })
}

/// An offset or a length inside a file of at most 4 GiB ([`Tables::parse`] refuses larger ones).
fn narrow(value: u64) -> Result<u32, FontError> {
    u32::try_from(value).map_err(|_| FontError::Corrupt)
}

impl Tables {
    /// The intervals of code points.
    pub(crate) fn intervals(&self) -> Records {
        Records { offset: self.intervals_at.0, count: self.intervals_at.1, size: self.interval_size }
    }

    /// The glyph records.
    pub(crate) fn glyphs(&self) -> Records {
        Records { offset: self.glyphs_at.0, count: self.glyphs_at.1, size: self.glyph_size }
    }

    /// Reads and checks the header, the directory and the section headers of a font of `len`
    /// bytes; the records themselves are checked when they are read.
    pub(crate) fn parse(source: &mut dyn ReadAt, len: u64) -> Result<Self, FontError> {
        if len < HEADER_SIZE as u64 {
            return Err(FontError::TooShort);
        }
        if len > u64::from(u32::MAX) {
            return Err(FontError::Corrupt);
        }
        let mut header = [0; HEADER_SIZE];
        source.read_at(0, &mut header)?;
        if header[..4] != MAGIC {
            return Err(FontError::BadMagic);
        }
        let version = u16_at(&header, 4);
        let two_bit = u16_at(&header, 6) & 1 != 0;
        match version {
            V1 => Self::parse_v1(source, len, two_bit),
            V2 => Self::parse_v2(source, len, two_bit, u16_at(&header, 8)),
            other => Err(FontError::UnsupportedVersion(other)),
        }
    }

    fn parse_v1(source: &mut dyn ReadAt, len: u64, two_bit: bool) -> Result<Self, FontError> {
        if len < (HEADER_SIZE + V1_METRICS_SIZE) as u64 {
            return Err(FontError::TooShort);
        }
        let mut metrics = [0; V1_METRICS_SIZE];
        source.read_at(HEADER_SIZE as u64, &mut metrics)?;
        if metrics[0] == 0 {
            return Err(FontError::Corrupt);
        }
        let intervals_at = (HEADER_SIZE + V1_METRICS_SIZE) as u64;
        let intervals = records(intervals_at, u64::from(u32_at(&metrics, 6)), V1_INTERVAL_SIZE, len)?;
        let glyphs = records(intervals.at(intervals.count), u64::from(u32_at(&metrics, 10)), V1_GLYPH_SIZE, len)?;
        let bitmaps_at = glyphs.at(glyphs.count);
        let bitmap_len = u64::from(u32_at(&metrics, 14));
        if bitmaps_at.checked_add(bitmap_len).is_none_or(|end| end > len) {
            return Err(FontError::Corrupt);
        }
        Ok(Self {
            version: V1,
            two_bit,
            line_height: u16::from(metrics[0]),
            ascender: i16_at(&metrics, 2),
            descender: i16_at(&metrics, 4),
            intervals_at: (intervals.offset, intervals.count),
            glyphs_at: (glyphs.offset, glyphs.count),
            interval_size: intervals.size,
            glyph_size: glyphs.size,
            bitmaps: (narrow(bitmaps_at)?, narrow(bitmap_len)?),
            kerning: None,
            names: None,
        })
    }

    fn parse_v2(source: &mut dyn ReadAt, len: u64, two_bit: bool, sections: u16) -> Result<Self, FontError> {
        if sections == 0 || sections > MAX_SECTIONS {
            return Err(FontError::Corrupt);
        }
        let directory_end = HEADER_SIZE as u64 + u64::from(sections) * DIRECTORY_ENTRY_SIZE as u64;
        if directory_end > len {
            return Err(FontError::TooShort);
        }
        // The first section of each known tag; unknown tags are sections of later writers.
        let (mut metrics, mut cmap, mut glyphs, mut bitmaps, mut kerning, mut names) =
            (None, None, None, None, None, None);
        for index in 0..u64::from(sections) {
            let mut entry = [0; DIRECTORY_ENTRY_SIZE];
            source.read_at(HEADER_SIZE as u64 + index * DIRECTORY_ENTRY_SIZE as u64, &mut entry)?;
            let (offset, length) = (u64::from(u32_at(&entry, 4)), u64::from(u32_at(&entry, 8)));
            if offset + length > len {
                return Err(FontError::Corrupt);
            }
            let slot = match [entry[0], entry[1], entry[2], entry[3]] {
                TAG_METRICS => &mut metrics,
                TAG_CMAP => &mut cmap,
                TAG_GLYPHS => &mut glyphs,
                TAG_BITMAPS => &mut bitmaps,
                TAG_KERNING => &mut kerning,
                TAG_NAMES => &mut names,
                _ => continue,
            };
            slot.get_or_insert((offset, length));
        }
        let (Some(metrics), Some(cmap), Some(glyphs), Some(bitmaps)) = (metrics, cmap, glyphs, bitmaps) else {
            return Err(FontError::Corrupt);
        };

        if metrics.1 < u64::from(METRICS_SIZE) {
            return Err(FontError::Corrupt);
        }
        let mut fields = [0; METRICS_SIZE as usize];
        source.read_at(metrics.0, &mut fields)?;
        let line_height = u16_at(&fields, 0);
        if u16_at(&fields, 6) != UNITS_PER_PIXEL || line_height == 0 || line_height > MAX_LINE_HEIGHT {
            return Err(FontError::Corrupt);
        }
        let intervals = array(source, cmap, INTERVAL_SIZE)?;
        let glyphs = array(source, glyphs, GLYPH_SIZE)?;
        let kerning = match kerning {
            Some(section) => kerning_matrix(source, section)?,
            None => None,
        };
        Ok(Self {
            version: V2,
            two_bit,
            line_height,
            ascender: i16_at(&fields, 2),
            descender: i16_at(&fields, 4),
            intervals_at: (intervals.offset, intervals.count),
            glyphs_at: (glyphs.offset, glyphs.count),
            interval_size: intervals.size,
            glyph_size: glyphs.size,
            bitmaps: (narrow(bitmaps.0)?, narrow(bitmaps.1)?),
            kerning,
            // An empty section has no names.
            names: match names {
                Some((offset, length)) => match NonZeroU32::new(narrow(length)?) {
                    Some(length) => Some((narrow(offset)?, length)),
                    None => None,
                },
                None => None,
            },
        })
    }

    /// Bits per pixel of the bitmaps.
    pub(crate) fn bits(&self) -> usize {
        if self.two_bit { 2 } else { 1 }
    }

    /// The size of the records this reader decodes from [`Tables::glyphs`].
    pub(crate) fn glyph_record_size(&self) -> usize {
        if self.version == V1 { V1_GLYPH_SIZE as usize } else { GLYPH_SIZE as usize }
    }

    /// Decodes the record of glyph `id` and checks that its bitmap lies inside the bitmaps;
    /// `None` for a glyph whose bitmap does not.
    pub(crate) fn decode_glyph(&self, id: u32, record: &[u8]) -> Option<Glyph> {
        let (width, height) = (record[0], record[1]);
        let left = i16_at(record, 4);
        let top = i16_at(record, 6);
        let bitmap_len = (usize::from(width) * usize::from(height) * self.bits()).div_ceil(8);
        let glyph = if self.version == V1 {
            let advance_x = record[2];
            let data_length = usize::from(u16_at(record, 8));
            let data_offset = u32_at(record, 10);
            let end = u64::from(data_offset) + bitmap_len.max(data_length) as u64;
            (end <= u64::from(self.bitmaps.1)).then_some(())?;
            Glyph {
                id,
                width,
                height,
                advance_x,
                advance: u16::from(advance_x) * UNITS_PER_PIXEL,
                left,
                top,
                kern_left: 0,
                kern_right: 0,
                data_offset,
            }
        } else {
            let data_offset = u32_at(record, 12);
            (u64::from(data_offset) + bitmap_len as u64 <= u64::from(self.bitmaps.1)).then_some(())?;
            Glyph {
                id,
                width,
                height,
                advance_x: record[2],
                advance: u16_at(record, 8),
                left,
                top,
                kern_left: record[10],
                kern_right: record[11],
                data_offset,
            }
        };
        Some(glyph)
    }

    /// The glyph of a code point by binary search over the intervals: its identifier, checked
    /// against the glyph count.
    pub(crate) fn find(&self, source: &mut dyn ReadAt, cp: u32) -> Result<Option<u32>, FontError> {
        let (mut low, mut high) = (0, self.intervals().count);
        let mut record = [0; INTERVAL_SIZE as usize];
        while low < high {
            let mid = low + (high - low) / 2;
            source.read_at(self.intervals().at(mid), &mut record)?;
            let (first, last, id) = (u32_at(&record, 0), u32_at(&record, 4), u32_at(&record, 8));
            if cp < first {
                high = mid;
            } else if cp > last {
                low = mid + 1;
            } else {
                return Ok(id.checked_add(cp - first).filter(|id| *id < self.glyphs().count));
            }
        }
        Ok(None)
    }

    /// Reads glyph `id`; `None` past the glyph table or for a damaged record.
    pub(crate) fn glyph(&self, source: &mut dyn ReadAt, id: u32) -> Result<Option<Glyph>, FontError> {
        if id >= self.glyphs().count {
            return Ok(None);
        }
        let mut record = [0; GLYPH_SIZE as usize];
        let record = &mut record[..self.glyph_record_size()];
        source.read_at(self.glyphs().at(id), record)?;
        Ok(self.decode_glyph(id, record))
    }

    /// The byte range of a glyph's bitmap in the file. [`Tables::decode_glyph`] checked it.
    pub(crate) fn bitmap_range(&self, glyph: &Glyph) -> (u64, usize) {
        let len = (usize::from(glyph.width) * usize::from(glyph.height) * self.bits()).div_ceil(8);
        (u64::from(self.bitmaps.0) + u64::from(glyph.data_offset), len)
    }

    /// Reads one string of the names.
    pub(crate) fn name(&self, source: &mut dyn ReadAt, id: u16) -> Result<Option<String>, FontError> {
        let Some((offset, length)) = self.names.map(|(offset, length)| (u64::from(offset), u64::from(length.get())))
        else {
            return Ok(None);
        };
        if length < u64::from(NAMES_HEADER_SIZE) {
            return Ok(None);
        }
        let mut header = [0; NAMES_HEADER_SIZE as usize];
        source.read_at(offset, &mut header)?;
        let count = u64::from(u16_at(&header, 0));
        let entries_end = u64::from(NAMES_HEADER_SIZE) + count * u64::from(NAME_ENTRY_SIZE);
        if entries_end > length {
            return Ok(None);
        }
        for index in 0..count {
            let mut entry = [0; NAME_ENTRY_SIZE as usize];
            source.read_at(offset + u64::from(NAMES_HEADER_SIZE) + index * u64::from(NAME_ENTRY_SIZE), &mut entry)?;
            if u16_at(&entry, 0) != id {
                continue;
            }
            let (start, size) = (u64::from(u32_at(&entry, 4)), usize::from(u16_at(&entry, 2)));
            if start + size as u64 > length {
                return Ok(None);
            }
            let mut text = vec![0; size];
            source.read_at(offset + start, &mut text)?;
            return Ok(Some(String::from_utf8_lossy(&text).into_owned()));
        }
        Ok(None)
    }
}

/// The records of `CMAP` or `GLYF`, with a record size of at least `size`.
fn array(source: &mut dyn ReadAt, (offset, length): (u64, u64), size: u32) -> Result<Records, FontError> {
    if length < u64::from(ARRAY_HEADER_SIZE) {
        return Err(FontError::Corrupt);
    }
    let mut header = [0; ARRAY_HEADER_SIZE as usize];
    source.read_at(offset, &mut header)?;
    let record_size = u16_at(&header, 0);
    let Ok(record_size) = u8::try_from(record_size) else { return Err(FontError::Corrupt) };
    if u32::from(record_size) < size {
        return Err(FontError::Corrupt);
    }
    records(offset + u64::from(ARRAY_HEADER_SIZE), u64::from(u32_at(&header, 4)), record_size, offset + length)
}

/// The kerning of a font; `None` for a cell size or a format this reader does not know (a
/// later format), which leaves the font without kerning. The index of a sparse matrix is read
/// and checked whole (at most 512 bytes): its rows in order, its pairs inside the section.
fn kerning_matrix(source: &mut dyn ReadAt, (offset, length): (u64, u64)) -> Result<Option<Kerning>, FontError> {
    if length < u64::from(KERNING_HEADER_SIZE) {
        return Err(FontError::Corrupt);
    }
    let mut header = [0; KERNING_HEADER_SIZE as usize];
    source.read_at(offset, &mut header)?;
    let (cell_size, format) = (u16_at(&header, 0), u16_at(&header, 2));
    if !matches!(format, 0 | 1) || !matches!(cell_size, 1 | 2) {
        return Ok(None);
    }
    let kerning = Kerning {
        offset: narrow(offset + u64::from(KERNING_HEADER_SIZE))?,
        cell_size: NonZeroU8::new(cell_size as u8).ok_or(FontError::Corrupt)?,
        left_classes: u16_at(&header, 4),
        right_classes: u16_at(&header, 6),
        sparse: format == 1,
    };
    let body = length - u64::from(KERNING_HEADER_SIZE);
    if !kerning.sparse {
        if kerning.bytes() > body {
            return Err(FontError::Corrupt);
        }
        return Ok(Some(kerning));
    }
    if kerning.left_classes > 255 || kerning.right_classes > 255 {
        return Err(FontError::Corrupt);
    }
    let index_bytes = (usize::from(kerning.left_classes) + 1) * 2;
    if index_bytes as u64 > body {
        return Err(FontError::Corrupt);
    }
    let mut index = [0; 512];
    source.read_at(u64::from(kerning.offset), &mut index[..index_bytes])?;
    let starts = || (0..=usize::from(kerning.left_classes)).map(|row| u16_at(&index, row * 2));
    let ordered = starts().zip(starts().skip(1)).all(|(start, end)| start <= end);
    let pairs = u64::from(u16_at(&index, usize::from(kerning.left_classes) * 2));
    let first = u64::from(u16_at(&index, 0));
    if !ordered || first != 0 || index_bytes as u64 + pairs * (1 + u64::from(cell_size)) > body {
        return Err(FontError::Corrupt);
    }
    Ok(Some(kerning))
}
