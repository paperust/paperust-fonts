use std::io::{self, Cursor, Read, Seek, SeekFrom};

use super::*;
use crate::format::{ARRAY_HEADER_SIZE, DIRECTORY_ENTRY_SIZE, HEADER_SIZE, INTERVAL_SIZE, TAG_CMAP};
use crate::write::{FontBuilder, GlyphData, KerningClasses, names};

const V1_METRICS_SIZE: usize = 18;
const V1_GLYPH_SIZE: usize = 14;
const MAGIC: u32 = 0x4644_5045;

/// One-bit font of version 1 with glyphs for `A` (3x2) and `?` (1x1).
fn tiny_font() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(MAGIC.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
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

/// A xorshift generator: the same cases every run.
fn generator(mut state: u32) -> impl FnMut() -> u32 {
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    }
}

/// A two-bit font of version 2 with `count` glyphs from U+0020, of varied sizes and advances
/// in sixteenths, kerning classes by the letter, and names.
fn generated(count: u32) -> FontBuilder {
    let mut random = generator(0x2545_f491);
    let mut glyphs = Vec::new();
    for index in 0..count {
        let (width, height) = ((random() % 20) as u8, (random() % 24) as u8);
        let len = (usize::from(width) * usize::from(height) * 2).div_ceil(8);
        let advance = (random() % 300) as u16 + 16;
        glyphs.push(GlyphData {
            width,
            height,
            advance_x: (advance / 16) as u8,
            advance,
            left: (random() % 5) as i16 - 2,
            top: (random() % 20) as i16,
            kern_left: (index % 4) as u8,
            kern_right: (index % 3) as u8,
            bitmap: (0..len).map(|_| random() as u8).collect(),
        });
    }
    FontBuilder {
        two_bit: true,
        line_height: 300,
        ascender: 20,
        descender: -6,
        glyphs,
        char_map: (0..count).map(|index| (0x20 + index, index)).collect(),
        kerning: Some(KerningClasses { left_classes: 3, right_classes: 2, cells: vec![-16, 5, 0, -40, 200, 1] }),
        names: vec![(names::FAMILY, "Test Sans".into()), (names::STYLE, "Regular".into())],
    }
}

#[test]
fn parses_metrics_and_glyphs() {
    let bytes = tiny_font();
    let font = EpdFont::parse(&bytes).unwrap();
    assert_eq!(font.version(), 1);
    assert_eq!((font.advance_y(), font.ascender(), font.descender()), (10, 8, -2));
    assert!(!font.is_two_bit());
    let a = font.glyph(0x41).unwrap();
    assert_eq!((a.id, a.width, a.height, a.advance_x, a.advance, a.left, a.top), (1, 3, 2, 4, 64, 1, 2));
    assert_eq!(font.with_bitmap(&a, |bits| bits[0]), Some(0b1011_1000));
    assert_eq!(font.glyph(0x42), None);
    assert_eq!(font.glyph_by_id(0).unwrap().width, 1);
    assert_eq!(font.char_map(), [(0x3F, 0), (0x41, 1)]);
    assert!(!font.has_kerning());
    assert_eq!(font.kerning(&a, &a), 0);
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
    let mut bad_version = bytes.clone();
    bad_version[4] = 3;
    assert_eq!(EpdFont::parse(&bad_version).unwrap_err(), FontError::UnsupportedVersion(3));
    // A glyph offset past the bitmap.
    let mut bad_glyph = bytes.clone();
    let glyph_offset_field = HEADER_SIZE + V1_METRICS_SIZE + 2 * INTERVAL_SIZE as usize + V1_GLYPH_SIZE + 10;
    bad_glyph[glyph_offset_field] = 200;
    assert_eq!(EpdFont::parse(&bad_glyph).unwrap_err(), FontError::Corrupt);
    // An interval pointing past the glyph table.
    let mut bad_interval = bytes;
    bad_interval[HEADER_SIZE + V1_METRICS_SIZE + INTERVAL_SIZE as usize + 8] = 5;
    assert_eq!(EpdFont::parse(&bad_interval).unwrap_err(), FontError::Corrupt);
}

/// A version 1 font written as version 2 has the same glyphs, bitmaps and measures.
#[test]
fn version_1_converts_to_version_2_without_loss() {
    let v1 = tiny_font();
    let old = EpdFont::parse(&v1).unwrap();
    let v2 = FontBuilder::from_font(&old).unwrap().to_bytes().unwrap();
    let new = EpdFont::parse(&v2).unwrap();
    assert_eq!(new.version(), 2);
    assert_eq!((new.advance_y(), new.ascender(), new.descender(), new.is_two_bit()), (10, 8, -2, false));
    for cp in [0x3F, 0x41, 0x42] {
        let (a, b) = (old.glyph(cp), new.glyph(cp));
        assert_eq!(
            a.map(|g| (g.id, g.width, g.height, g.advance_x, g.advance, g.left, g.top)),
            b.map(|g| (g.id, g.width, g.height, g.advance_x, g.advance, g.left, g.top))
        );
        if let (Some(a), Some(b)) = (a, b) {
            assert_eq!(old.with_bitmap(&a, <[u8]>::to_vec), new.with_bitmap(&b, <[u8]>::to_vec));
        }
    }
    for text in [&b"A"[..], b"AB", b"?A?"] {
        assert_eq!(old.text_bounds(text), new.text_bounds(text));
        assert_eq!(old.text_bounds(text), new.text_bounds_spaced(text, Spacing::FINE), "no kerning, whole advances");
    }
    assert_eq!(FontBuilder::from_font(&new).unwrap().to_bytes().unwrap(), v2, "written again the same");
}

#[test]
fn version_2_has_advances_in_sixteenths_kerning_and_names() {
    let builder = generated(100);
    let bytes = builder.to_bytes().unwrap();
    let font = EpdFont::parse(&bytes).unwrap();
    assert_eq!((font.advance_y(), font.glyph_count()), (300, 100));
    assert!(font.has_kerning());
    assert_eq!(font.name(names::FAMILY).as_deref(), Some("Test Sans"));
    assert_eq!(font.name(names::LICENSE), None);
    for (index, data) in builder.glyphs.iter().enumerate() {
        let glyph = font.glyph(0x20 + index as u32).unwrap();
        assert_eq!((glyph.id, glyph.advance, glyph.advance_x), (index as u32, data.advance, data.advance_x));
        assert_eq!(font.with_bitmap(&glyph, <[u8]>::to_vec).unwrap(), data.bitmap);
    }
    let glyph = |cp: char| font.glyph(u32::from(cp)).unwrap();
    // Left classes 0..=3 by index % 4, right classes 0..=2 by index % 3 (from U+0020).
    let (l1, l2, l3) = (glyph('!'), glyph('"'), glyph('#'));
    let (r1, r2) = (glyph('!'), glyph('"'));
    assert_eq!((l1.kern_left, l2.kern_left, l3.kern_left, r1.kern_right, r2.kern_right), (1, 2, 3, 1, 2));
    assert_eq!(font.kerning(&l1, &r1), -16);
    assert_eq!(font.kerning(&l2, &r2), -40);
    assert_eq!(font.kerning(&l3, &r1), 200, "wide cells");
    assert_eq!(font.kerning(&glyph(' '), &r1), 0, "class 0");
    assert_eq!(font.kerning_classes(), builder.kerning);
    assert_eq!(FontBuilder::from_font(&font).as_ref(), Some(&builder));
}

#[test]
fn fine_spacing_places_glyphs_at_the_nearest_pixel_with_kerning() {
    let mut builder = generated(4);
    for glyph in &mut builder.glyphs {
        (glyph.width, glyph.height, glyph.left, glyph.bitmap) = (1, 1, 0, vec![0]);
    }
    // ' ' 10.5 px, '!' 7.25 px, '"' 5 px, '#' 9.9375 px.
    for (glyph, advance) in builder.glyphs.iter_mut().zip([168, 116, 80, 159]) {
        glyph.advance = advance;
        glyph.advance_x = ((advance + 8) / 16) as u8;
    }
    let bytes = builder.to_bytes().unwrap();
    let font = EpdFont::parse(&bytes).unwrap();
    let xs = |spacing| {
        let mut xs = Vec::new();
        font.place(b"!\"#!", spacing, false, &mut |placed, _| xs.push(placed.x));
        xs
    };
    assert_eq!(xs(Spacing { fractional: false, kerning: false }), [0, 7, 12, 22]);
    // 0, 7.25, 12.25, 22.1875.
    assert_eq!(xs(Spacing { fractional: true, kerning: false }), [0, 7, 12, 22]);
    // Kerning: '!' (left 1) '"' (right 2) +5/16; '"' (left 2) '#' (right 0) none; '#' (left 3)
    // '!' (right 1) +200/16: 0, 7.5625, 12.5625, 34.9375.
    assert_eq!(xs(Spacing::FINE), [0, 8, 13, 35]);
    assert_eq!(font.text_width(b"!\"#!"), 23);
    assert_eq!(font.render_width_spaced(b"!\"#!", Spacing::FINE), 36);
    assert_eq!(font.render_width_spaced(b"!\"#!", Spacing::WHOLE), font.render_width(b"!\"#!"));
}

#[test]
fn version_2_files_of_later_writers_are_read() {
    let builder = generated(10);
    let bytes = builder.to_bytes().unwrap();
    // A section of an unknown tag is skipped: rename the names section.
    let mut unknown = bytes.clone();
    let sections = usize::from(u16::from_le_bytes([bytes[8], bytes[9]]));
    for index in 0..sections {
        let at = HEADER_SIZE + index * 12;
        if &unknown[at..at + 4] == b"NAME" {
            unknown[at..at + 4].copy_from_slice(b"ZZZZ");
        }
        if &unknown[at..at + 4] == b"KERN" {
            // A kerning format of a later writer leaves the font without kerning.
            let offset = u32::from_le_bytes(unknown[at + 4..at + 8].try_into().unwrap()) as usize;
            unknown[offset + 2] = 2;
        }
    }
    let font = EpdFont::parse(&unknown).unwrap();
    assert_eq!(font.name(names::FAMILY), None);
    assert!(!font.has_kerning());
    assert_eq!(font.glyph(0x21).unwrap().advance, builder.glyphs[1].advance);
}

/// Sparse kerning rows (format 1) read as the matrix they stand for, from memory and through
/// the cache, and a writer picks them only when they are smaller.
#[test]
fn sparse_kerning_reads_as_the_matrix() {
    let mut builder = generated(10);
    let (left, right) = (40u16, 30u16);
    let mut cells = vec![0i16; usize::from(left) * usize::from(right)];
    for (index, cell) in cells.iter_mut().enumerate().filter(|(index, _)| index % 37 == 3) {
        *cell = if index % 2 == 0 { -(index as i16) } else { 300 + index as i16 };
    }
    builder.kerning = Some(KerningClasses { left_classes: left, right_classes: right, cells: cells.clone() });
    for glyph in builder.glyphs.iter_mut() {
        glyph.kern_left = 0;
        glyph.kern_right = 0;
    }
    let bytes = builder.to_bytes().unwrap();
    let font = EpdFont::parse(&bytes).unwrap();
    assert!(font.tables.kerning.unwrap().sparse);
    assert!(bytes.len() < 1000 + cells.len() * 2, "the sparse rows are smaller than the matrix");
    let classes = font.kerning_classes().unwrap();
    assert_eq!(classes.cells, cells);
    let cache = GlyphCache::new(64 * 1024);
    let opened = EpdFont::open(Cursor::new(bytes.clone()), &cache).unwrap();
    assert_eq!(opened.kerning_classes().unwrap().cells, cells);
    let glyph = |l: u8, r: u8| Glyph { kern_left: l, kern_right: r, ..font.glyph(0x21).unwrap() };
    for l in 0..=left as u8 + 1 {
        for r in 0..=right as u8 + 1 {
            let expected = if l == 0 || r == 0 || u16::from(l) > left || u16::from(r) > right {
                0
            } else {
                i32::from(cells[usize::from(l - 1) * usize::from(right) + usize::from(r - 1)])
            };
            assert_eq!(font.kerning(&glyph(l, 0), &glyph(0, r)), expected, "{l} {r}");
            assert_eq!(opened.kerning(&glyph(l, 0), &glyph(0, r)), expected, "{l} {r}");
        }
    }
    // A full matrix stays a matrix.
    builder.kerning = Some(KerningClasses { left_classes: 2, right_classes: 2, cells: vec![1, 2, 3, 4] });
    let bytes = builder.to_bytes().unwrap();
    assert!(!EpdFont::parse(&bytes).unwrap().tables.kerning.unwrap().sparse);
}

#[test]
fn damaged_version_2_files_are_errors_or_fonts_that_measure() {
    let bytes = generated(40).to_bytes().unwrap();
    for len in 0..bytes.len() {
        if let Ok(font) = EpdFont::parse(&bytes[..len]) {
            let _ = font.text_bounds_spaced(b"!#$%&", Spacing::FINE);
        }
    }
    let mut random = generator(7);
    for _ in 0..4000 {
        let mut damaged = bytes.clone();
        for _ in 0..1 + random() % 4 {
            let at = random() as usize % damaged.len().min(600);
            damaged[at] = random() as u8;
        }
        if let Ok(font) = EpdFont::parse(&damaged) {
            exercise(&font);
        }
        let cache = GlyphCache::new(0);
        if let Ok(font) = EpdFont::open(Cursor::new(damaged), &cache) {
            exercise(&font);
        }
    }
}

/// Measures, places with bitmaps and looks up a font: no panic.
fn exercise(font: &EpdFont) {
    let text = "!\"#$%&'()*+ x\u{301} \u{2003}A".as_bytes();
    let _ = (font.text_bounds(text), font.text_bounds_spaced(text, Spacing::FINE), font.char_map(), font.name(1));
    let _ = font.kerning_classes();
    font.place(text, Spacing::FINE, true, &mut |placed, bitmap| {
        if let Some(bitmap) = bitmap {
            let depth = if font.is_two_bit() { 2 } else { 1 };
            assert!(bitmap.len() * 8 >= usize::from(placed.glyph.width) * usize::from(placed.glyph.height) * depth);
        }
    });
    for id in [0, 1, 39, u32::MAX] {
        if let Some(glyph) = font.glyph_by_id(id) {
            let _ = font.with_bitmap(&glyph, |bits| bits.len());
        }
    }
}

/// The same font in memory and from a file through the cache gives the same glyphs, bitmaps,
/// kerning and measures, also with a cache too small for them.
#[test]
fn a_font_from_a_file_reads_as_the_font_in_memory() {
    let builder = generated(600);
    let bytes = builder.to_bytes().unwrap();
    let memory = EpdFont::parse(&bytes).unwrap();
    for budget in [0, 16 * 1024, 64 * 1024] {
        let cache = GlyphCache::new(budget);
        let file = EpdFont::open(Cursor::new(bytes.clone()), &cache).unwrap();
        let mut random = generator(budget as u32 + 1);
        for _ in 0..3000 {
            let cp = 0x20 + random() % 650;
            let (a, b) = (memory.glyph(cp), file.glyph(cp));
            assert_eq!(a, b);
            if let Some(glyph) = a {
                assert_eq!(memory.with_bitmap(&glyph, <[u8]>::to_vec), file.with_bitmap(&glyph, <[u8]>::to_vec));
                let right = memory.glyph(0x20 + random() % 600).unwrap();
                assert_eq!(memory.kerning(&glyph, &right), file.kerning(&glyph, &right));
            }
        }
        let text: Vec<u8> = (0..200).map(|index| 0x21 + (index * 7 % 90) as u8).collect();
        assert_eq!(memory.text_bounds(&text), file.text_bounds(&text));
        assert_eq!(memory.text_bounds_spaced(&text, Spacing::FINE), file.text_bounds_spaced(&text, Spacing::FINE));
        assert_eq!(memory.char_map(), file.char_map());
        assert_eq!(memory.name(names::STYLE), file.name(names::STYLE));
        assert_eq!(FontBuilder::from_font(&file).as_ref(), Some(&builder));
        let stats = cache.stats();
        assert!(stats.glyph_hits > 0 && stats.bitmap_hits > 0 && stats.kerning_hits > 0, "{stats:?}");
        assert!(!file.read_failed());
    }
}

#[test]
fn the_cache_keeps_the_glyphs_in_use() {
    let bytes = generated(300).to_bytes().unwrap();
    let cache = GlyphCache::new(16 * 1024);
    assert!(cache.memory() <= 16 * 1024 + 64, "{}", cache.memory());
    let font = EpdFont::open(Cursor::new(bytes), &cache).unwrap();
    let text: Vec<u8> = (b'A'..=b'z').collect();
    font.place(&text, Spacing::FINE, true, &mut |_, _| {});
    cache.reset_stats();
    // A page drawn again and again: no reads.
    for _ in 0..10 {
        font.place(&text, Spacing::FINE, true, &mut |_, bitmap| assert!(bitmap.is_some()));
    }
    let stats = cache.stats();
    assert_eq!((stats.glyph_misses, stats.bitmap_misses, stats.reads), (0, 0, 0), "{stats:?}");
    // Every glyph once, then the page again: the page's glyphs are read again at most once.
    for cp in 0x20..0x20 + 300 {
        if let Some(glyph) = font.glyph(cp) {
            font.with_bitmap(&glyph, |_| ());
        }
    }
    font.place(&text, Spacing::FINE, true, &mut |_, _| {});
    cache.reset_stats();
    font.place(&text, Spacing::FINE, true, &mut |_, _| {});
    assert_eq!(cache.stats().reads, 0);
}

#[test]
fn version_1_from_a_file_reads_in_place() {
    let bytes = tiny_font();
    let cache = GlyphCache::new(0);
    let font = EpdFont::open(Cursor::new(bytes.clone()), &cache).unwrap();
    assert_eq!(font.version(), 1);
    assert_eq!(font.text_width(b"AB"), 5);
    let a = font.glyph(0x41).unwrap();
    assert_eq!(font.with_bitmap(&a, |bits| bits[0]), Some(0b1011_1000));
    // A glyph made up by the caller is not read.
    assert_eq!(font.with_bitmap(&Glyph { data_offset: 0, ..a }, |bits| bits.len()), None);
    assert_eq!(EpdFont::open(Cursor::new(bytes[..20].to_vec()), &cache).unwrap_err(), FontError::TooShort);
}

/// A file that fails after a number of reads, as the card does when it is removed.
struct Removable {
    bytes: Cursor<Vec<u8>>,
    reads_left: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Read for Removable {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use std::sync::atomic::Ordering;
        match self.reads_left.load(Ordering::SeqCst) {
            0 => return Err(io::Error::new(io::ErrorKind::NotFound, "card removed")),
            usize::MAX => {}
            left => self.reads_left.store(left - 1, Ordering::SeqCst),
        }
        self.bytes.read(buf)
    }
}

impl Seek for Removable {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.bytes.seek(position)
    }
}

#[test]
fn a_removed_card_leaves_the_glyphs_in_the_cache_and_marks_the_font() {
    let bytes = generated(200).to_bytes().unwrap();
    let reads_left = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX));
    let cache = GlyphCache::new(16 * 1024);
    let file = Removable { bytes: Cursor::new(bytes), reads_left: reads_left.clone() };
    let font = EpdFont::open(file, &cache).unwrap();
    let a = font.glyph(u32::from('A')).unwrap();
    let width = font.text_width(b"AAA");
    reads_left.store(0, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(font.text_width(b"AAA"), width, "from the cache");
    assert!(!font.read_failed());
    assert_eq!(font.glyph(u32::from('B')), None);
    assert!(font.read_failed());
    assert_eq!(font.glyph(u32::from('A')), Some(a));
    let _ = (font.text_bounds_spaced(b"BCDEFG", Spacing::FINE), font.name(names::FAMILY), font.char_map());
    font.place(b"BCD", Spacing::FINE, true, &mut |_, bitmap| assert!(bitmap.is_none()));
    // The file is no longer read once a read failed.
    let reads = cache.stats().reads;
    reads_left.store(usize::MAX, std::sync::atomic::Ordering::SeqCst);
    let _ = font.glyph(u32::from('C'));
    assert_eq!(cache.stats().reads, reads);
}

#[test]
fn faces_of_a_family_share_the_cache() {
    let bytes = generated(50).to_bytes().unwrap();
    let cache = GlyphCache::new(0);
    let regular = EpdFont::open(Cursor::new(bytes.clone()), &cache).unwrap();
    let bold = EpdFont::open(Cursor::new(bytes), &cache).unwrap();
    let (a, b) = (regular.glyph(0x30).unwrap(), bold.glyph(0x30).unwrap());
    assert_eq!(a, b);
    assert_eq!(cache.stats().glyph_misses, 2, "one slot per face");
    let family = crate::FontFamily { bold: Some(bold), ..crate::FontFamily::new(regular) };
    assert!(!family.read_failed());
}

/// The reader keeps dozens of faces (four sizes of three styles and the interface), in every
/// family it registers: a face stays a small handle on its bytes or its file.
#[test]
fn a_face_is_small() {
    assert!(std::mem::size_of::<EpdFont<'static>>() <= 72, "{}", std::mem::size_of::<EpdFont<'static>>());
}

/// A line of no height would let a page take lines without end, and one taller than any
/// screen is no font of this reader: both are refused, in memory and in a file.
#[test]
fn line_heights_of_zero_or_past_1024_are_refused() {
    for (line_height, good) in [(0, false), (1, true), (1024, true), (1025, false)] {
        let bytes = FontBuilder { line_height, ..generated(10) }.to_bytes().unwrap();
        assert_eq!(EpdFont::parse(&bytes).is_ok(), good, "{line_height}");
        let cache = GlyphCache::new(0);
        assert_eq!(EpdFont::open(Cursor::new(bytes), &cache).is_ok(), good, "{line_height}");
    }
    let mut v1 = tiny_font();
    v1[HEADER_SIZE] = 0;
    assert_eq!(EpdFont::parse(&v1).err(), Some(FontError::Corrupt));
}

/// Where the cmap of a font of version 2 is: its records.
fn cmap_records(bytes: &[u8]) -> usize {
    let sections = usize::from(u16::from_le_bytes([bytes[8], bytes[9]]));
    (0..sections)
        .map(|index| HEADER_SIZE + index * DIRECTORY_ENTRY_SIZE)
        .find(|at| bytes[*at..*at + 4] == TAG_CMAP)
        .map(|at| u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize)
        .unwrap()
        + ARRAY_HEADER_SIZE as usize
}

/// Intervals too many to keep in memory are still checked when a file opens, so a search in
/// the file finds no overlapping or unsorted ones; the map of characters has no more entries
/// than glyphs.
#[test]
fn intervals_searched_in_the_file_are_checked_when_it_opens() {
    let count = (crate::MAX_INTERVAL_BYTES / INTERVAL_SIZE as usize + 20) as u32;
    let builder =
        FontBuilder { char_map: (0..count).map(|index| (0x20 + 2 * index, index)).collect(), ..generated(count) };
    let bytes = builder.to_bytes().unwrap();
    let cache = GlyphCache::new(0);
    let font = EpdFont::open(Cursor::new(bytes.clone()), &cache).unwrap();
    assert_eq!(font.char_map().len(), count as usize);
    assert_eq!(font.glyph(0x20 + 2 * (count - 1)).map(|glyph| glyph.id), Some(count - 1));
    // The last two intervals swapped: unsorted.
    let at = cmap_records(&bytes) + (count as usize - 2) * INTERVAL_SIZE as usize;
    let mut swapped = bytes.clone();
    let (a, b) = swapped[at..at + 2 * INTERVAL_SIZE as usize].split_at_mut(INTERVAL_SIZE as usize);
    a.swap_with_slice(b);
    assert_eq!(EpdFont::open(Cursor::new(swapped), &cache).err(), Some(FontError::Corrupt));
    // The last interval spanning every code point past the glyphs.
    let mut wide = bytes;
    let last = cmap_records(&wide) + (count as usize - 1) * INTERVAL_SIZE as usize;
    wide[last + 4..last + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(EpdFont::open(Cursor::new(wide), &cache).err(), Some(FontError::Corrupt));
}
