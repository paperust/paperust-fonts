//! A bitmap font in the `.epdfont` format, version 1 or 2 (README.md has the specification),
//! read in place: from bytes in memory (a font built into the firmware stays in flash), or from
//! a file through a [`GlyphCache`].

use std::sync::Arc;

use paperust_text::{Codepoints, Scripts, arabic, is_combining_mark, thai};

use crate::cache::{FileFace, FontFile, GlyphCache};
use crate::format::{self, ReadAt, Tables, u32_at};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontError {
    TooShort,
    BadMagic,
    UnsupportedVersion(u16),
    /// The tables do not fit the file, or an interval or a glyph points outside its table.
    Corrupt,
    /// The file could not be read (the card was removed, for one).
    Read(std::io::ErrorKind),
}

impl std::fmt::Display for FontError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FontError::TooShort => write!(f, "font file is too short"),
            FontError::BadMagic => write!(f, "not an .epdfont file"),
            FontError::UnsupportedVersion(version) => write!(f, "unsupported .epdfont version {version}"),
            FontError::Corrupt => write!(f, "font tables are inconsistent"),
            FontError::Read(kind) => write!(f, "font file could not be read: {kind}"),
        }
    }
}

impl std::error::Error for FontError {}

/// Metrics of one glyph. `top` is the distance from the baseline up to the first bitmap row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    /// The glyph's identifier: its index in the glyph table of the font.
    pub id: u32,
    pub width: u8,
    pub height: u8,
    /// The advance in whole pixels, as the rasterizer rounded it (the only advance of
    /// version 1).
    pub advance_x: u8,
    /// The advance in sixteenths of a pixel (version 1: `advance_x` times 16).
    pub advance: u16,
    pub left: i16,
    pub top: i16,
    /// The kerning classes of the glyph as the left and the right glyph of a pair (0: none).
    pub kern_left: u8,
    pub kern_right: u8,
    /// Where the bitmap starts in the bitmap table.
    pub data_offset: u32,
}

/// How the glyphs of a word are spaced when it is measured and drawn. [`Spacing::WHOLE`] is
/// the spacing of version 1, which every font has: advances in whole pixels and no kerning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Spacing {
    /// The advances in sixteenths of a pixel, each glyph at the pixel nearest its pen
    /// position; off, the whole-pixel advances.
    pub fractional: bool,
    /// The kerning of the font's pairs between the glyphs of a word.
    pub kerning: bool,
}

impl Spacing {
    pub const WHOLE: Spacing = Spacing { fractional: false, kerning: false };
    pub const FINE: Spacing = Spacing { fractional: true, kerning: true };
}

/// A glyph placed by [`EpdFont::place`]: its origin `x` in whole pixels from the start of the
/// text; a combining mark is centred over the glyph before it and drawn a pixel higher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub cp: u32,
    pub glyph: Glyph,
    pub x: i32,
    pub mark: bool,
}

/// The bytes of a font in memory or its file. Two variants, the second behind one pointer, so
/// that it takes no more than a slice: the reader keeps dozens of faces.
#[derive(Debug, Clone)]
enum Data<'a> {
    Borrowed(&'a [u8]),
    Owned(Arc<Owned>),
}

#[derive(Debug)]
enum Owned {
    Shared(Arc<Vec<u8>>),
    File(FileFace),
}

/// Where a font's bytes are, for a lookup.
enum Source<'s> {
    Bytes(&'s [u8]),
    File(&'s FileFace),
}

/// A font backed by `.epdfont` bytes or a file.
#[derive(Debug, Clone)]
pub struct EpdFont<'a> {
    data: Data<'a>,
    tables: Tables,
}

/// The glyphs and kerning of a font, as the measuring and the placing read them: from memory
/// directly, or from the cache with its lock held for a whole text.
pub(crate) trait Lookup {
    fn glyph(&mut self, cp: u32) -> Option<Glyph>;
    fn kerning(&mut self, left: &Glyph, right: &Glyph) -> i16;
    /// The bitmap of a glyph, `None` when it cannot be read.
    fn bitmap(&mut self, glyph: &Glyph) -> Option<&[u8]>;
}

/// [`Lookup`] over the bytes of a font in memory, checked by [`EpdFont::parse`].
struct Memory<'b> {
    bytes: &'b [u8],
    tables: &'b Tables,
}

impl Memory<'_> {
    fn find(&self, cp: u32) -> Option<u32> {
        let intervals = self.tables.intervals();
        let (mut low, mut high) = (0, intervals.count);
        while low < high {
            let mid = low + (high - low) / 2;
            let at = intervals.at(mid) as usize;
            let (first, last) = (u32_at(self.bytes, at), u32_at(self.bytes, at + 4));
            if cp < first {
                high = mid;
            } else if cp > last {
                low = mid + 1;
            } else {
                return u32_at(self.bytes, at + 8)
                    .checked_add(cp - first)
                    .filter(|id| *id < self.tables.glyphs().count);
            }
        }
        None
    }

    fn glyph_by_id(&self, id: u32) -> Option<Glyph> {
        if id >= self.tables.glyphs().count {
            return None;
        }
        let at = self.tables.glyphs().at(id) as usize;
        self.tables.decode_glyph(id, &self.bytes[at..at + self.tables.glyph_record_size()])
    }
}

impl Lookup for Memory<'_> {
    fn glyph(&mut self, cp: u32) -> Option<Glyph> {
        self.find(cp).and_then(|id| self.glyph_by_id(id))
    }

    fn kerning(&mut self, left: &Glyph, right: &Glyph) -> i16 {
        let Some(kerning) = self.tables.kerning else { return 0 };
        let bytes = self.bytes;
        kerning.find(left.kern_left, right.kern_right, &mut |at, out| {
            let at = usize::try_from(at).ok()?;
            out.copy_from_slice(bytes.get(at..at + out.len())?);
            Some(())
        })
    }

    fn bitmap(&mut self, glyph: &Glyph) -> Option<&[u8]> {
        bitmap_in(self.bytes, self.tables, glyph)
    }
}

/// The bitmap of a glyph in the bytes of a font, `None` for a glyph whose bitmap lies outside
/// the bitmap table (one not of this font).
fn bitmap_in<'b>(bytes: &'b [u8], tables: &Tables, glyph: &Glyph) -> Option<&'b [u8]> {
    let (offset, len) = tables.bitmap_range(glyph);
    let end = u64::from(glyph.data_offset) + len as u64;
    if end > u64::from(tables.bitmaps.1) {
        return None;
    }
    let start = usize::try_from(offset).ok()?;
    bytes.get(start..start + len)
}

impl EpdFont<'static> {
    /// Parses a font read from a file; the font keeps the bytes, without copying them.
    pub fn from_shared(bytes: Arc<Vec<u8>>) -> Result<Self, FontError> {
        let tables = parse_checked(&bytes)?;
        Ok(Self { data: Data::Owned(Arc::new(Owned::Shared(bytes))), tables })
    }

    /// Opens a font in a file, read in place: its glyphs are read as they are needed and kept
    /// in `cache`, which the faces of a family share. A failed read later leaves the glyphs
    /// that are not in the cache missing and [`EpdFont::read_failed`] true.
    pub fn open(file: impl FontFile + 'static, cache: &GlyphCache) -> Result<Self, FontError> {
        let (face, tables) = cache.open(Box::new(file))?;
        Ok(Self { data: Data::Owned(Arc::new(Owned::File(face))), tables })
    }
}

/// Parses the tables of a font in memory and checks every interval and glyph, so that no
/// lookup in it fails later.
fn parse_checked(bytes: &[u8]) -> Result<Tables, FontError> {
    let mut source: &[u8] = bytes;
    let tables = Tables::parse(&mut source, bytes.len() as u64)?;
    let memory = Memory { bytes, tables: &tables };
    let mut previous_last = None;
    for index in 0..tables.intervals().count {
        let at = tables.intervals().at(index) as usize;
        let (first, last, id) = (u32_at(bytes, at), u32_at(bytes, at + 4), u32_at(bytes, at + 8));
        let sorted = first <= last && previous_last.is_none_or(|previous| first > previous);
        let end = u64::from(id) + u64::from(last - first.min(last)) + 1;
        if !sorted || end > u64::from(tables.glyphs().count) {
            return Err(FontError::Corrupt);
        }
        previous_last = Some(last);
    }
    for id in 0..tables.glyphs().count {
        memory.glyph_by_id(id).ok_or(FontError::Corrupt)?;
    }
    Ok(tables)
}

impl<'a> EpdFont<'a> {
    /// Parses and validates a font. After validation every lookup stays inside the tables.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, FontError> {
        let tables = parse_checked(bytes)?;
        Ok(Self { data: Data::Borrowed(bytes), tables })
    }

    fn source(&self) -> Source<'_> {
        match &self.data {
            Data::Borrowed(bytes) => Source::Bytes(bytes),
            Data::Owned(owned) => match &**owned {
                Owned::Shared(bytes) => Source::Bytes(bytes.as_slice()),
                Owned::File(face) => Source::File(face),
            },
        }
    }

    /// Runs `f` with the font's lookup: the bytes in memory, or the cache, locked once.
    pub(crate) fn with_lookup<R>(&self, f: impl FnOnce(&mut dyn Lookup) -> R) -> R {
        match self.source() {
            Source::Bytes(bytes) => f(&mut Memory { bytes, tables: &self.tables }),
            Source::File(face) => face.with_lookup(f),
        }
    }

    /// The format version of the font's file: 1 or 2.
    pub fn version(&self) -> u16 {
        self.tables.version
    }

    /// Distance between baselines.
    pub fn advance_y(&self) -> u16 {
        self.tables.line_height
    }

    pub fn ascender(&self) -> i16 {
        self.tables.ascender
    }

    pub fn descender(&self) -> i16 {
        self.tables.descender
    }

    /// True for anti-aliased fonts with 2 bits per pixel; false for 1 bit per pixel.
    pub fn is_two_bit(&self) -> bool {
        self.tables.two_bit
    }

    pub fn glyph_count(&self) -> usize {
        self.tables.glyphs().count as usize
    }

    /// Whether the font has kerning pairs.
    pub fn has_kerning(&self) -> bool {
        self.tables.kerning.is_some()
    }

    /// Looks a code point up by binary search over the intervals (through the cache for a font
    /// in a file).
    pub fn glyph(&self, cp: u32) -> Option<Glyph> {
        self.with_lookup(|lookup| lookup.glyph(cp))
    }

    /// The glyph with an identifier.
    pub fn glyph_by_id(&self, id: u32) -> Option<Glyph> {
        match self.source() {
            Source::Bytes(bytes) => Memory { bytes, tables: &self.tables }.glyph_by_id(id),
            Source::File(face) => face.glyph_by_id(id),
        }
    }

    /// The kerning of a pair of glyphs of this font, in sixteenths of a pixel: added to the
    /// advance of `left` before `right`.
    pub fn kerning(&self, left: &Glyph, right: &Glyph) -> i32 {
        if self.tables.kerning.is_none() {
            return 0;
        }
        i32::from(self.with_lookup(|lookup| lookup.kerning(left, right)))
    }

    /// Runs `f` with the bitmap of a glyph of this font: `width * height` pixels, row by row,
    /// most significant bits first, at least as many bytes as they take. `None` when the
    /// bitmap cannot be read, or the glyph is not of this font. `f` must not use this font.
    pub fn with_bitmap<R>(&self, glyph: &Glyph, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        self.with_lookup(|lookup| lookup.bitmap(glyph).map(f))
    }

    /// A string of the font's names (version 2; [`crate::names`] has the identifiers).
    pub fn name(&self, id: u16) -> Option<String> {
        match self.source() {
            Source::Bytes(bytes) => self.tables.name(&mut &bytes[..], id).ok().flatten(),
            Source::File(face) => face.name(id),
        }
    }

    /// Every code point of the font with its glyph identifier, in order.
    pub fn char_map(&self) -> Vec<(u32, u32)> {
        let read = |source: &mut dyn ReadAt| -> Option<Vec<(u32, u32)>> {
            let mut map = Vec::new();
            let mut record = [0; format::INTERVAL_SIZE as usize];
            for index in 0..self.tables.intervals().count {
                source.read_at(self.tables.intervals().at(index), &mut record).ok()?;
                let (first, last, id) = (u32_at(&record, 0), u32_at(&record, 4), u32_at(&record, 8));
                // Only the code points with a glyph, and no more entries than glyphs: an interval
                // of a damaged font may span every code point.
                let glyphs = self.tables.glyphs().count;
                let Some(room) = glyphs.checked_sub(id).and_then(|room| room.checked_sub(1)) else { continue };
                let last = last.min(first.saturating_add(room));
                for cp in first..=last {
                    if map.len() >= glyphs as usize {
                        return Some(map);
                    }
                    map.push((cp, id + (cp - first)));
                }
            }
            Some(map)
        };
        match self.source() {
            Source::Bytes(bytes) => read(&mut &bytes[..]),
            Source::File(face) => face.with_source(read),
        }
        .unwrap_or_default()
    }

    /// The kerning matrix of the font, read whole (for the converter).
    pub fn kerning_classes(&self) -> Option<crate::write::KerningClasses> {
        let kerning = self.tables.kerning?;
        let read = |source: &mut dyn ReadAt| -> Option<crate::write::KerningClasses> {
            let size = usize::from(kerning.cell_size.get());
            let mut cells = Vec::new();
            if kerning.sparse {
                for left in 1..=kerning.left_classes {
                    for right in 1..=kerning.right_classes {
                        let mut failed = false;
                        let value = kerning.find(left as u8, right as u8, &mut |at, out| {
                            let read = source.read_at(at, out).ok();
                            failed |= read.is_none();
                            read
                        });
                        if failed {
                            return None;
                        }
                        cells.push(value);
                    }
                }
            } else {
                let mut bytes = vec![0; usize::try_from(kerning.bytes()).ok()?];
                source.read_at(u64::from(kerning.offset), &mut bytes).ok()?;
                for cell in bytes.chunks_exact(size) {
                    cells.push(kerning.decode(cell));
                }
            }
            Some(crate::write::KerningClasses {
                left_classes: kerning.left_classes,
                right_classes: kerning.right_classes,
                cells,
            })
        };
        match self.source() {
            Source::Bytes(bytes) => read(&mut &bytes[..]),
            Source::File(face) => face.with_source(read),
        }
    }

    /// Whether a read of the font's file failed: the glyphs not in the cache are missing since.
    /// Always false for a font in memory.
    pub fn read_failed(&self) -> bool {
        match self.source() {
            Source::File(face) => face.failed(),
            _ => false,
        }
    }

    /// Bounding box of a text drawn at the origin, as `(min_x, min_y, max_x, max_y)`. Code
    /// points without a glyph are measured as `?`.
    pub fn text_bounds(&self, text: &[u8]) -> (i32, i32, i32, i32) {
        self.with_lookup(|lookup| whole_bounds(lookup, text))
    }

    /// Bounding box of a text placed with a spacing ([`EpdFont::place`]); with
    /// [`Spacing::WHOLE`] that of [`EpdFont::text_bounds`].
    pub fn text_bounds_spaced(&self, text: &[u8], spacing: Spacing) -> (i32, i32, i32, i32) {
        if spacing == Spacing::WHOLE {
            return self.text_bounds(text);
        }
        self.with_lookup(|lookup| {
            let (mut min_x, mut min_y, mut max_x, mut max_y) = (0, 0, 0, 0);
            let _ = place(lookup, text, spacing, false, &mut |placed, _| {
                let glyph = &placed.glyph;
                let left = placed.x + i32::from(glyph.left);
                min_x = min_x.min(left);
                max_x = max_x.max(left + i32::from(glyph.width));
                min_y = min_y.min(i32::from(glyph.top) - i32::from(glyph.height));
                max_y = max_y.max(i32::from(glyph.top));
            });
            (min_x, min_y, max_x, max_y)
        })
    }

    /// Width of the bounding box of a text, as `EpdFont::getTextDimensions` of C++ measures.
    pub fn text_width(&self, text: &[u8]) -> i32 {
        let (min_x, _, max_x, _) = self.text_bounds(text);
        max_x - min_x
    }

    /// Width of a text as the renderer of C++ measures it (`GfxRenderer::getTextWidth`), the
    /// width the layout and the screens use: Arabic text shaped and Thai text in clusters, by
    /// the sum of the advances; any other text by its bounding box.
    pub fn render_width(&self, text: &[u8]) -> i32 {
        self.render_width_spaced(text, Spacing::WHOLE)
    }

    /// [`EpdFont::render_width`] with a spacing for the text measured by its bounding box;
    /// Arabic and Thai text keep the whole-pixel advances.
    pub fn render_width_spaced(&self, text: &[u8], spacing: Spacing) -> i32 {
        let scripts = Scripts::detect(text);
        if scripts.arabic {
            self.with_lookup(|lookup| {
                arabic::shape_text(text).into_iter().map(|cp| advance_or_question(lookup, cp)).sum()
            })
        } else if scripts.thai {
            self.with_lookup(|lookup| {
                thai::build_clusters(text)
                    .iter()
                    .flatten()
                    .filter(|glyph| !glyph.zero_advance)
                    .map(|glyph| advance_or_question(lookup, glyph.codepoint))
                    .sum()
            })
        } else {
            let (min_x, _, max_x, _) = self.text_bounds_spaced(text, spacing);
            max_x - min_x
        }
    }

    /// Places the glyphs of a text with a spacing other than [`Spacing::WHOLE`] (which the
    /// renderer draws as before), as the measuring of [`EpdFont::text_bounds_spaced`] does,
    /// and gives each with its bitmap when `bitmaps` (`None` when it cannot be read). A pen
    /// moves in sixteenths of a pixel by the advances, and the kerning of each pair of glyphs;
    /// a glyph is put at the pixel nearest the pen. A missing glyph is drawn as `?`, but the
    /// missing en, em and no-break spaces, which move the pen by the space's advance (two for
    /// the em space); a missing combining mark is left out. `f` must not use this font.
    pub fn place(&self, text: &[u8], spacing: Spacing, bitmaps: bool, f: &mut dyn FnMut(&Placed, Option<&[u8]>)) {
        self.with_lookup(|lookup| {
            place(lookup, text, spacing, bitmaps, f);
        });
    }
}

/// The bounding box of version 1: whole advances from the origin, no kerning.
fn whole_bounds(lookup: &mut dyn Lookup, text: &[u8]) -> (i32, i32, i32, i32) {
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (0, 0, 0, 0);
    let mut cursor_x = 0;
    let mut last_base_x = 0;
    let mut last_base_advance = 0;
    for cp in Codepoints::new(text) {
        let Some(glyph) = lookup.glyph(cp).or_else(|| lookup.glyph(u32::from(b'?'))) else { continue };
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

/// Advance of a glyph, of `?` for one the font lacks, 0 when it lacks `?` too.
fn advance_or_question(lookup: &mut dyn Lookup, cp: u32) -> i32 {
    lookup.glyph(cp).or_else(|| lookup.glyph(u32::from(b'?'))).map_or(0, |glyph| i32::from(glyph.advance_x))
}

/// The pixel nearest a pen position in sixteenths.
pub(crate) fn nearest_pixel(pen: i32) -> i32 {
    (pen + 8) >> 4
}

/// Places the glyphs of a text as [`EpdFont::place`] describes; returns where the pen ends, in
/// sixteenths of a pixel.
pub(crate) fn place(
    lookup: &mut dyn Lookup,
    text: &[u8],
    spacing: Spacing,
    bitmaps: bool,
    f: &mut dyn FnMut(&Placed, Option<&[u8]>),
) -> i32 {
    let advance = |glyph: &Glyph| {
        if spacing.fractional { i32::from(glyph.advance) } else { i32::from(glyph.advance_x) * 16 }
    };
    let mut pen = 0i32;
    let mut previous: Option<Glyph> = None;
    let (mut last_base_x, mut last_base_advance) = (0, 0);
    for cp in Codepoints::new(text) {
        if is_combining_mark(cp) {
            let Some(glyph) = lookup.glyph(cp) else { continue };
            let x = last_base_x + last_base_advance / 2 - i32::from(glyph.width) / 2;
            let placed = Placed { cp, glyph, x, mark: true };
            let bitmap = if bitmaps { lookup.bitmap(&glyph) } else { None };
            f(&placed, bitmap);
            continue;
        }
        let glyph = match lookup.glyph(cp) {
            Some(glyph) => glyph,
            None => {
                if matches!(cp, 0x2002 | 0x2003 | 0x00A0)
                    && let Some(space) = lookup.glyph(u32::from(b' '))
                {
                    pen += if cp == 0x2003 { 2 * advance(&space) } else { advance(&space) };
                    previous = None;
                    continue;
                }
                match lookup.glyph(u32::from(b'?')) {
                    Some(glyph) => glyph,
                    None => continue,
                }
            }
        };
        if spacing.kerning
            && let Some(left) = previous
        {
            pen += i32::from(lookup.kerning(&left, &glyph));
        }
        let x = nearest_pixel(pen);
        let placed = Placed { cp, glyph, x, mark: false };
        let bitmap = if bitmaps { lookup.bitmap(&glyph) } else { None };
        f(&placed, bitmap);
        last_base_x = x;
        last_base_advance = nearest_pixel(advance(&glyph));
        pen += advance(&glyph);
        previous = Some(glyph);
    }
    pen
}

#[cfg(test)]
mod tests;
