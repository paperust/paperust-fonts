//! Writing `.epdfont` version 2, for the converter (`tools/epdfont`) and the tests.

use crate::epdfont::{EpdFont, FontError};
use crate::format::{
    ARRAY_HEADER_SIZE, DIRECTORY_ENTRY_SIZE, GLYPH_SIZE, HEADER_SIZE, INTERVAL_SIZE, KERNING_HEADER_SIZE, MAGIC,
    METRICS_SIZE, NAME_ENTRY_SIZE, NAMES_HEADER_SIZE, TAG_BITMAPS, TAG_CMAP, TAG_GLYPHS, TAG_KERNING, TAG_METRICS,
    TAG_NAMES, UNITS_PER_PIXEL, V2,
};

/// The identifiers of the strings of a font's names (section `NAME`).
pub mod names {
    /// The family, such as "Roboto".
    pub const FAMILY: u16 = 1;
    /// The style, such as "Bold Italic".
    pub const STYLE: u16 = 2;
    /// What the font was made from: the outline font and its version, the size.
    pub const SOURCE: u16 = 3;
    /// The copyright and license of the outlines.
    pub const LICENSE: u16 = 4;
    /// The program that wrote the file.
    pub const CONVERTER: u16 = 5;
}

/// One glyph to write.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GlyphData {
    pub width: u8,
    pub height: u8,
    /// The advance in whole pixels.
    pub advance_x: u8,
    /// The advance in sixteenths of a pixel.
    pub advance: u16,
    pub left: i16,
    pub top: i16,
    pub kern_left: u8,
    pub kern_right: u8,
    /// `width * height` pixels of 1 or 2 bits, row by row, most significant bits first;
    /// written padded or cut to the bytes they take.
    pub bitmap: Vec<u8>,
}

/// Class kerning: `cells[(left - 1) * right_classes + (right - 1)]` is the kerning in
/// sixteenths of a pixel of a glyph with the left class `left` before one with the right class
/// `right` (classes from 1; 0 is no kerning).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KerningClasses {
    pub left_classes: u16,
    pub right_classes: u16,
    pub cells: Vec<i16>,
}

/// The contents of a font, written as version 2 by [`FontBuilder::to_bytes`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FontBuilder {
    pub two_bit: bool,
    pub line_height: u16,
    pub ascender: i16,
    pub descender: i16,
    pub glyphs: Vec<GlyphData>,
    /// Code points and the index of their glyph in `glyphs`, sorted by code point.
    pub char_map: Vec<(u32, u32)>,
    pub kerning: Option<KerningClasses>,
    /// Strings by their identifier ([`names`]).
    pub names: Vec<(u16, String)>,
}

impl FontBuilder {
    /// The contents of a font of any version: its metrics, glyphs, code points and kerning.
    /// `None` when a glyph cannot be read.
    pub fn from_font(font: &EpdFont<'_>) -> Option<Self> {
        let mut glyphs = Vec::with_capacity(font.glyph_count());
        for id in 0..font.glyph_count() as u32 {
            let glyph = font.glyph_by_id(id)?;
            let bitmap = font.with_bitmap(&glyph, |bits| bits.to_vec())?;
            glyphs.push(GlyphData {
                width: glyph.width,
                height: glyph.height,
                advance_x: glyph.advance_x,
                advance: glyph.advance,
                left: glyph.left,
                top: glyph.top,
                kern_left: glyph.kern_left,
                kern_right: glyph.kern_right,
                bitmap,
            });
        }
        let kerning = font.kerning_classes();
        Some(Self {
            two_bit: font.is_two_bit(),
            line_height: font.advance_y(),
            ascender: font.ascender(),
            descender: font.descender(),
            glyphs,
            char_map: font.char_map(),
            kerning,
            names: (1..=names::CONVERTER).filter_map(|id| font.name(id).map(|name| (id, name))).collect(),
        })
    }

    /// The font as `.epdfont` version 2. An error for code points out of order, a glyph index
    /// past the glyphs, a kerning matrix of the wrong size, or a file past 4 GiB.
    pub fn to_bytes(&self) -> Result<Vec<u8>, FontError> {
        let bits = if self.two_bit { 2 } else { 1 };
        if self.char_map.windows(2).any(|pair| pair[0].0 >= pair[1].0)
            || self.char_map.iter().any(|(_, glyph)| *glyph as usize >= self.glyphs.len())
        {
            return Err(FontError::Corrupt);
        }

        let mut metrics = Vec::new();
        metrics.extend(self.line_height.to_le_bytes());
        metrics.extend(self.ascender.to_le_bytes());
        metrics.extend(self.descender.to_le_bytes());
        metrics.extend(UNITS_PER_PIXEL.to_le_bytes());
        metrics.extend([0; 4]);
        debug_assert_eq!(metrics.len(), METRICS_SIZE as usize);

        // Runs of code points whose glyphs follow one another.
        let mut intervals: Vec<(u32, u32, u32)> = Vec::new();
        for &(cp, glyph) in &self.char_map {
            match intervals.last_mut() {
                Some((first, last, id)) if cp == *last + 1 && glyph == *id + (cp - *first) => *last = cp,
                _ => intervals.push((cp, cp, glyph)),
            }
        }
        let mut cmap = array_header(INTERVAL_SIZE, intervals.len());
        for (first, last, id) in intervals {
            cmap.extend(first.to_le_bytes());
            cmap.extend(last.to_le_bytes());
            cmap.extend(id.to_le_bytes());
        }

        let mut glyphs = array_header(GLYPH_SIZE, self.glyphs.len());
        let mut bitmaps = Vec::new();
        for glyph in &self.glyphs {
            let len = (usize::from(glyph.width) * usize::from(glyph.height) * bits).div_ceil(8);
            let offset = u32::try_from(bitmaps.len()).map_err(|_| FontError::Corrupt)?;
            glyphs.extend([glyph.width, glyph.height, glyph.advance_x, 0]);
            glyphs.extend(glyph.left.to_le_bytes());
            glyphs.extend(glyph.top.to_le_bytes());
            glyphs.extend(glyph.advance.to_le_bytes());
            glyphs.extend([glyph.kern_left, glyph.kern_right]);
            glyphs.extend(offset.to_le_bytes());
            let mut bitmap = glyph.bitmap.clone();
            bitmap.resize(len, 0);
            bitmaps.extend(bitmap);
        }

        let mut sections: Vec<([u8; 4], Vec<u8>)> =
            vec![(TAG_METRICS, metrics), (TAG_CMAP, cmap), (TAG_GLYPHS, glyphs)];
        if let Some(kerning) = &self.kerning {
            let cells = usize::from(kerning.left_classes) * usize::from(kerning.right_classes);
            if kerning.cells.len() != cells {
                return Err(FontError::Corrupt);
            }
            let wide = kerning.cells.iter().any(|cell| i8::try_from(*cell).is_err());
            let size = if wide { 2 } else { 1 };
            let push_cell = |section: &mut Vec<u8>, cell: i16| {
                if wide {
                    section.extend(cell.to_le_bytes());
                } else {
                    section.push(cell as i8 as u8);
                }
            };
            // The sparse rows (format 1) when they are smaller than the matrix (format 0) and
            // the classes fit their u8 and the pairs their u16 index.
            let pairs = kerning.cells.iter().filter(|cell| **cell != 0).count();
            let sparse_bytes = (usize::from(kerning.left_classes) + 1) * 2 + pairs * (1 + size);
            let sparse = sparse_bytes < cells * size
                && kerning.left_classes <= 255
                && kerning.right_classes <= 255
                && pairs <= usize::from(u16::MAX);
            let mut section = Vec::with_capacity(KERNING_HEADER_SIZE as usize + cells * 2);
            section.extend((size as u16).to_le_bytes());
            section.extend(u16::from(sparse).to_le_bytes());
            section.extend(kerning.left_classes.to_le_bytes());
            section.extend(kerning.right_classes.to_le_bytes());
            let right = usize::from(kerning.right_classes);
            if sparse {
                let mut start = 0u16;
                section.extend(start.to_le_bytes());
                for row in kerning.cells.chunks(right.max(1)) {
                    start += row.iter().filter(|cell| **cell != 0).count() as u16;
                    section.extend(start.to_le_bytes());
                }
                for row in kerning.cells.chunks(right.max(1)) {
                    for (class, cell) in row.iter().enumerate().filter(|(_, cell)| **cell != 0) {
                        section.push(class as u8 + 1);
                        push_cell(&mut section, *cell);
                    }
                }
            } else {
                for cell in &kerning.cells {
                    push_cell(&mut section, *cell);
                }
            }
            sections.push((TAG_KERNING, section));
        }
        if !self.names.is_empty() {
            let mut section = Vec::new();
            section.extend((self.names.len() as u16).to_le_bytes());
            section.extend(0u16.to_le_bytes());
            let mut text_at = NAMES_HEADER_SIZE as usize + self.names.len() * NAME_ENTRY_SIZE as usize;
            for (id, text) in &self.names {
                let len = u16::try_from(text.len()).map_err(|_| FontError::Corrupt)?;
                section.extend(id.to_le_bytes());
                section.extend(len.to_le_bytes());
                section.extend((text_at as u32).to_le_bytes());
                text_at += text.len();
            }
            for (_, text) in &self.names {
                section.extend(text.as_bytes());
            }
            sections.push((TAG_NAMES, section));
        }
        sections.push((TAG_BITMAPS, bitmaps));

        let mut out = Vec::new();
        out.extend(MAGIC);
        out.extend(V2.to_le_bytes());
        out.extend(u16::from(self.two_bit).to_le_bytes());
        out.extend((sections.len() as u16).to_le_bytes());
        out.extend([0; 6]);
        debug_assert_eq!(out.len(), HEADER_SIZE);
        let mut offset = HEADER_SIZE + sections.len() * DIRECTORY_ENTRY_SIZE;
        let mut placed = Vec::new();
        for (tag, body) in &sections {
            offset = offset.next_multiple_of(4);
            out.extend(tag);
            out.extend(u32::try_from(offset).map_err(|_| FontError::Corrupt)?.to_le_bytes());
            out.extend(u32::try_from(body.len()).map_err(|_| FontError::Corrupt)?.to_le_bytes());
            placed.push(offset);
            offset += body.len();
        }
        for ((_, body), at) in sections.iter().zip(placed) {
            out.resize(at, 0);
            out.extend(body);
        }
        u32::try_from(out.len()).map_err(|_| FontError::Corrupt)?;
        Ok(out)
    }
}

fn array_header(record_size: u32, count: usize) -> Vec<u8> {
    let mut header = Vec::with_capacity(ARRAY_HEADER_SIZE as usize + count * record_size as usize);
    header.extend((record_size as u16).to_le_bytes());
    header.extend(0u16.to_le_bytes());
    header.extend((count as u32).to_le_bytes());
    header
}
