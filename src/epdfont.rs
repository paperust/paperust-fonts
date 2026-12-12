//! The `.epdfont` file format, version 1 (little-endian):
//!
//! | Part | Size | Content |
//! | --- | --- | --- |
//! | Header | 16 | magic `EPDF`, u16 version, u16 flags (bit 0: 2 bits per pixel), 8 reserved |
//! | Metrics | 18 | u8 advanceY, u8 pad, i16 ascender, i16 descender, u32 interval count, u32 glyph count, u32 bitmap size |
//! | Intervals | 12 each | u32 first, u32 last, u32 index of the first glyph; sorted by code point |
//! | Glyphs | 14 each | u8 width, u8 height, u8 advanceX, u8 pad, i16 left, i16 top, u16 data length, u32 data offset |
//! | Bitmap | bitmap size | glyph bitmaps, tightly packed, rows not byte-aligned |

use std::sync::Arc;

use paperust_text::{Codepoints, Scripts, arabic, is_combining_mark, thai};

const MAGIC: u32 = 0x4644_5045;
const VERSION: u16 = 1;
const HEADER_SIZE: usize = 16;
const METRICS_SIZE: usize = 18;
const INTERVAL_SIZE: usize = 12;
const GLYPH_SIZE: usize = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontError {
    TooShort,
    BadMagic,
    UnsupportedVersion(u16),
    /// The tables do not fit the file, or an interval or a glyph points outside its table.
    Corrupt,
}

impl std::fmt::Display for FontError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FontError::TooShort => write!(f, "font file is too short"),
            FontError::BadMagic => write!(f, "not an .epdfont file"),
            FontError::UnsupportedVersion(version) => write!(f, "unsupported .epdfont version {version}"),
            FontError::Corrupt => write!(f, "font tables are inconsistent"),
        }
    }
}

impl std::error::Error for FontError {}

/// Metrics of one glyph. `top` is the distance from the baseline up to the first bitmap row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    pub width: u8,
    pub height: u8,
    pub advance_x: u8,
    pub left: i16,
    pub top: i16,
    pub data_length: u16,
    pub data_offset: u32,
}

/// The bytes of a font: built into the firmware, or read from a file and shared by the
/// copies of the font.
#[derive(Debug, Clone)]
enum Bytes<'a> {
    Borrowed(&'a [u8]),
    Shared(Arc<Vec<u8>>),
}

/// A font backed by `.epdfont` bytes.
#[derive(Debug, Clone)]
pub struct EpdFont<'a> {
    bytes: Bytes<'a>,
    /// Where the tables lie in the bytes, checked by [`EpdFont::parse`].
    intervals_at: (usize, usize),
    glyphs_at: (usize, usize),
    bitmap_at: (usize, usize),
    advance_y: u8,
    ascender: i16,
    descender: i16,
    two_bit: bool,
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
}

impl EpdFont<'static> {
    /// Parses a font read from a file; the font keeps the bytes, without copying them.
    pub fn from_shared(bytes: Arc<Vec<u8>>) -> Result<Self, FontError> {
        Self::parse_bytes(Bytes::Shared(bytes))
    }
}

impl<'a> EpdFont<'a> {
    /// Parses and validates a font. After validation every lookup stays inside the tables.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, FontError> {
        Self::parse_bytes(Bytes::Borrowed(bytes))
    }

    fn parse_bytes(source: Bytes<'a>) -> Result<Self, FontError> {
        let bytes: &[u8] = match &source {
            Bytes::Borrowed(bytes) => bytes,
            Bytes::Shared(bytes) => bytes,
        };
        if bytes.len() < HEADER_SIZE + METRICS_SIZE {
            return Err(FontError::TooShort);
        }
        if u32_at(bytes, 0) != MAGIC {
            return Err(FontError::BadMagic);
        }
        let version = u16_at(bytes, 4);
        if version != VERSION {
            return Err(FontError::UnsupportedVersion(version));
        }
        let two_bit = u16_at(bytes, 6) & 1 != 0;
        let metrics = &bytes[HEADER_SIZE..];
        let interval_count = u32_at(metrics, 6) as usize;
        let glyph_count = u32_at(metrics, 10) as usize;
        let bitmap_size = u32_at(metrics, 14) as usize;

        let intervals_end = interval_count
            .checked_mul(INTERVAL_SIZE)
            .and_then(|size| size.checked_add(HEADER_SIZE + METRICS_SIZE))
            .ok_or(FontError::Corrupt)?;
        let glyphs_end = glyph_count
            .checked_mul(GLYPH_SIZE)
            .and_then(|size| size.checked_add(intervals_end))
            .ok_or(FontError::Corrupt)?;
        let bitmap_end = glyphs_end.checked_add(bitmap_size).ok_or(FontError::Corrupt)?;
        if bitmap_end > bytes.len() {
            return Err(FontError::Corrupt);
        }

        let (advance_y, ascender, descender) = (metrics[0], u16_at(metrics, 2) as i16, u16_at(metrics, 4) as i16);
        let font = Self {
            bytes: source,
            intervals_at: (HEADER_SIZE + METRICS_SIZE, intervals_end),
            glyphs_at: (intervals_end, glyphs_end),
            bitmap_at: (glyphs_end, bitmap_end),
            advance_y,
            ascender,
            descender,
            two_bit,
        };
        font.validate(glyph_count)?;
        Ok(font)
    }

    fn table(&self, (start, end): (usize, usize)) -> &[u8] {
        let bytes: &[u8] = match &self.bytes {
            Bytes::Borrowed(bytes) => bytes,
            Bytes::Shared(bytes) => bytes,
        };
        bytes.get(start..end).unwrap_or_default()
    }

    fn intervals(&self) -> &[u8] {
        self.table(self.intervals_at)
    }

    fn glyphs(&self) -> &[u8] {
        self.table(self.glyphs_at)
    }

    fn bitmap_table(&self) -> &[u8] {
        self.table(self.bitmap_at)
    }

    fn validate(&self, glyph_count: usize) -> Result<(), FontError> {
        let mut previous_last = None;
        for index in 0..self.interval_count() {
            let (first, last, offset) = self.interval(index);
            let sorted = first <= last && previous_last.is_none_or(|previous| first > previous);
            let end = u64::from(offset) + u64::from(last - first.min(last)) + 1;
            if !sorted || end > glyph_count as u64 {
                return Err(FontError::Corrupt);
            }
            previous_last = Some(last);
        }
        for index in 0..glyph_count {
            let glyph = self.glyph_at(index);
            let bits = usize::from(glyph.width) * usize::from(glyph.height) * if self.two_bit { 2 } else { 1 };
            let end = glyph.data_offset as usize + bits.div_ceil(8).max(usize::from(glyph.data_length));
            if end > self.bitmap_table().len() {
                return Err(FontError::Corrupt);
            }
        }
        Ok(())
    }

    fn interval_count(&self) -> usize {
        self.intervals().len() / INTERVAL_SIZE
    }

    fn interval(&self, index: usize) -> (u32, u32, u32) {
        let (intervals, base) = (self.intervals(), index * INTERVAL_SIZE);
        (u32_at(intervals, base), u32_at(intervals, base + 4), u32_at(intervals, base + 8))
    }

    fn glyph_at(&self, index: usize) -> Glyph {
        let entry = &self.glyphs()[index * GLYPH_SIZE..(index + 1) * GLYPH_SIZE];
        Glyph {
            width: entry[0],
            height: entry[1],
            advance_x: entry[2],
            left: u16_at(entry, 4) as i16,
            top: u16_at(entry, 6) as i16,
            data_length: u16_at(entry, 8),
            data_offset: u32_at(entry, 10),
        }
    }

    /// Distance between baselines.
    pub fn advance_y(&self) -> u8 {
        self.advance_y
    }

    pub fn ascender(&self) -> i16 {
        self.ascender
    }

    pub fn descender(&self) -> i16 {
        self.descender
    }

    /// True for anti-aliased fonts with 2 bits per pixel; false for 1 bit per pixel.
    pub fn is_two_bit(&self) -> bool {
        self.two_bit
    }

    pub fn glyph_count(&self) -> usize {
        self.glyphs().len() / GLYPH_SIZE
    }

    /// Looks a code point up by binary search over the intervals.
    pub fn glyph(&self, cp: u32) -> Option<Glyph> {
        let (mut left, mut right) = (0, self.interval_count());
        while left < right {
            let mid = left + (right - left) / 2;
            let (first, last, offset) = self.interval(mid);
            if cp < first {
                right = mid;
            } else if cp > last {
                left = mid + 1;
            } else {
                return Some(self.glyph_at((offset + (cp - first)) as usize));
            }
        }
        None
    }

    /// Bitmap of a glyph: `width * height` pixels, row by row, most significant bits first.
    pub fn bitmap(&self, glyph: &Glyph) -> &[u8] {
        self.bitmap_table().get(glyph.data_offset as usize..).unwrap_or_default()
    }

    /// Bounding box of a text drawn at the origin, as `(min_x, min_y, max_x, max_y)`. Code
    /// points without a glyph are measured as `?`.
    pub fn text_bounds(&self, text: &[u8]) -> (i32, i32, i32, i32) {
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (0, 0, 0, 0);
        let mut cursor_x = 0;
        let mut last_base_x = 0;
        let mut last_base_advance = 0;
        for cp in Codepoints::new(text) {
            let Some(glyph) = self.glyph(cp).or_else(|| self.glyph(u32::from(b'?'))) else { continue };
            let (width, height) = (i32::from(glyph.width), i32::from(glyph.height));
            let (left, top) = (i32::from(glyph.left), i32::from(glyph.top));
            let x = if is_combining_mark(cp) { last_base_x + last_base_advance / 2 - width / 2 } else { cursor_x };
            min_x = min_x.min(x + left);
            max_x = max_x.max(x + left + width);
            min_y = min_y.min(top - height);
            max_y = max_y.max(top);
            if !is_combining_mark(cp) {
                last_base_x = cursor_x;
                last_base_advance = i32::from(glyph.advance_x);
                cursor_x += i32::from(glyph.advance_x);
            }
        }
        (min_x, min_y, max_x, max_y)
    }

    /// Width of the bounding box of a text, as `EpdFont::getTextDimensions` of C++ measures.
    pub fn text_width(&self, text: &[u8]) -> i32 {
        let (min_x, _, max_x, _) = self.text_bounds(text);
        max_x - min_x
    }

    /// Advance of a glyph, of `?` for one the font lacks, 0 when it lacks `?` too.
    fn advance_or_question(&self, cp: u32) -> i32 {
        self.glyph(cp).or_else(|| self.glyph(u32::from(b'?'))).map_or(0, |glyph| i32::from(glyph.advance_x))
    }

    /// Width of a text as the renderer of C++ measures it (`GfxRenderer::getTextWidth`), the
    /// width the layout and the screens use: Arabic text shaped and Thai text in clusters, by
    /// the sum of the advances; any other text by its bounding box.
    pub fn render_width(&self, text: &[u8]) -> i32 {
        let scripts = Scripts::detect(text);
        if scripts.arabic {
            arabic::shape_text(text).into_iter().map(|cp| self.advance_or_question(cp)).sum()
        } else if scripts.thai {
            thai::build_clusters(text)
                .iter()
                .flatten()
                .filter(|glyph| !glyph.zero_advance)
                .map(|glyph| self.advance_or_question(glyph.codepoint))
                .sum()
        } else {
            self.text_width(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One-bit font with glyphs for `A` (3x2) and `?` (1x1).
    fn tiny_font() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(MAGIC.to_le_bytes());
        bytes.extend(VERSION.to_le_bytes());
        bytes.extend(0u16.to_le_bytes());
        bytes.extend([0; 8]);
        bytes.extend([10, 0]);
        bytes.extend(8i16.to_le_bytes());
        bytes.extend((-2i16).to_le_bytes());
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(2u32.to_le_bytes());
        bytes.extend(2u32.to_le_bytes());
        for (first, last, offset) in [(0x3Fu32, 0x3Fu32, 0u32), (0x41, 0x41, 1)] {
            bytes.extend(first.to_le_bytes());
            bytes.extend(last.to_le_bytes());
            bytes.extend(offset.to_le_bytes());
        }
        for (width, height, advance, left, top, length, offset) in
            [(1u8, 1u8, 2u8, 0i16, 1i16, 1u16, 0u32), (3, 2, 4, 1, 2, 1, 1)]
        {
            bytes.extend([width, height, advance, 0]);
            bytes.extend(left.to_le_bytes());
            bytes.extend(top.to_le_bytes());
            bytes.extend(length.to_le_bytes());
            bytes.extend(offset.to_le_bytes());
        }
        bytes.extend([0x80, 0b1011_1000]);
        bytes
    }

    #[test]
    fn parses_metrics_and_glyphs() {
        let bytes = tiny_font();
        let font = EpdFont::parse(&bytes).unwrap();
        assert_eq!((font.advance_y(), font.ascender(), font.descender()), (10, 8, -2));
        assert!(!font.is_two_bit());
        let a = font.glyph(0x41).unwrap();
        assert_eq!((a.width, a.height, a.advance_x, a.left, a.top), (3, 2, 4, 1, 2));
        assert_eq!(font.bitmap(&a)[0], 0b1011_1000);
        assert_eq!(font.glyph(0x42), None);
    }

    #[test]
    fn measures_text_with_fallback_glyph() {
        let bytes = tiny_font();
        let font = EpdFont::parse(&bytes).unwrap();
        // "A": box from x=1 to x=4. The origin is always inside the box.
        assert_eq!(font.text_width(b"A"), 4);
        // "AB": B falls back to '?', drawn at x=4 with width 1.
        assert_eq!(font.text_width(b"AB"), 5);
        assert_eq!(font.text_width(b""), 0);
    }

    #[test]
    fn rejects_damaged_files() {
        let bytes = tiny_font();
        assert_eq!(EpdFont::parse(&bytes[..20]).unwrap_err(), FontError::TooShort);
        assert_eq!(EpdFont::parse(&bytes[..bytes.len() - 1]).unwrap_err(), FontError::Corrupt);
        let mut bad_magic = bytes.clone();
        bad_magic[0] = 0;
        assert_eq!(EpdFont::parse(&bad_magic).unwrap_err(), FontError::BadMagic);
        // A glyph offset past the bitmap.
        let mut bad_glyph = bytes.clone();
        let glyph_offset_field = HEADER_SIZE + METRICS_SIZE + 2 * INTERVAL_SIZE + GLYPH_SIZE + 10;
        bad_glyph[glyph_offset_field] = 200;
        assert_eq!(EpdFont::parse(&bad_glyph).unwrap_err(), FontError::Corrupt);
        // An interval pointing past the glyph table.
        let mut bad_interval = bytes;
        bad_interval[HEADER_SIZE + METRICS_SIZE + INTERVAL_SIZE + 8] = 5;
        assert_eq!(EpdFont::parse(&bad_interval).unwrap_err(), FontError::Corrupt);
    }
}
