//! `epdfont`: converts `.epdfont` files to version 2 and shows what a file holds.
//!
//! ```text
//! epdfont info FILE
//! epdfont convert IN OUT [--outline FONT.ttf] [--size PX|auto] [--no-kerning]
//!                        [--family NAME] [--style NAME] [--license TEXT]
//! ```
//!
//! `convert` reads a font of version 1 or 2 and writes it as version 2 with the same bitmaps.
//! Without `--outline` the advances stay whole pixels and there is no kerning, so text measures
//! as before. With the outline font the bitmaps were made from, every glyph it has gets its
//! advance in sixteenths of a pixel and the kerning of the font's `kern` feature (GPOS pair
//! adjustments, or the legacy `kern` table) as classes, at the pixel size the bitmaps were made
//! at: given, or found (`auto`, the default) as the roundest size, in steps of 1/64 px, of the
//! longest run of sizes at which the most rounded outline advances equal the whole advances of
//! the bitmaps. The kern lookups of every script are merged: a face has one kerning. The
//! license (name 4) is the outline font's copyright with its license description and URL, or
//! `--license`.

use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;

use paperust_fonts::{EpdFont, FontBuilder, KerningClasses, names};
use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
use ttf_parser::{Face, GlyphId, Tag};

const USAGE: &str = "usage:
  epdfont info FILE
  epdfont convert IN OUT [--outline FONT.ttf] [--size PX|auto] [--no-kerning] [--family NAME] [--style NAME] [--license TEXT]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("info") if args.len() == 2 => info(&args[1]),
        Some("convert") if args.len() >= 3 => convert(&args[1], &args[2], &args[3..]),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("epdfont: {message}");
            ExitCode::FAILURE
        }
    }
}

fn read_font(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("{path}: {error}"))
}

fn info(path: &str) -> Result<(), String> {
    let bytes = read_font(path)?;
    let font = EpdFont::parse(&bytes).map_err(|error| format!("{path}: {error}"))?;
    println!("version {}, {} bytes", font.version(), bytes.len());
    println!("{} bits per pixel", if font.is_two_bit() { 2 } else { 1 });
    println!("line height {}, ascender {}, descender {}", font.advance_y(), font.ascender(), font.descender());
    let map = font.char_map();
    let fine = (0..font.glyph_count() as u32)
        .filter_map(|id| font.glyph_by_id(id))
        .filter(|glyph| glyph.advance != u16::from(glyph.advance_x) * 16)
        .count();
    println!("{} glyphs, {} code points, {fine} advances not whole pixels", font.glyph_count(), map.len());
    match font.kerning_classes() {
        Some(kerning) => println!(
            "kerning: {} left and {} right classes, {} pairs not 0",
            kerning.left_classes,
            kerning.right_classes,
            kerning.cells.iter().filter(|cell| **cell != 0).count()
        ),
        None => println!("no kerning"),
    }
    for id in 1..=names::CONVERTER {
        if let Some(name) = font.name(id) {
            println!("name {id}: {name}");
        }
    }
    Ok(())
}

struct Options {
    outline: Option<String>,
    size: Option<f64>,
    kerning: bool,
    family: Option<String>,
    style: Option<String>,
    license: Option<String>,
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut options = Options { outline: None, size: None, kerning: true, family: None, style: None, license: None };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().cloned().ok_or_else(|| format!("{arg} needs a value\n{USAGE}"));
        match arg.as_str() {
            "--outline" => options.outline = Some(value()?),
            "--size" => {
                let size = value()?;
                options.size = match size.as_str() {
                    "auto" => None,
                    size => Some(size.parse().ok().filter(|size| (1.0..=255.0).contains(size)).ok_or("bad --size")?),
                }
            }
            "--no-kerning" => options.kerning = false,
            "--family" => options.family = Some(value()?),
            "--style" => options.style = Some(value()?),
            "--license" => options.license = Some(value()?),
            other => return Err(format!("unknown option {other}\n{USAGE}")),
        }
    }
    Ok(options)
}

fn convert(input: &str, output: &str, args: &[String]) -> Result<(), String> {
    let options = options(args)?;
    let bytes = read_font(input)?;
    let font = EpdFont::parse(&bytes).map_err(|error| format!("{input}: {error}"))?;
    let mut builder = FontBuilder::from_font(&font).ok_or_else(|| format!("{input}: a glyph cannot be read"))?;
    let mut names: BTreeMap<u16, String> = builder.names.iter().cloned().collect();
    if let Some(path) = &options.outline {
        let data = std::fs::read(path).map_err(|error| format!("{path}: {error}"))?;
        let face = Face::parse(&data, 0).map_err(|error| format!("{path}: {error}"))?;
        let report = apply_outline(&mut builder, &face, options.size, options.kerning)?;
        eprintln!("{report}");
        let file = std::path::Path::new(path).file_name().map_or(path.clone(), |name| name.to_string_lossy().into());
        let version = face_name(&face, ttf_parser::name_id::VERSION).unwrap_or_default();
        names.insert(names::SOURCE, format!("{file} {version} at {:.3} px", report.size).replace("  ", " "));
        for (id, name_id) in [
            (names::FAMILY, ttf_parser::name_id::FAMILY),
            (names::STYLE, ttf_parser::name_id::SUBFAMILY),
        ] {
            if let Some(name) = face_name(&face, name_id) {
                names.insert(id, name);
            }
        }
        // The copyright, the license and where it is, as the license asks to keep them.
        let license = [
            ttf_parser::name_id::COPYRIGHT_NOTICE,
            ttf_parser::name_id::LICENSE,
            ttf_parser::name_id::LICENSE_URL,
        ]
        .into_iter()
        .filter_map(|name_id| face_name(&face, name_id))
        .collect::<Vec<_>>();
        if !license.is_empty() {
            names.insert(names::LICENSE, license.join("\n"));
        }
    }
    if let Some(family) = options.family {
        names.insert(names::FAMILY, family);
    }
    if let Some(style) = options.style {
        names.insert(names::STYLE, style);
    }
    if let Some(license) = options.license {
        names.insert(names::LICENSE, license);
    }
    names.insert(names::CONVERTER, format!("epdfont {}", env!("CARGO_PKG_VERSION")));
    builder.names = names.into_iter().collect();
    let out = builder.to_bytes().map_err(|error| format!("{output}: {error}"))?;
    // What was written reads back as the font it was made from.
    let written = EpdFont::parse(&out).map_err(|error| format!("{output}: written badly: {error}"))?;
    if written.char_map() != font.char_map() {
        return Err(format!("{output}: written badly: the code points differ"));
    }
    std::fs::write(output, &out).map_err(|error| format!("{output}: {error}"))?;
    eprintln!("{output}: version 2, {} bytes (from {} bytes)", out.len(), bytes.len());
    Ok(())
}

fn face_name(face: &Face, id: u16) -> Option<String> {
    face.names().into_iter().filter(|name| name.name_id == id).find_map(|name| name.to_string())
}

struct Report {
    size: f64,
    matched: usize,
    mapped: usize,
    kerning: Option<(u16, u16, usize)>,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "at {:.4} px: {} of {} glyphs in the outlines have the whole advance of the bitmaps",
            self.size, self.matched, self.mapped
        )?;
        match self.kerning {
            Some((left, right, pairs)) => write!(f, "; kerning {left} x {right} classes, {pairs} pairs"),
            None => write!(f, "; no kerning"),
        }
    }
}

/// The glyphs of the outlines for the glyphs of the font: `(index in builder.glyphs, outline
/// glyph)`, the first code point of each glyph that the outlines have.
fn outline_glyphs(builder: &FontBuilder, face: &Face) -> Vec<(usize, GlyphId)> {
    let mut seen = BTreeSet::new();
    builder
        .char_map
        .iter()
        .filter(|(_, glyph)| seen.insert(*glyph))
        .filter_map(|(cp, glyph)| {
            let outline = char::from_u32(*cp).and_then(|ch| face.glyph_index(ch))?;
            Some((*glyph as usize, outline))
        })
        .collect()
}

/// The pixel size at which the most outline advances round to the whole advances: in the
/// longest run of sizes, in steps of 1/64 px, that match the most, the roundest.
fn fit_size(builder: &FontBuilder, face: &Face, glyphs: &[(usize, GlyphId)]) -> f64 {
    let units = f64::from(face.units_per_em());
    let matches = |size: f64| {
        glyphs
            .iter()
            .filter(|(index, outline)| {
                let advance = f64::from(face.glyph_hor_advance(*outline).unwrap_or(0));
                (advance * size / units).round() == f64::from(builder.glyphs[*index].advance_x)
            })
            .count()
    };
    let sizes: Vec<(f64, usize)> =
        (4 * 64..=128 * 64).map(|step| step as f64 / 64.0).map(|s| (s, matches(s))).collect();
    let best = sizes.iter().map(|(_, count)| *count).max().unwrap_or(0);
    let (mut run, mut longest) = ((0, 0), (0, 0));
    for (index, (_, count)) in sizes.iter().enumerate() {
        if *count == best {
            run = if run.1 == index && index > 0 { (run.0, index + 1) } else { (index, index + 1) };
            if run.1 - run.0 > longest.1 - longest.0 {
                longest = run;
            }
        }
    }
    // The roundest size of the run, nearest its middle: a whole pixel, else a half, ...
    let middle = (sizes[longest.0].0 + sizes[longest.1 - 1].0) / 2.0;
    let roundness = |size: f64| (0..=6).find(|bits| (size * f64::from(1 << bits)).fract() == 0.0).unwrap_or(7);
    sizes[longest.0..longest.1]
        .iter()
        .map(|(size, _)| *size)
        .min_by(|a, b| (roundness(*a), (a - middle).abs()).partial_cmp(&(roundness(*b), (b - middle).abs())).unwrap())
        .unwrap_or(middle)
}

fn apply_outline(builder: &mut FontBuilder, face: &Face, size: Option<f64>, kerning: bool) -> Result<Report, String> {
    let glyphs = outline_glyphs(builder, face);
    let size = size.unwrap_or_else(|| fit_size(builder, face, &glyphs));
    let units = f64::from(face.units_per_em());
    let sixteenths = |value: f64| (value * size * 16.0 / units).round();
    let mut matched = 0;
    for (index, outline) in &glyphs {
        let advance = f64::from(face.glyph_hor_advance(*outline).unwrap_or(0));
        let glyph = &mut builder.glyphs[*index];
        glyph.advance = sixteenths(advance).clamp(0.0, f64::from(u16::MAX)) as u16;
        matched += usize::from((advance * size / units).round() == f64::from(glyph.advance_x));
    }
    for glyph in &mut builder.glyphs {
        (glyph.kern_left, glyph.kern_right) = (0, 0);
    }
    builder.kerning = None;
    let mut report = Report { size, matched, mapped: glyphs.len(), kerning: None };
    if !kerning {
        return Ok(report);
    }
    let lookups = kern_lookups(face);
    let n = glyphs.len();
    let mut matrix = vec![0i16; n * n];
    for (row, (_, left)) in glyphs.iter().enumerate() {
        for (column, (_, right)) in glyphs.iter().enumerate() {
            let value = pair_kerning(face, &lookups, *left, *right);
            if value != 0 {
                matrix[row * n + column] = sixteenths(f64::from(value)).clamp(-32768.0, 32767.0) as i16;
            }
        }
    }
    let Some(classes) = classes(&matrix, n)? else { return Ok(report) };
    for (position, (index, _)) in glyphs.iter().enumerate() {
        let glyph = &mut builder.glyphs[*index];
        (glyph.kern_left, glyph.kern_right) = (classes.left[position], classes.right[position]);
    }
    report.kerning = Some((classes.matrix.left_classes, classes.matrix.right_classes, classes.pairs));
    builder.kerning = Some(classes.matrix);
    Ok(report)
}

/// The lookups of the `kern` feature of every script and language system, merged (each once,
/// in order): a face of this format has one kerning for all scripts, so a font that kerns a
/// pair differently per script gets the sum of its lookups that apply.
fn kern_lookups(face: &Face) -> Vec<u16> {
    let Some(gpos) = face.tables().gpos else { return Vec::new() };
    let mut lookups = BTreeSet::new();
    for index in 0..gpos.features.len() {
        if let Some(feature) = gpos.features.get(index).filter(|feature| feature.tag == Tag::from_bytes(b"kern")) {
            lookups.extend(feature.lookup_indices);
        }
    }
    lookups.into_iter().collect()
}

/// The kerning of a pair in font units: the first pair adjustment of each `kern` lookup that
/// applies, summed; without GPOS kerning, the legacy `kern` table.
fn pair_kerning(face: &Face, lookups: &[u16], left: GlyphId, right: GlyphId) -> i32 {
    if let Some(gpos) = face.tables().gpos.filter(|_| !lookups.is_empty()) {
        let mut total = 0;
        for lookup in lookups.iter().filter_map(|index| gpos.lookups.get(*index)) {
            for subtable in lookup.subtables.into_iter::<PositioningSubtable>() {
                let PositioningSubtable::Pair(pair) = subtable else { continue };
                let value = match pair {
                    PairAdjustment::Format1 { coverage, sets } => coverage
                        .get(left)
                        .and_then(|index| sets.get(index))
                        .and_then(|set| set.get(right))
                        .map(|(first, _)| first.x_advance),
                    PairAdjustment::Format2 { coverage, classes, matrix } => coverage
                        .contains(left)
                        .then(|| matrix.get((classes.0.get(left), classes.1.get(right))))
                        .flatten()
                        .map(|(first, _)| first.x_advance),
                };
                if let Some(value) = value {
                    total += i32::from(value);
                    break;
                }
            }
        }
        return total;
    }
    let Some(kern) = face.tables().kern else { return 0 };
    kern.subtables
        .into_iter()
        .filter(|subtable| subtable.horizontal && !subtable.variable)
        .filter_map(|subtable| subtable.glyphs_kerning(left, right))
        .map(i32::from)
        .sum()
}

struct Classes {
    left: Vec<u8>,
    right: Vec<u8>,
    matrix: KerningClasses,
    pairs: usize,
}

/// Left classes are the distinct rows of the pair matrix, right classes its distinct columns;
/// a row or column of zeros is class 0. `None` without pairs; an error past 255 classes.
fn classes(matrix: &[i16], n: usize) -> Result<Option<Classes>, String> {
    fn assign(lines: Vec<Vec<i16>>) -> Result<(Vec<u8>, Vec<Vec<i16>>), String> {
        let mut distinct: Vec<Vec<i16>> = Vec::new();
        let mut index: BTreeMap<Vec<i16>, u8> = BTreeMap::new();
        let mut classes = Vec::with_capacity(lines.len());
        for line in lines {
            if line.iter().all(|cell| *cell == 0) {
                classes.push(0);
                continue;
            }
            let class = match index.get(&line) {
                Some(class) => *class,
                None => {
                    let class = u8::try_from(distinct.len() + 1)
                        .map_err(|_| "more than 255 kerning classes; convert with --no-kerning".to_string())?;
                    index.insert(line.clone(), class);
                    distinct.push(line);
                    class
                }
            };
            classes.push(class);
        }
        Ok((classes, distinct))
    }
    let rows = (0..n).map(|row| matrix[row * n..(row + 1) * n].to_vec()).collect();
    let columns = (0..n).map(|column| (0..n).map(|row| matrix[row * n + column]).collect()).collect();
    let (left, left_rows) = assign(rows)?;
    let (right, _) = assign(columns)?;
    if left_rows.is_empty() {
        return Ok(None);
    }
    let right_classes = right.iter().copied().max().unwrap_or(0);
    // A column of each right class.
    let mut column_of = vec![0; usize::from(right_classes)];
    for (column, class) in right.iter().enumerate() {
        if *class > 0 {
            column_of[usize::from(*class) - 1] = column;
        }
    }
    let cells: Vec<i16> =
        left_rows.iter().flat_map(|row| column_of.iter().map(|column| row[*column]).collect::<Vec<_>>()).collect();
    let pairs = matrix.iter().filter(|cell| **cell != 0).count();
    Ok(Some(Classes {
        left,
        right,
        matrix: KerningClasses { left_classes: left_rows.len() as u16, right_classes: u16::from(right_classes), cells },
        pairs,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_reproduce_every_pair() {
        // 4 glyphs: rows 0 and 2 alike, row 3 zero; columns 1 and 3 alike.
        let matrix = [-3, 5, 0, 5, 0, 0, 0, 0, -3, 5, 0, 5, 0, 1, 7, 1];
        let classes = classes(&matrix, 4).unwrap().unwrap();
        assert_eq!(classes.left, [1, 0, 1, 2]);
        assert_eq!(classes.right, [1, 2, 3, 2]);
        let kerning = &classes.matrix;
        assert_eq!((kerning.left_classes, kerning.right_classes, classes.pairs), (2, 3, 9));
        for row in 0..4 {
            for column in 0..4 {
                let (left, right) = (classes.left[row], classes.right[column]);
                let value = if left == 0 || right == 0 {
                    0
                } else {
                    kerning.cells[usize::from(left - 1) * usize::from(kerning.right_classes) + usize::from(right - 1)]
                };
                assert_eq!(value, matrix[row * 4 + column], "pair {row} {column}");
            }
        }
        assert!(super::classes(&[0; 9], 3).unwrap().is_none());
    }
}
