//! Shaping: the glyphs of a run of text placed as they are drawn, so that the layout measures a
//! word with the same code the renderer draws it with.
//!
//! A [`Shaper`] takes a [`Run`] (text in one direction) and a font, and hands out the glyphs in
//! drawing order, left to right, each with its place ([`GlyphPos`]) and, when asked, its bitmap;
//! it returns the [`Extent`] of the run: where the pen ends and the box of the ink. Nothing is
//! allocated per glyph: a run is placed as it is read, and a run that must be reordered (right
//! to left) or joined (Arabic) is decoded into a buffer on the stack, or on the heap for a run
//! of more than [`STACK_CODEPOINTS`] code points.
//!
//! [`TextShaper`] is the shaper of the reader, in two modes. With `runs` off it is the shaping
//! of layout version 3, kept as it was for the screens and for the tests that compare with it:
//! text with Arabic letters is joined and put in its own visual order ([`arabic::shape_text`]),
//! Thai text in clusters, other text left to right with combining marks over their base, and
//! the width is the box of the ink from the origin (the sum of the advances for Arabic and Thai
//! text). With `runs` on (version 4) a run has one direction, which the caller resolved
//! ([`paperust_text::bidi`]): Arabic letters take the joining forms the font has in logical order, a
//! right-to-left run is drawn from its end with its brackets mirrored (a base letter keeps the
//! marks after it: combining marks, harakat, Hebrew points), Thai text is drawn in clusters, and every glyph sits at the pixel
//! nearest a pen that moves by the advances and the kerning of the [`Spacing`].

use paperust_text::bidi::{self, Dir};
use paperust_text::{Codepoints, Scripts, arabic, is_combining_mark, thai};

use crate::epdfont::{EpdFont, Glyph, Lookup, Spacing, nearest_pixel, place};

/// Code points of a run that is reordered or joined on the stack; a longer run takes a buffer
/// on the heap.
pub const STACK_CODEPOINTS: usize = 64;

/// Text in one direction: a word, or a piece of one between changes of direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run<'t> {
    pub text: &'t [u8],
    pub dir: Dir,
}

impl<'t> Run<'t> {
    pub const fn new(text: &'t [u8], dir: Dir) -> Self {
        Self { text, dir }
    }

    /// A left-to-right run.
    pub const fn ltr(text: &'t [u8]) -> Self {
        Self { text, dir: Dir::Ltr }
    }
}

/// A glyph placed by a [`Shaper`]: the code point it stands for (after joining and mirroring),
/// the glyph, and its origin in whole pixels from the start of the run, `y` down from the
/// baseline (a combining mark is a pixel higher, -1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlyphPos {
    pub cp: u32,
    pub glyph: Glyph,
    pub x: i32,
    pub y: i32,
}

/// What a run takes on a line, in whole pixels from its origin: where the pen ends (the advance
/// of the run), and the box of its ink, from `left` (at most 0) to `right` (at least 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Extent {
    pub advance: i32,
    pub left: i32,
    pub right: i32,
}

impl Extent {
    fn ink(&mut self, x: i32, glyph: &Glyph) {
        let left = x + i32::from(glyph.left);
        self.left = self.left.min(left);
        self.right = self.right.max(left + i32::from(glyph.width));
    }
}

/// Places the glyphs of runs of text.
pub trait Shaper {
    /// Places the glyphs of `run` in `font` in drawing order, left to right, and hands each to
    /// `f` with its bitmap when `bitmaps` (`None` when it cannot be read); returns the extent of
    /// the run. `f` must not use the font.
    fn shape(
        &self,
        run: Run<'_>,
        font: &EpdFont<'_>,
        bitmaps: bool,
        f: &mut dyn FnMut(&GlyphPos, Option<&[u8]>),
    ) -> Extent;

    /// The width the layout gives a run: what [`Shaper::shape`] places, measured.
    fn width(&self, run: Run<'_>, font: &EpdFont<'_>) -> i32;
}

/// The shaper of the reader (the module's description has the two modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TextShaper {
    /// The advances and the kerning.
    pub spacing: Spacing,
    /// Runs of one direction, placed with the pen (version 4); off, the shaping of version 3.
    pub runs: bool,
    /// A run is as wide as its advance, where the pen ends; off, as the box of its ink from the
    /// origin, or (Arabic and Thai text) the sum of its advances, as in version 3.
    pub advance_widths: bool,
}

impl TextShaper {
    /// The shaping and the widths of version 3 with whole advances: the screens' text.
    pub const VERSION_3: Self = Self { spacing: Spacing::WHOLE, runs: false, advance_widths: false };

    /// The shaping of version 3 with a spacing.
    pub const fn version_3(spacing: Spacing) -> Self {
        Self { spacing, runs: false, advance_widths: false }
    }
}

impl Shaper for TextShaper {
    fn shape(
        &self,
        run: Run<'_>,
        font: &EpdFont<'_>,
        bitmaps: bool,
        f: &mut dyn FnMut(&GlyphPos, Option<&[u8]>),
    ) -> Extent {
        let line_height = font.advance_y();
        font.with_lookup(|lookup| {
            if self.runs {
                shape_run(lookup, run, self.spacing, line_height, bitmaps, f)
            } else {
                shape_version_3(lookup, run.text, self.spacing, line_height, bitmaps, f)
            }
        })
    }

    fn width(&self, run: Run<'_>, font: &EpdFont<'_>) -> i32 {
        if !self.runs && !self.advance_widths {
            return font.render_width_spaced(run.text, self.spacing);
        }
        let extent = self.shape(run, font, false, &mut |_, _| {});
        let scripts = || Scripts::detect(run.text);
        if self.advance_widths || scripts().arabic || scripts().thai {
            extent.advance
        } else {
            extent.right - extent.left
        }
    }
}

/// Hands a glyph to `f` with its bitmap when `bitmaps`, and notes its ink.
fn emit(
    lookup: &mut dyn Lookup,
    position: GlyphPos,
    bitmaps: bool,
    extent: &mut Extent,
    f: &mut dyn FnMut(&GlyphPos, Option<&[u8]>),
) {
    extent.ink(position.x, &position.glyph);
    let bitmap = if bitmaps { lookup.bitmap(&position.glyph) } else { None };
    f(&position, bitmap);
}

/// The vertical offset of a Thai mark, from the units of a 26-pixel font, as version 3 drew it:
/// only the marks above are lifted, truncated toward zero.
fn thai_mark_y(y_offset: i8, line_height: u16) -> i32 {
    if y_offset < -2 { (f32::from(y_offset) * (f32::from(line_height) / 26.0)) as i32 } else { 0 }
}

/// The shaping of version 3, as the renderer drew text and its width was measured before the
/// shaper (`draw_text`, `draw_text_spaced` and `render_width_spaced`).
fn shape_version_3(
    lookup: &mut dyn Lookup,
    text: &[u8],
    spacing: Spacing,
    line_height: u16,
    bitmaps: bool,
    f: &mut dyn FnMut(&GlyphPos, Option<&[u8]>),
) -> Extent {
    let mut extent = Extent::default();
    let scripts = Scripts::detect(text);
    let question = u32::from(b'?');
    // A glyph of the font, or the advance of a missing en, em or no-break space, or `?`.
    enum Found {
        Glyph(Glyph),
        Space(i32),
        Nothing,
    }
    let find = |lookup: &mut dyn Lookup, cp: u32| match lookup.glyph(cp) {
        Some(glyph) => Found::Glyph(glyph),
        None => {
            if matches!(cp, 0x2002 | 0x2003 | 0x00A0)
                && let Some(space) = lookup.glyph(u32::from(b' '))
            {
                let advance = i32::from(space.advance_x);
                return Found::Space(if cp == 0x2003 { 2 * advance } else { advance });
            }
            lookup.glyph(question).map_or(Found::Nothing, Found::Glyph)
        }
    };
    if scripts.arabic {
        // Shaped and in visual order; marks of other scripts do not advance.
        let mut cursor = 0;
        for cp in arabic::shape_text(text) {
            match find(lookup, cp) {
                Found::Glyph(glyph) => {
                    emit(lookup, GlyphPos { cp, glyph, x: cursor, y: 0 }, bitmaps, &mut extent, f);
                    if !is_combining_mark(cp) {
                        cursor += i32::from(glyph.advance_x);
                    }
                }
                Found::Space(advance) => cursor += advance,
                Found::Nothing => {}
            }
        }
        extent.advance = cursor;
        return extent;
    }
    if scripts.thai {
        // In clusters: marks drawn from the end of the glyph before them.
        let (mut x, mut rest) = (0, text);
        while !rest.is_empty() {
            let (cluster, after) = thai::next_glyphs(rest);
            rest = after;
            let mut base_x = x;
            for positioned in cluster.iter() {
                let Some(glyph) = lookup.glyph(positioned.codepoint).or_else(|| lookup.glyph(question)) else {
                    continue;
                };
                let glyph_x = if positioned.zero_advance { base_x } else { x } + i32::from(positioned.x_offset);
                let y = thai_mark_y(positioned.y_offset, line_height);
                let position = GlyphPos { cp: positioned.codepoint, glyph, x: glyph_x, y };
                emit(lookup, position, bitmaps, &mut extent, f);
                if !positioned.zero_advance {
                    x += i32::from(glyph.advance_x);
                    base_x = x;
                }
            }
        }
        extent.advance = x;
        return extent;
    }
    if spacing != Spacing::WHOLE {
        let pen = place(lookup, text, spacing, bitmaps, &mut |placed, bitmap| {
            let y = if placed.mark { -1 } else { 0 };
            extent.ink(placed.x, &placed.glyph);
            f(&GlyphPos { cp: placed.cp, glyph: placed.glyph, x: placed.x, y }, bitmap);
        });
        extent.advance = nearest_pixel(pen);
        return extent;
    }
    let (mut cursor, mut last_base_x, mut last_base_advance) = (0, 0, 0);
    for cp in Codepoints::new(text) {
        if is_combining_mark(cp) {
            // Centred over the previous base glyph, one pixel higher.
            if let Some(glyph) = lookup.glyph(cp) {
                let x = last_base_x + last_base_advance / 2 - i32::from(glyph.width) / 2;
                emit(lookup, GlyphPos { cp, glyph, x, y: -1 }, bitmaps, &mut extent, f);
            }
            continue;
        }
        last_base_x = cursor;
        match find(lookup, cp) {
            Found::Glyph(glyph) => {
                emit(lookup, GlyphPos { cp, glyph, x: cursor, y: 0 }, bitmaps, &mut extent, f);
                cursor += i32::from(glyph.advance_x);
            }
            Found::Space(advance) => cursor += advance,
            Found::Nothing => {}
        }
        last_base_advance = cursor - last_base_x;
    }
    extent.advance = cursor;
    extent
}

/// The pen of version 4: glyphs at the pixel nearest a position in sixteenths that moves by
/// the advances and the kerning of neighbouring base glyphs.
struct Pen<'f> {
    spacing: Spacing,
    bitmaps: bool,
    line_height: u16,
    /// In sixteenths of a pixel.
    pen: i32,
    previous: Option<Glyph>,
    last_base_x: i32,
    last_base_advance: i32,
    extent: Extent,
    f: &'f mut dyn FnMut(&GlyphPos, Option<&[u8]>),
}

impl Pen<'_> {
    fn advance(&self, glyph: &Glyph) -> i32 {
        if self.spacing.fractional { i32::from(glyph.advance) } else { i32::from(glyph.advance_x) * 16 }
    }

    fn emit(&mut self, lookup: &mut dyn Lookup, position: GlyphPos) {
        emit(lookup, position, self.bitmaps, &mut self.extent, self.f);
    }

    /// A base glyph at the pen, which then moves by its advance. A missing glyph is `?`, but
    /// the missing en, em and no-break spaces, which move the pen by the space's advance (two
    /// for the em space). Returns where it was put.
    fn base(&mut self, lookup: &mut dyn Lookup, cp: u32, x_offset: i32) -> i32 {
        let glyph = match lookup.glyph(cp) {
            Some(glyph) => glyph,
            None => {
                if matches!(cp, 0x2002 | 0x2003 | 0x00A0)
                    && let Some(space) = lookup.glyph(u32::from(b' '))
                {
                    self.pen += if cp == 0x2003 { 2 * self.advance(&space) } else { self.advance(&space) };
                    self.previous = None;
                    return nearest_pixel(self.pen);
                }
                match lookup.glyph(u32::from(b'?')) {
                    Some(glyph) => glyph,
                    None => return nearest_pixel(self.pen),
                }
            }
        };
        if self.spacing.kerning
            && let Some(left) = self.previous
        {
            self.pen += i32::from(lookup.kerning(&left, &glyph));
        }
        let x = nearest_pixel(self.pen) + x_offset;
        self.emit(lookup, GlyphPos { cp, glyph, x, y: 0 });
        self.last_base_x = x;
        self.last_base_advance = nearest_pixel(self.advance(&glyph));
        self.pen += self.advance(&glyph);
        self.previous = Some(glyph);
        x
    }

    /// A combining mark centred over the base glyph before it, a pixel higher; a missing mark
    /// is left out.
    fn mark(&mut self, lookup: &mut dyn Lookup, cp: u32) {
        let Some(glyph) = lookup.glyph(cp) else { return };
        let x = self.last_base_x + self.last_base_advance / 2 - i32::from(glyph.width) / 2;
        self.emit(lookup, GlyphPos { cp, glyph, x, y: -1 });
    }

    /// A Thai mark from the end of the glyph before it, lifted in proportion to the font.
    fn thai_mark(&mut self, lookup: &mut dyn Lookup, positioned: &thai::PositionedGlyph) {
        let Some(glyph) = lookup.glyph(positioned.codepoint).or_else(|| lookup.glyph(u32::from(b'?'))) else {
            return;
        };
        let x = nearest_pixel(self.pen) + i32::from(positioned.x_offset);
        let y = thai_mark_y(positioned.y_offset, self.line_height);
        self.emit(lookup, GlyphPos { cp: positioned.codepoint, glyph, x, y });
    }

    /// A code point in drawing order: a mark over its base, any other as a base.
    fn next(&mut self, lookup: &mut dyn Lookup, cp: u32) {
        if is_mark(cp) {
            self.mark(lookup, cp);
        } else {
            self.base(lookup, cp, 0);
        }
    }
}

/// A mark drawn over the base before it, without an advance: the combining marks, and the
/// other non-spacing marks of bidi (the harakat of Arabic, the points of Hebrew).
fn is_mark(cp: u32) -> bool {
    is_combining_mark(cp) || bidi::class(cp) == bidi::BidiClass::NSM
}

/// Decodes `text` into a buffer of its code points, on the stack when they are few, and runs
/// `f` with it.
fn with_codepoints<R>(text: &[u8], f: impl FnOnce(&mut [u32]) -> R) -> R {
    let count = Codepoints::new(text).count();
    if count <= STACK_CODEPOINTS {
        let mut buffer = [0; STACK_CODEPOINTS];
        for (slot, cp) in buffer.iter_mut().zip(Codepoints::new(text)) {
            *slot = cp;
        }
        f(&mut buffer[..count])
    } else {
        let mut buffer: Vec<u32> = Codepoints::new(text).collect();
        f(&mut buffer)
    }
}

/// The shaping of version 4: a run of one direction placed with the pen.
fn shape_run(
    lookup: &mut dyn Lookup,
    run: Run<'_>,
    spacing: Spacing,
    line_height: u16,
    bitmaps: bool,
    f: &mut dyn FnMut(&GlyphPos, Option<&[u8]>),
) -> Extent {
    let mut pen = Pen {
        spacing,
        bitmaps,
        line_height,
        pen: 0,
        previous: None,
        last_base_x: 0,
        last_base_advance: 0,
        extent: Extent::default(),
        f,
    };
    let scripts = Scripts::detect(run.text);
    if run.dir == Dir::Ltr && !scripts.arabic {
        if scripts.thai {
            // In clusters; other code points as they come.
            let mut rest = run.text;
            while !rest.is_empty() {
                let (cluster, after) = thai::next_glyphs(rest);
                rest = after;
                for positioned in cluster.iter() {
                    if positioned.zero_advance {
                        pen.thai_mark(lookup, positioned);
                    } else if is_combining_mark(positioned.codepoint) {
                        pen.mark(lookup, positioned.codepoint);
                    } else {
                        pen.base(lookup, positioned.codepoint, i32::from(positioned.x_offset));
                    }
                }
            }
        } else {
            for cp in Codepoints::new(run.text) {
                pen.next(lookup, cp);
            }
        }
    } else {
        with_codepoints(run.text, |cps| {
            // Joined with the forms the font has: a letter whose forms it lacks stays itself.
            let len = if scripts.arabic {
                let count = cps.len();
                let font = std::cell::RefCell::new(&mut *lookup);
                arabic::join_in_place_with(cps, count, &|cp| font.borrow_mut().glyph(cp).is_some())
            } else {
                cps.len()
            };
            let cps = &cps[..len];
            if run.dir == Dir::Ltr {
                for &cp in cps {
                    pen.next(lookup, cp);
                }
                return;
            }
            // From the end, a base letter (mirrored) with the marks after it.
            let mut end = cps.len();
            while end > 0 {
                let mut start = end - 1;
                while start > 0 && is_mark(cps[start]) {
                    start -= 1;
                }
                let (base, marks) = (cps[start], &cps[start + 1..end]);
                if is_mark(base) {
                    pen.mark(lookup, base);
                } else {
                    pen.base(lookup, bidi::mirror(base), 0);
                }
                for &mark in marks {
                    pen.mark(lookup, mark);
                }
                end = start;
            }
        });
    }
    let mut extent = pen.extent;
    extent.advance = nearest_pixel(pen.pen);
    extent
}

#[cfg(test)]
mod tests;
