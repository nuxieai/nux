//! Every drawing a `symbol` may name reads into shapes through the path a
//! `symbol` takes ([`primer_compile::Drawing::read`]).

use nux_cli::SYMBOL_SETS;
use primer_compile::words::{SYMBOL_BARE_SET, SYMBOL_NAMES};
use primer_folder::drawing_of_line;

/// The largest of one count over a set's drawings, and the drawing.
#[derive(Default)]
struct Largest {
    count: usize,
    name: String,
}

impl Largest {
    fn take(&mut self, count: usize, name: &str) {
        if count > self.count {
            self.count = count;
            self.name = name.to_owned();
        }
    }
}

/// Every one of the 44,270 drawings of the six sets reads, each line of
/// each set's file through the path a `symbol` takes. The report prints,
/// by set, each name that does not read and why, and the largest
/// drawing by shapes, by contours, by vertices, by clip contours and by
/// pieces (shapes, their paints and their contours, clip contours among
/// them), with the paints that are left to the current color and those
/// that are not. It is printed whether or not the test fails, and is the
/// failure's message when one does not read.
///
/// Oracle: N8a's count of the files' lines, 44,308, less the 38 Solar
/// drawings the script leaves out (UNIV-7305); what reads is the reader's
/// own answer, which this test only gathers.
#[test]
fn every_drawing_a_symbol_may_name_reads() {
    let mut report = String::new();
    let (mut lines, mut failed) = (0usize, 0usize);
    for (set, file) in SYMBOL_SETS {
        let (mut shapes, mut contours, mut vertices, mut clips, mut pieces) =
            (Largest::default(), Largest::default(), Largest::default(), Largest::default(), Largest::default());
        let (mut current, mut drawn_colors, mut gradients) = (0usize, 0usize, 0usize);
        let mut failures = Vec::new();
        let mut count = 0usize;
        for line in file.lines() {
            count += 1;
            let drawing = match drawing_of_line(set, line) {
                Ok(drawing) => drawing,
                Err(wrong) => {
                    failures.push(wrong);
                    continue;
                }
            };
            let icon = match drawing.read() {
                Ok(icon) => icon,
                Err(why) => {
                    failures.push(format!("{}: {why}", drawing.name));
                    continue;
                }
            };
            let shape_count = icon.shapes.len();
            let contour_count: usize = icon.shapes.iter().map(|shape| shape.contours.len() + shape.stroke_contours.as_ref().map_or(0, Vec::len)).sum();
            let vertex_count: usize = icon
                .shapes
                .iter()
                .flat_map(|shape| shape.contours.iter().chain(shape.stroke_contours.iter().flatten()).chain(shape.clips.iter().flat_map(|clip| clip.contours.iter())))
                .map(|contour| contour.vertices.len())
                .sum();
            let clip_count: usize = icon.shapes.iter().flat_map(|shape| shape.clips.iter()).map(|clip| clip.contours.len()).sum();
            let paint_count: usize = icon.shapes.iter().map(|shape| usize::from(shape.fill.is_some()) + usize::from(shape.stroke.is_some())).sum();
            for shape in &icon.shapes {
                for marked in [shape.fill.map(|paint| paint.current_color), shape.stroke.map(|stroke| stroke.current_color)].into_iter().flatten() {
                    if marked {
                        current += 1;
                    } else {
                        drawn_colors += 1;
                    }
                }
                gradients += usize::from(shape.fill_gradient.is_some()) + usize::from(shape.stroke_gradient.is_some());
            }
            shapes.take(shape_count, drawing.name);
            contours.take(contour_count, drawing.name);
            vertices.take(vertex_count, drawing.name);
            clips.take(clip_count, drawing.name);
            pieces.take(shape_count + paint_count + contour_count + clip_count, drawing.name);
        }
        lines += count;
        failed += failures.len();
        report.push_str(&format!(
            "{set}: {count} drawings, {} do not read; largest by shapes {} ({}), by contours {} ({}), by vertices {} ({}), by clip contours {} ({}), by pieces {} ({}); paints left to the current color {current}, paints in a color of their own {drawn_colors}, gradients {gradients}\n",
            failures.len(),
            shapes.count,
            shapes.name,
            contours.count,
            contours.name,
            vertices.count,
            vertices.name,
            clips.count,
            clips.name,
            pieces.count,
            pieces.name,
        ));
        for failure in &failures {
            report.push_str(&format!("  {set}:{failure}\n"));
        }
    }
    report.push_str(&format!("{lines} drawings in all, {failed} do not read\n"));
    println!("{report}");
    assert_eq!(lines, 44_270, "{report}");
    assert_eq!(failed, 0, "{report}");
}

/// The digest a host keeps the sets' files under is the digest of the
/// files these sets give, so a server reads the sets `nux check` reads.
/// Oracle: SHA-256 of the files themselves ([`primer_folder::files_sha256`],
/// held to `hashlib` in `primer-folder`'s tests).
#[test]
fn the_sets_are_kept_under_the_digest_of_their_files() {
    let files = nux_cli::symbol_files();
    assert_eq!(files.len(), 169, "each set whole, and a file for each first character");
    assert_eq!(primer_folder::files_sha256(&files), primer_folder::SYMBOL_FILES_SHA256, "set primer_folder::SYMBOL_FILES_SHA256 to the sets' digest");
}

/// Every bare name of the language draws an icon `lucide.tsv` holds, and
/// the tool embeds a file for each set the compiler knows, by the same
/// names. Oracle: the language's table of bare names and the Lucide names it
/// gives (`words::SYMBOL_NAMES`), held against the file's own lines.
#[test]
fn every_bare_name_draws_an_icon_the_lucide_file_holds() {
    let sets: Vec<&str> = SYMBOL_SETS.iter().map(|(set, _)| *set).collect();
    assert_eq!(sets, primer_compile::words::SYMBOL_SETS, "the tool's sets are the compiler's");
    let (_, lucide) = SYMBOL_SETS.iter().find(|(set, _)| *set == SYMBOL_BARE_SET).expect("the tool embeds the bare names' set");
    let names: std::collections::BTreeSet<&str> = lucide.lines().filter_map(|line| line.split('\t').next()).collect();
    let missing: Vec<String> = SYMBOL_NAMES.iter().filter(|(_, drawn)| !names.contains(drawn)).map(|(bare, drawn)| format!("{bare}: lucide:{drawn}")).collect();
    assert_eq!(SYMBOL_NAMES.len(), 69, "the language has 69 bare names");
    assert!(missing.is_empty(), "bare names whose Lucide icon the file does not hold:\n{}", missing.join("\n"));
}
