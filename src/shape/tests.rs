use paperust_text::arabic;

use super::*;
use crate::write::{FontBuilder, GlyphData, KerningClasses};

/// The code points of the test font: ASCII, a combining acute, Hebrew letters and the point
/// qamats, Arabic letters, the fatha, their forms and the Lam-Alef ligatures (`forms`), Thai
/// letters and marks, and the no-break space left out (a missing space).
fn code_points(forms: bool) -> Vec<u32> {
    let mut cps: Vec<u32> = (0x20..0x7F).collect();
    cps.push(0x301);
    cps.extend(0x5B8..=0x5B8);
    cps.extend(0x5D0..=0x5EA);
    cps.extend([0x627, 0x628, 0x644, 0x645, 0x64E]);
    cps.extend([0xE01, 0xE04, 0xE32, 0xE34, 0xE48]);
    if forms {
        cps.extend(0xFE8D..=0xFE92);
        cps.extend(0xFEDD..=0xFEE4);
        cps.extend([0xFEFB, 0xFEFC]);
    }
    cps
}

/// A one-bit font of those code points, each glyph of its own width and fractional advance,
/// marks of no advance, kerning between `A` and `V`, `T` and `.`.
fn font_bytes() -> Vec<u8> {
    font_bytes_of(code_points(true))
}

fn font_bytes_of(cps: Vec<u32>) -> Vec<u8> {
    let glyphs = cps
        .iter()
        .enumerate()
        .map(|(index, &cp)| {
            let mark = matches!(cp, 0x301 | 0x5B8 | 0x64E) || (0xE34..=0xE4E).contains(&cp);
            let advance = if mark { 0 } else { 96 + (index as u16 * 7) % 80 };
            let width = if mark { 3 } else { 3 + (index % 6) as u8 };
            let (kern_left, kern_right) = match cp {
                0x41 => (1, 1),
                0x56 => (2, 2),
                0x54 => (3, 0),
                0x2E => (0, 3),
                _ => (0, 0),
            };
            GlyphData {
                width,
                height: 4,
                advance_x: ((advance + 8) / 16) as u8,
                advance,
                left: if mark { -3 } else { (index % 3) as i16 - 1 },
                top: if mark { 9 } else { 6 },
                kern_left,
                kern_right,
                bitmap: vec![0xA5; usize::from(width) * 4 / 8 + 1],
            }
        })
        .collect();
    FontBuilder {
        two_bit: false,
        line_height: 26,
        ascender: 20,
        descender: -6,
        glyphs,
        char_map: cps.iter().enumerate().map(|(index, &cp)| (cp, index as u32)).collect(),
        // Rows: A, V, T; columns: A, V, `.`.
        kerning: Some(KerningClasses {
            left_classes: 3,
            right_classes: 3,
            cells: vec![0, -20, 0, -24, 0, 0, 0, 0, -30],
        }),
        names: Vec::new(),
    }
    .to_bytes()
    .unwrap()
}

fn placed(shaper: &TextShaper, font: &EpdFont, run: Run) -> (Vec<(u32, i32, i32)>, Extent) {
    let mut glyphs = Vec::new();
    let extent = shaper.shape(run, font, true, &mut |position, bitmap| {
        assert!(bitmap.is_some());
        glyphs.push((position.cp, position.x, position.y));
    });
    (glyphs, extent)
}

const SPACINGS: [Spacing; 3] =
    [Spacing::WHOLE, Spacing { fractional: true, kerning: false }, Spacing { fractional: true, kerning: true }];

const TEXTS: [&str; 10] =
    ["AVATAR", "T.", "e\u{301}x", "\u{301}a", "a\u{a0}b\u{2003}c", "z\u{4E00}", "בלא", "بلا", "กี่", ""];

/// The shaping of version 3 measures as the font did before the shaper.
#[test]
fn version_3_measures_as_before() {
    let bytes = font_bytes();
    let font = EpdFont::parse(&bytes).unwrap();
    for spacing in SPACINGS {
        let shaper = TextShaper::version_3(spacing);
        for text in TEXTS {
            assert_eq!(
                shaper.width(Run::ltr(text.as_bytes()), &font),
                font.render_width_spaced(text.as_bytes(), spacing)
            );
        }
    }
}

/// The shaping of version 3 puts the glyphs where `place` and the whole-pixel drawing did.
#[test]
fn version_3_places_as_before() {
    let bytes = font_bytes();
    let font = EpdFont::parse(&bytes).unwrap();
    let fine = Spacing { fractional: true, kerning: true };
    for text in ["AVATAR", "T.", "e\u{301}x", "a\u{a0}b\u{2003}c"] {
        let mut expected = Vec::new();
        font.place(text.as_bytes(), fine, false, &mut |placed, _| {
            expected.push((placed.cp, placed.x, if placed.mark { -1 } else { 0 }));
        });
        assert_eq!(placed(&TextShaper::version_3(fine), &font, Run::ltr(text.as_bytes())).0, expected, "{text}");
    }
    // Whole advances: the pen in whole pixels, a mark centred over its base.
    let (glyphs, extent) = placed(&TextShaper::VERSION_3, &font, Run::ltr("e\u{301}x".as_bytes()));
    let advance = |cp: u32| i32::from(font.glyph(cp).unwrap().advance_x);
    let e = advance(u32::from('e'));
    assert_eq!(glyphs, [(0x65, 0, 0), (0x301, e / 2 - 1, -1), (0x78, e, 0)]);
    assert_eq!(extent.advance, e + advance(u32::from('x')));
    // Arabic in its own visual order.
    let (glyphs, _) = placed(&TextShaper::VERSION_3, &font, Run::ltr("بلا".as_bytes()));
    let cps: Vec<u32> = glyphs.iter().map(|glyph| glyph.0).collect();
    assert_eq!(cps, arabic::shape_text("بلا".as_bytes()));
}

/// With whole advances, a left-to-right run of version 4 is placed as version 3 placed it.
#[test]
fn runs_place_latin_as_version_3() {
    let bytes = font_bytes();
    let font = EpdFont::parse(&bytes).unwrap();
    for spacing in SPACINGS {
        let (v3, v4) = (TextShaper::version_3(spacing), TextShaper { runs: true, ..TextShaper::version_3(spacing) });
        for text in ["AVATAR", "T.", "e\u{301}x", "a\u{a0}b\u{2003}c", "z\u{4E00}", "กี่"] {
            let run = Run::ltr(text.as_bytes());
            assert_eq!(placed(&v4, &font, run), placed(&v3, &font, run), "{text} {spacing:?}");
        }
    }
}

/// A run measures what it places: its advance, or its ink.
#[test]
fn runs_measure_what_they_place() {
    let bytes = font_bytes();
    let font = EpdFont::parse(&bytes).unwrap();
    for spacing in SPACINGS {
        for advance_widths in [false, true] {
            let shaper = TextShaper { spacing, runs: true, advance_widths };
            for text in TEXTS {
                for dir in [Dir::Ltr, Dir::Rtl] {
                    let run = Run::new(text.as_bytes(), dir);
                    let (glyphs, extent) = placed(&shaper, &font, run);
                    let ink_left =
                        glyphs.iter().map(|glyph| glyph.1 + font.glyph(glyph.0).map_or(0, |g| i32::from(g.left)));
                    assert!(ink_left.clone().all(|left| left >= extent.left), "{text}");
                    let shaped = Scripts::detect(text.as_bytes());
                    let expected = if advance_widths || shaped.arabic || shaped.thai {
                        extent.advance
                    } else {
                        extent.right - extent.left
                    };
                    assert_eq!(shaper.width(run, &font), expected, "{text}");
                }
            }
        }
    }
    let fine = TextShaper { spacing: Spacing::FINE, runs: true, advance_widths: true };
    let width = |text: &str| fine.width(Run::ltr(text.as_bytes()), &font);
    // Kerning: `AV` is closer than `A` and `V` apart.
    let advance = |cp: char| i32::from(font.glyph(u32::from(cp)).unwrap().advance);
    assert_eq!(width("AV"), nearest_pixel(advance('A') + advance('V') - 20));
}

/// A right-to-left run is drawn from its end, its brackets mirrored, a letter with the marks
/// after it.
#[test]
fn right_to_left_runs_are_drawn_from_their_end() {
    let bytes = font_bytes();
    let font = EpdFont::parse(&bytes).unwrap();
    let shaper = TextShaper { spacing: Spacing::WHOLE, runs: true, advance_widths: true };
    let cps = |text: &str, dir| -> Vec<u32> {
        placed(&shaper, &font, Run::new(text.as_bytes(), dir)).0.iter().map(|glyph| glyph.0).collect()
    };
    assert_eq!(cps("(אב)", Dir::Rtl), [0x28, 0x5D1, 0x5D0, 0x29]);
    assert_eq!(cps("(אב)", Dir::Ltr), [0x28, 0x5D0, 0x5D1, 0x29]);
    assert_eq!(cps("ab\u{301}c", Dir::Rtl), [0x63, 0x62, 0x301, 0x61]);
    // Arabic: the joining forms of `shape_text`, in its order; a haraka after its letter.
    for word in ["بلا", "لا", "مب", "ببب"] {
        let forms = arabic::shape_text(word.as_bytes());
        assert_eq!(cps(word, Dir::Rtl), forms, "{word}");
    }
    assert_eq!(cps("بَا", Dir::Rtl), [0xFE8E, 0xFE91, 0x64E]);
    // The mark is centred over its letter, which comes before it.
    let (glyphs, _) = placed(&shaper, &font, Run::new("ab\u{301}".as_bytes(), Dir::Rtl));
    let b = i32::from(font.glyph(u32::from('b')).unwrap().advance_x);
    assert_eq!(glyphs[1], (0x301, b / 2 - 1, -1));
    // A run longer than the stack buffer places the same.
    let long = "אבגדהוזחטיכלמנסעפצקרשת".repeat(5);
    let (glyphs, extent) = placed(&shaper, &font, Run::new(long.as_bytes(), Dir::Rtl));
    assert_eq!(glyphs.len(), long.chars().count());
    assert_eq!(glyphs[0].0, 0x5EA);
    assert_eq!(extent.advance, shaper.width(Run::new(long.as_bytes(), Dir::Ltr), &font));
}

/// Hebrew points and Arabic harakat are marks: no advance, centred over the letter before them
/// in the text (drawn after it), measured as drawn, and the kerning goes on across them.
#[test]
fn points_and_harakat_are_marks_over_their_letter() {
    let bytes = font_bytes();
    let font = EpdFont::parse(&bytes).unwrap();
    for spacing in SPACINGS {
        let shaper = TextShaper { spacing, runs: true, advance_widths: true };
        for (text, bare) in [("א\u{5B8}ב", "אב"), ("ب\u{64E}ب", "بب")] {
            let run = Run::new(text.as_bytes(), Dir::Rtl);
            let (glyphs, extent) = placed(&shaper, &font, run);
            assert_eq!(extent.advance, shaper.width(run, &font), "{text}");
            assert_eq!(extent.advance, shaper.width(Run::new(bare.as_bytes(), Dir::Rtl), &font), "{text}");
            // From the end: the second letter, then the first with its mark over it.
            let mark = glyphs.iter().position(|glyph| matches!(glyph.0, 0x5B8 | 0x64E)).unwrap();
            assert_eq!(mark, 2, "{text}: {glyphs:?}");
            let (base, point) = (glyphs[1], glyphs[2]);
            let base_advance = i32::from(font.glyph(base.0).unwrap().advance_x);
            let point_width = i32::from(font.glyph(point.0).unwrap().width);
            assert_eq!(point.1, base.1 + base_advance / 2 - point_width / 2, "{text}");
            assert_eq!(point.2, -1);
        }
        // A point between two letters that kern keeps their kerning.
        let shaper = TextShaper { spacing, runs: true, advance_widths: true };
        assert_eq!(
            shaper.width(Run::ltr("A\u{5B8}V".as_bytes()), &font),
            shaper.width(Run::ltr(b"AV"), &font),
            "{spacing:?}"
        );
    }
}

/// A font without the presentation forms draws the Arabic letters themselves, unjoined.
#[test]
fn a_font_without_presentation_forms_draws_the_letters() {
    let bytes = font_bytes_of(code_points(false));
    let font = EpdFont::parse(&bytes).unwrap();
    let shaper = TextShaper { spacing: Spacing::FINE, runs: true, advance_widths: true };
    let run = Run::new("بلا".as_bytes(), Dir::Rtl);
    let (glyphs, extent) = placed(&shaper, &font, run);
    let cps: Vec<u32> = glyphs.iter().map(|glyph| glyph.0).collect();
    assert_eq!(cps, [0x627, 0x644, 0x628]);
    assert_eq!(extent.advance, shaper.width(run, &font));
}
