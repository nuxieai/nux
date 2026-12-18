//! Refusal checks for the `styles` family.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod support;

#[allow(unused_imports)]
use primer_compile::checked::{FaceDecl, ImageFit, Picture, ViewNode};
#[allow(unused_imports)]
use primer_compile::refusals::{self, Refusal};
#[allow(unused_imports)]
use primer_compile::syntax::{Pos, Span};
#[allow(unused_imports)]
use primer_compile::{Asset, AssetKind, Drawing, Header, check, check_in, emit};
#[allow(unused_imports)]
use support::refusals::*;
/// Every value of the look but a number and a hex color is written in
/// quotes. Written bare, in a theme, a style or on a tag, each is refused
/// where it is written, once, with an edit: a word, a token, a percent, a
/// length in `rem`, `env()`, `calc()` and `light-dark()` with the edit
/// that quotes it (`value.unquoted`), and a weight's word with the edit
/// to its number (`style.value`). With every edit in place the program is
/// the one written by hand in its forms, and compiles. A number and a hex
/// color written bare are taken.
///
/// Oracle: the program in its forms, written by hand from the ruling
/// that a look's value is written in quotes, as in CSS, but for a number
/// and a hex color (UNIV-7611).
#[test]
fn a_look_value_written_bare_is_refused_with_the_edit_to_its_form() {
    let page = |values: [&str; 12]| {
        let [ink, color, justify, width, height, background, border, top, size, weight, text_color, align] = values;
        format!(
            "theme\n  edge = #232c30\n  ink = {ink}\n\nstyle Bar\n  color={color} justify-content={justify}\n\n{BASE}  view\n    column class=Bar width={width} height={height} background-color={background} border-width=1 border-color={border} padding-top={top} margin-top=12\n      text \"Hi\" font-size={size} font-weight={weight} color=#101010\n      text \"Inked\" color={text_color} align-self={align}\n"
        )
    };
    let bare = page([
        "light-dark(#16211d, #eef3f1)",
        "light-dark(#16211d, #eef3f1)",
        "space-between",
        "100%",
        "calc(2rem + 12)",
        "light-dark(#f6f8f7, #0d1214)",
        "edge",
        "env(safe-area-inset-top)",
        "1.5rem",
        "bold",
        "ink",
        "center",
    ]);
    let written = page([
        "\"light-dark(#16211d, #eef3f1)\"",
        "\"light-dark(#16211d, #eef3f1)\"",
        "\"space-between\"",
        "\"100%\"",
        "\"calc(2rem + 12)\"",
        "\"light-dark(#f6f8f7, #0d1214)\"",
        "\"edge\"",
        "\"env(safe-area-inset-top)\"",
        "\"1.5rem\"",
        "700",
        "\"ink\"",
        "\"center\"",
    ]);
    support::clean(&[("main.pr", written.as_str())], "main");
    let mut found = refusals_of(&[("main.pr", bare.as_str())]);
    assert_eq!(found.len(), 12, "one refusal for each value written bare: {found:#?}");
    let weight = place(&bare, "bold", 0);
    for refusal in &found {
        let want = if (refusal.at.start.line, refusal.at.start.column) == weight { "style.value" } else { "value.unquoted" };
        assert_eq!(refusal.id, want, "{refusal:#?}");
    }
    // The edits, from the last to the first, so each leaves the places of
    // those before it.
    found.sort_by_key(|refusal| std::cmp::Reverse((refusal.at.start.line, refusal.at.start.column)));
    let edited = found.iter().fold(bare.clone(), |text, refusal| {
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("an edit: {refusal:#?}"));
        support::with_edit(&text, edit)
    });
    assert_eq!(edited, written);
}

/// A number is written bare. Alone in quotes, one the property takes is
/// refused where it is written (`style.value`), with the edit to it bare,
/// `".5"` to `0.5`, and with the edit in place the program compiles; one
/// the property does not take is refused as it is written bare.
///
/// Oracle: the ruling that a number is written bare and `".5"` is
/// written `0.5` (UNIV-7611), and the reading of the number bare.
#[test]
fn a_number_in_quotes_is_refused_with_the_edit_to_it_bare() {
    for (property, value, bare) in [("gap", "\"12\"", "12"), ("flex", "\".5\"", "0.5"), ("margin-top", "\"-4\"", "-4"), ("padding", "\"24\"", "24"), ("border-width", "\"1.5\"", "1.5")] {
        for in_style in [false, true] {
            let source = looked(property, value, in_style);
            let found = refusals_of(&[("main.pr", source.as_str())]);
            let [refusal] = found.as_slice() else { panic!("{property}={value}: {found:#?}") };
            assert_eq!(refusal.id, "style.value", "{refusal:#?}");
            let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("an edit: {refusal:#?}"));
            assert_eq!(edit.text, bare, "{refusal:#?}");
            support::clean(&[("main.pr", support::with_edit(&source, edit).as_str())], "main");
        }
    }
    let ids = |outcome: Result<String, Vec<(String, String)>>| outcome.map_err(|refused| refused.into_iter().map(|(id, _)| id).collect::<Vec<_>>());
    for in_style in [false, true] {
        for (property, number) in [("width", "-5"), ("color", "5")] {
            let quoted = ids(look_outcome(property, &format!("\"{number}\""), in_style));
            assert!(quoted.is_err(), "{property}=\"{number}\": {quoted:?}");
            assert_eq!(quoted, ids(look_outcome(property, number, in_style)), "{property}, in a style: {in_style}");
        }
    }
}

/// What a style property takes, as CSS has it: the oracle of the table
/// below, written from CSS's grammar, not from the compiler's table.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    /// A size: points or a percent, at least 0 (`width`, `padding-top`).
    Size,
    /// A margin: points or a percent, below 0 too.
    Margin,
    /// Points, at least 0 (`font-size`, `border-width`).
    Points,
    /// Points, below 0 too (`letter-spacing`).
    Signed,
    /// One to four sizes.
    Sides,
    /// One to four margins.
    MarginSides,
    /// A share, at least 0, with no unit (`flex`).
    Share,
    Color,
    Word,
    /// A number from 1 to 1000, or a word (`font-weight`).
    Weight,
}

/// Every style property of the look, and what it takes.
const LOOKS: &[(&str, Look)] = &[
    ("width", Look::Size),
    ("height", Look::Size),
    ("padding", Look::Sides),
    ("padding-top", Look::Size),
    ("padding-right", Look::Size),
    ("padding-bottom", Look::Size),
    ("padding-left", Look::Size),
    ("margin", Look::MarginSides),
    ("margin-top", Look::Margin),
    ("margin-right", Look::Margin),
    ("margin-bottom", Look::Margin),
    ("margin-left", Look::Margin),
    ("gap", Look::Size),
    ("flex", Look::Share),
    ("flex-direction", Look::Word),
    ("justify-content", Look::Word),
    ("align-items", Look::Word),
    ("background-color", Look::Color),
    ("border-radius", Look::Sides),
    ("border-top-left-radius", Look::Size),
    ("border-top-right-radius", Look::Size),
    ("border-bottom-right-radius", Look::Size),
    ("border-bottom-left-radius", Look::Size),
    ("border-width", Look::Points),
    ("border-color", Look::Color),
    ("color", Look::Color),
    ("font-size", Look::Points),
    ("font-weight", Look::Weight),
    ("line-height", Look::Points),
    ("letter-spacing", Look::Signed),
    ("text-align", Look::Word),
    ("min-width", Look::Size),
    ("min-height", Look::Size),
    ("max-width", Look::Size),
    ("max-height", Look::Size),
    ("flex-grow", Look::Share),
    ("flex-shrink", Look::Share),
    ("flex-basis", Look::Size),
    ("align-self", Look::Word),
    ("aspect-ratio", Look::Share),
    ("top", Look::Margin),
    ("right", Look::Margin),
    ("bottom", Look::Margin),
    ("left", Look::Margin),
    ("visibility", Look::Word),
];

/// The forms a value of the look is written in, each bare and quoted.
const FORMS: &[&str] = &["0", "24", "-8", "2.5", "-0.4", "50%", "-10%", "1001", "1.5rem", "-1rem", "#1d1d1f", "ink", "center", "row", "bold", "middle"];

/// Each value of the look has one spelling, in a style and on a tag: a
/// number bare, and a value of any other kind in quotes; a hex color is
/// the same either way. Written in the other spelling, a value is
/// refused. Where its one spelling is taken, the other is refused once,
/// and that refusal's edit writes the program with the value in its one
/// spelling.
///
/// Oracle: the ruling that a number is written bare and every other value
/// of the look in quotes, a hex either way (UNIV-7611). The program each
/// edit is held to is written from the value, not from the compiler.
#[test]
fn a_value_has_one_spelling_and_the_other_is_refused_with_the_edit_to_it() {
    let mut wrong = Vec::new();
    for &(property, _) in LOOKS {
        for form in FORMS {
            let hex = form.starts_with('#');
            let quoted = format!("\"{form}\"");
            let (spelled, other) = if hex || form.parse::<f64>().is_ok() { (form.to_string(), quoted) } else { (quoted, form.to_string()) };
            for in_style in [true, false] {
                let place = if in_style { "in a style" } else { "on a tag" };
                let taken = look_outcome(property, &spelled, in_style);
                if hex {
                    let other = look_outcome(property, &other, in_style);
                    if taken != other {
                        wrong.push(format!("{property}={form} {place}: bare {taken:?}, quoted {other:?}"));
                    }
                    continue;
                }
                let source = looked(property, &other, in_style);
                let refusals = match check(&[("main.pr", source.as_str())], "main") {
                    Ok(_) => {
                        wrong.push(format!("{property}={other} {place}: accepted"));
                        continue;
                    }
                    Err(refused) => refused.refusals,
                };
                if taken.is_err() {
                    continue;
                }
                let edit = match refusals.as_slice() {
                    [refusal] => refusal.write.as_ref(),
                    _ => None,
                };
                let Some(edit) = edit else {
                    wrong.push(format!("{property}={other} {place}: wanted one refusal with an edit, got {refusals:#?}"));
                    continue;
                };
                let edited = support::with_edit(&source, edit);
                if edited != looked(property, &spelled, in_style) {
                    wrong.push(format!("{property}={other} {place}: the edit writes\n{edited}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} forms wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// A bare word on a tag that names nothing in reach, on a property that
/// takes a number or as a side of a choice, is read as a name when it is
/// spelled near one in reach: it is refused as a name nothing declares
/// (`name.unknown`) with the edit to the one it was meant to be. In the
/// programs here of that one mistake, the program with the edit in place
/// compiles. Near no name, it is a word the property does not take
/// (`style.value`), with no edit. The edit removes its refusal and makes
/// no wrong program, and promises no more: in `width=(tight ? "50%" :
/// spacng)` it is still offered, and with it in place the choice is read
/// as an expression whose sides are a `string` and a `number`, a second
/// mistake, refused as one.
///
/// Oracle: the ruling that restores the near-name hint of `name.unknown`
/// for these words (UNIV-7611), and the ruling that an edit offered
/// removes the refusal it is given with and never makes a wrong program,
/// not that the program then compiles (UNIV-7611, round 10); compiling
/// the programs of one mistake with the edit made. The name meant,
/// `spacing`, is one edit from `spacng` and from nothing else the
/// component declares.
#[test]
fn a_bare_word_spelled_near_a_name_in_reach_is_refused_as_that_name() {
    let program = |value: &str| format!("{BASE}  state spacing = 12\n  state tight = false\n  view\n    column gap={value}\n      text \"Hi\"\n");
    for (value, edited) in [("spacng", "spacing"), ("(tight ? 4 : spacng)", "(tight ? 4 : spacing)")] {
        let source = program(value);
        let found = refusals_of(&[("main.pr", source.as_str())]);
        let [refusal] = found.as_slice() else { panic!("gap={value}: {found:#?}") };
        assert_eq!(refusal.id, "name.unknown", "{refusal:#?}");
        assert_eq!((refusal.at.start.line, refusal.at.start.column), place(&source, "spacng", 0), "{refusal:#?}");
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("an edit: {refusal:#?}"));
        assert_eq!(edit.text, "spacing", "{refusal:#?}");
        let followed = support::with_edit(&source, edit);
        assert_eq!(followed, program(edited));
        clean(&[("main.pr", followed.as_str())]);
    }
    let source = program("roomy");
    let found = refusals_of(&[("main.pr", source.as_str())]);
    let [refusal] = found.as_slice() else { panic!("{found:#?}") };
    assert_eq!(refusal.id, "style.value", "{refusal:#?}");
    assert_eq!((refusal.at.start.line, refusal.at.start.column), place(&source, "roomy", 0), "{refusal:#?}");
    assert!(refusal.write.is_none(), "{refusal:#?}");
    // A second mistake the edit lets the checker read: the edit is still
    // offered, and with it in place the sides' two types are refused.
    let width = |value: &str| format!("{BASE}  state spacing = 12\n  state tight = false\n  view\n    column width={value}\n      text \"Hi\"\n");
    let source = width("(tight ? \"50%\" : spacng)");
    let found = refusals_of(&[("main.pr", source.as_str())]);
    let [refusal] = found.as_slice() else { panic!("{found:#?}") };
    assert_eq!(refusal.id, "name.unknown", "{refusal:#?}");
    let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("an edit: {refusal:#?}"));
    assert_eq!(edit.text, "spacing", "{refusal:#?}");
    let followed = support::with_edit(&source, edit);
    assert_eq!(followed, width("(tight ? \"50%\" : spacing)"));
    let found = refusals_of(&[("main.pr", followed.as_str())]);
    let mismatch: Vec<_> = found.iter().filter(|refusal| refusal.id == "type.mismatch").collect();
    let [mismatch] = mismatch.as_slice() else { panic!("{found:#?}") };
    assert_eq!((mismatch.at.start.line, mismatch.at.start.column), place(&followed, "spacing)", 0), "{mismatch:#?}");
    assert_eq!(mismatch.message, "the two branches give a `string` and a `number`, and an `if` gives one type", "{mismatch:#?}");
    assert_eq!(mismatch.fix, "Give both branches one type: make this `number` a `string`, or make the other a `number`.", "{mismatch:#?}");
    let others: Vec<(&str, &str)> = found.iter().filter(|refusal| refusal.id != "type.mismatch").map(|refusal| (refusal.id, refusal.message.as_str())).collect();
    assert_eq!(
        others,
        [("style.value", "`width` takes a number of points, at least 0, such as `24`, or a percent in quotes, such as `\"50%\"`, and this is a `string`")],
        "{found:#?}"
    );
}

/// A choice of values written out on a tag asks an `option<boolean>` as
/// any choice does: with `== some(true)`, whatever the sides are, numbers,
/// quoted words or a state's name. A comparison with `none` says nothing
/// of what the option holds, on either side and through `and`, so a
/// choice nested inside that reads `flag` as a condition is refused there
/// (`optional.unguarded`), once.
#[test]
fn a_choice_of_written_values_asks_an_option_with_some() {
    let program = |line: &str| format!("{BASE}  state flag: option<boolean> = none\n  state wide = 120\n  view\n    column {line}\n      text \"Hi\"\n");
    for line in [
        "width=(flag == some(true) ? 120 : 80)",
        "width=(flag == none ? 40 : (flag == some(true) ? 120 : 80))",
        "align-items=(flag != none ? (flag == some(true) ? \"center\" : \"flex-start\") : \"flex-end\")",
        "gap=(flag == some(true) ? wide : 80)",
    ] {
        clean(&[("main.pr", program(line).as_str())]);
    }
    // A comparison with `none` says nothing of what the option holds.
    for (line, needle) in [
        ("width=(flag != none ? (flag ? 120 : 80) : 40)", "flag ?"),
        ("width=(flag != none and flag ? 120 : 80)", "flag ?"),
        ("align-items=(flag == none ? \"flex-end\" : (flag ? \"center\" : \"flex-start\"))", "flag ?"),
        ("gap=(flag != none ? (flag ? wide : 80) : 40)", "flag ?"),
    ] {
        let source = program(line);
        let found = refusals_of(&[("main.pr", source.as_str())]);
        let [refusal] = found.as_slice() else { panic!("{line}: {found:#?}") };
        assert_eq!(refusal.id, "optional.unguarded", "{refusal:#?}");
        assert_eq!((refusal.at.start.line, refusal.at.start.column), place(&source, needle, 0), "{refusal:#?}");
    }
}

/// A number with a unit of CSS that means a point is that many points
/// only where a length goes. Where a property takes a number of no unit,
/// a share, a ratio or a weight, the unit makes it a word the property
/// does not take (`style.value`), in a style and on a tag. Where the
/// property takes the number bare, the edit writes it, and the program
/// with the edit in place compiles; a number the property does not take
/// bare is given no edit.
///
/// Oracle: CSS's grammar for these properties: `flex-grow` and
/// `aspect-ratio` take a `<number>`, and `font-weight` a `<number>` from
/// 1 to 1000, with no unit (CSS Flexbox 1, CSS Sizing 4, CSS Fonts 4),
/// where `width`, `padding-top` and `gap` take a `<length>`, `12px`; a
/// `flex` share is at least 0. Each edit here, in a program of that one
/// mistake, is held to compiling.
#[test]
fn a_point_unit_goes_only_where_a_length_goes() {
    // A weight on a text, the rest on the column.
    let program = |property: &str, value: &str, in_style: bool| {
        if property != "font-weight" {
            return looked(property, value, in_style);
        }
        if in_style {
            format!("style S\n  {property}={value}\n\n{BASE}  view\n    column\n      text \"Hi\" class=S\n")
        } else {
            format!("{BASE}  view\n    column\n      text \"Hi\" {property}={value}\n")
        }
    };
    for in_style in [false, true] {
        for (property, value, bare) in [
            ("flex", "\"1px\"", Some("1")),
            ("flex-grow", "\"1dp\"", Some("1")),
            ("aspect-ratio", "\"2pt\"", Some("2")),
            ("font-weight", "\"700px\"", Some("700")),
            ("font-weight", "\"1200px\"", None),
            ("flex", "\"-1px\"", None),
        ] {
            let source = program(property, value, in_style);
            let found = refusals_of(&[("main.pr", source.as_str())]);
            let [refusal] = found.as_slice() else { panic!("{property}={value}, in a style: {in_style}: {found:#?}") };
            assert_eq!(refusal.id, "style.value", "{refusal:#?}");
            assert_eq!(refusal.write.as_ref().map(|edit| edit.text.as_str()), bare, "{refusal:#?}");
            if let Some(edit) = &refusal.write {
                let followed = support::with_edit(&source, edit);
                assert_eq!(followed, program(property, bare.unwrap_or_default(), in_style));
                clean(&[("main.pr", followed.as_str())]);
            }
        }
        for (property, value, points) in [("width", "\"12px\"", "12"), ("padding-top", "\"8pt\"", "8"), ("gap", "\"6dp\"", "6")] {
            assert_eq!(look_outcome(property, value, in_style), Ok(points.to_string()), "{property}={value}, in a style: {in_style}");
        }
    }
}

/// A bare word on a property that takes a number, or as a side of a
/// choice, that names nothing in reach and that another file declares,
/// is read as that name, which the file lacks: it is refused with the
/// `use` line that brings it in (`use.missing`), and the program with
/// that line in place compiles. A word the property takes is that word,
/// whatever another file declares: `font-size=body` is the text style,
/// written bare (`value.unquoted`).
///
/// Oracle: the rule for a name a file lacks (`check/lacks.rs`): a read of
/// a name another file declares, in a file that does not bring it in, is
/// `use.missing` with the one `use` line as its edit; and the ruling that
/// a word a look property takes is read as that word first (UNIV-7611).
#[test]
fn a_bare_look_word_another_file_declares_is_refused_with_its_use() {
    let sizes = "derive spacing = 12\nderive body = 15\n";
    let program = |line: &str| format!("{BASE}  state tight = false\n  view\n    column {line}\n      text \"Hi\"\n");
    for line in ["gap=spacing", "gap=(tight ? 4 : spacing)"] {
        let source = program(line);
        let files = [("main.pr", source.as_str()), ("sizes.pr", sizes)];
        let found = refusals_of(&files);
        let [refusal] = found.as_slice() else { panic!("{line}: {found:#?}") };
        assert_eq!(refusal.id, "use.missing", "{refusal:#?}");
        assert_eq!((refusal.at.start.line, refusal.at.start.column), place(&source, "spacing", 0), "{refusal:#?}");
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("an edit: {refusal:#?}"));
        let followed = support::with_edit(&source, edit);
        clean(&[("main.pr", followed.as_str()), ("sizes.pr", sizes)]);
    }
    let source = format!("{BASE}  view\n    column\n      text \"Hi\" font-size=body\n");
    let found = refusals_of(&[("main.pr", source.as_str()), ("sizes.pr", sizes)]);
    let [refusal] = found.as_slice() else { panic!("{found:#?}") };
    assert_eq!(refusal.id, "value.unquoted", "{refusal:#?}");
    assert_eq!(refusal.write.as_ref().map(|edit| edit.text.as_str()), Some("\"body\""), "{refusal:#?}");
}

/// What is refused inside a quoted look value is placed inside the value
/// as it is written, a token's value of the `theme` and a tag's alike:
/// written with no escape, at the part refused; written with an escape
/// before that part, which reads as one character and is written as two,
/// at the whole quoted value, on its own line. Each edit offered here, in
/// a program of that one mistake, gives a program that compiles.
///
/// Oracle: the source as written: each refusal's line and columns are
/// those of the quoted value in the program's text, found by searching
/// it, and of `2em` within it where the text holds no escape.
#[test]
fn a_refusal_inside_a_quoted_look_value_is_placed_where_it_is_written() {
    // The place of `written`, the quoted value as written, in `source`:
    // its line, and its first and past-its-last columns.
    let inside = |source: &str, written: &str, refusal: &Refusal| {
        let (line, column) = place(source, written, 0);
        let end = column + u32::try_from(written.chars().count()).expect("a short value");
        refusal.at.start.line == line && refusal.at.end.line == line && refusal.at.start.column >= column && refusal.at.end.column <= end
    };
    let theme = |value: &str| format!("theme\n  ink = {value}\n\n{BASE}  view\n    column\n      text \"Hi\"\n");
    let tag = |value: &str| format!("{BASE}  view\n    column padding-top={value}\n      text \"Hi\"\n");
    let cases: [(String, &str); 3] = [
        (theme("\"light-dark(#fff,\\n#ggg)\""), "\"light-dark(#fff,\\n#ggg)\""),
        (tag("\"calc(8 +\\n2em)\""), "\"calc(8 +\\n2em)\""),
        (tag("\"calc(\\\"8\\\" + 2em)\""), "\"calc(\\\"8\\\" + 2em)\""),
    ];
    for (source, written) in &cases {
        let found = refusals_of(&[("main.pr", source.as_str())]);
        assert!(!found.is_empty());
        for refusal in &found {
            assert!(inside(source, written, refusal), "{written}: {refusal:#?}");
            if let Some(edit) = &refusal.write {
                clean(&[("main.pr", support::with_edit(source, edit).as_str())]);
            }
        }
    }
    // With no escape, the part itself.
    let source = tag("\"calc(8 + 2em)\"");
    let found = refusals_of(&[("main.pr", source.as_str())]);
    let [refusal] = found.as_slice() else { panic!("{found:#?}") };
    assert_eq!((refusal.at.start.line, refusal.at.start.column), place(&source, "2em", 0), "{refusal:#?}");
}

/// Each spelling the expression reader takes bare, or a number in
/// quotes, that its quoted form would not repeat letter for letter: a `-`
/// apart from its value, a `-` before a bracketed percent, inner spaces
/// in `calc( )`, `env( )` and `light-dark( )`, a percent in parentheses,
/// upper-case hex digits, and a number written `1.`. Each is refused
/// once, with an edit, and with the edit in place the program is the one
/// written by hand and compiles. The spellings the reader refuses before
/// the look is read, a `+` before a value, a number written `.5`, a
/// comment after the value, a unit in capitals, a field of a number and
/// a `-` before a word in a style, are refused with no edit, each with
/// its kind's general fix. The reader's edit of a part inside the quotes
/// is offered only when the whole value, with it in place, reads:
/// `width="calc(1px)"` is given `calc(1)`, and `flex`, which takes no
/// length, is given no edit and the general fix. A font's name spelled
/// near one of the Experience, quoted or bare, is given the edit to that
/// font's, and the program then compiles.
///
/// Oracle: the program written by hand in its forms, which compiles for
/// each row here; the ruling that a look's value is written in quotes
/// but for a number and a hex color, and that an edit offered removes the
/// refusal it is given with and never makes a wrong program (UNIV-7611);
/// for the rest, each kind's own general fix in the table of kinds.
#[test]
fn every_edit_of_a_look_value_gives_the_program_written_by_hand() {
    #[derive(Clone, Copy)]
    enum Put {
        Tag,
        Style,
        Choice,
        Theme,
    }
    let program = |put: Put, property: &str, value: &str| match put {
        Put::Tag => looked(property, value, false),
        Put::Style => looked(property, value, true),
        Put::Choice => format!("{BASE}  state wide = false\n  view\n    column {property}={value}\n"),
        Put::Theme => format!("theme\n  ink = {value}\n\n{BASE}  view\n    column\n      text \"Hi\"\n"),
    };
    let offered: [(Put, &str, &str, &str, &str); 13] = [
        (Put::Tag, "margin-top", "- 10%", "\"-10%\"", "value.unquoted"),
        (Put::Style, "margin-top", "- 10%", "\"-10%\"", "value.unquoted"),
        (Put::Tag, "margin-top", "-(10%)", "\"-10%\"", "value.unquoted"),
        (Put::Tag, "margin-top", "- 1rem", "\"-1rem\"", "value.unquoted"),
        (Put::Style, "margin-top", "- 1rem", "\"-1rem\"", "value.unquoted"),
        (Put::Choice, "margin-top", "(wide ? - 10% : \"5%\")", "(wide ? \"-10%\" : \"5%\")", "value.unquoted"),
        (Put::Tag, "height", "calc( 2rem + 12 )", "\"calc( 2rem + 12 )\"", "value.unquoted"),
        (Put::Tag, "padding-top", "env( safe-area-inset-top )", "\"env( safe-area-inset-top )\"", "value.unquoted"),
        (Put::Tag, "width", "(100%)", "(\"100%\")", "value.unquoted"),
        (Put::Tag, "background-color", "light-dark(#F6F8F7, #0D1214)", "\"light-dark(#F6F8F7, #0D1214)\"", "value.unquoted"),
        (Put::Theme, "", "light-dark( #16211D , #EEF3F1 )", "\"light-dark( #16211D , #EEF3F1 )\"", "value.unquoted"),
        (Put::Tag, "gap", "\"1.\"", "1", "style.value"),
        // The reader's edit of a part inside the quotes.
        (Put::Tag, "width", "\"calc(1px)\"", "\"calc(1)\"", "number.into_word"),
    ];
    for (put, property, value, by_hand, id) in offered {
        let source = program(put, property, value);
        let found = refusals_of(&[("main.pr", source.as_str())]);
        let [refusal] = found.as_slice() else { panic!("{property}={value}: {found:#?}") };
        assert_eq!(refusal.id, id, "{property}={value}: {refusal:#?}");
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("{property}={value}: an edit: {refusal:#?}"));
        let followed = support::with_edit(&source, edit);
        assert_eq!(followed, program(put, property, by_hand), "{property}={value}");
        clean(&[("main.pr", followed.as_str())]);
    }
    let withheld: [(Put, &str, &str, &str); 9] = [
        (Put::Tag, "margin-top", "+10%", "syntax.expected"),
        (Put::Tag, "margin-top", ".5rem", "syntax.expected"),
        (Put::Tag, "margin-top", "10% // a note", "comment.after_code"),
        (Put::Tag, "margin-top", "1REM", "number.into_word"),
        (Put::Tag, "width", "10PX", "number.into_word"),
        (Put::Style, "margin-top", "1.rem", "style.value"),
        (Put::Style, "background-color", "-ink", "style.value"),
        (Put::Style, "align-items", "-center", "style.value"),
        // The reader's edit of a part inside the quotes, `calc(1)`, which
        // `flex` does not take.
        (Put::Tag, "flex", "\"calc(1px)\"", "number.into_word"),
    ];
    for (put, property, value, id) in withheld {
        let source = program(put, property, value);
        let found = refusals_of(&[("main.pr", source.as_str())]);
        assert!(found.iter().any(|refusal| refusal.id == id), "{property}={value}: {found:#?}");
        for refusal in &found {
            assert!(refusal.write.is_none() && refusal.general(), "{property}={value}: {refusal:#?}");
        }
    }
    // A font's name spelled near one of the Experience, quoted or bare.
    for value in ["\"brand\"", "brand"] {
        let view = |value: &str| format!("column\n  text \"Hi\" font-family={value}");
        let source = with_tops(ONE_FACE, &view(value));
        let found = refusals_with(ONE_FACE, &view(value), FONT_FOLDER);
        let [refusal] = found.as_slice() else { panic!("{value}: {found:#?}") };
        assert_eq!(refusal.id, "font.unknown", "{value}: {refusal:#?}");
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("{value}: an edit: {refusal:#?}"));
        let followed = support::with_edit(&source, edit);
        assert_eq!(followed, with_tops(ONE_FACE, &view("\"Brand\"")), "{value}");
        check_in(&[("main.pr", followed.as_str())], FONT_FOLDER, &[], "main").unwrap_or_else(|refused| panic!("{value}: {refused:#?}"));
    }
}

/// A frame's value is a value of the look, written as a style writes it:
/// a number and a hex color bare, anything else in quotes. Written bare,
/// a percent, a token of the theme or `light-dark()` is refused
/// (`value.unquoted`) with the edit that quotes it, and with the edit in
/// place the program is the one written by hand and compiles. A frame's
/// value is one value when the file compiles, so a bare token or
/// `light-dark()` that is one color in light and another in dark is
/// refused once, as it varies (`keyframes.value`), and not first sent to
/// quotes, where it would be refused the same way. That refusal's fix is
/// its kind's own, to write the value out, and a color written out in
/// its place compiles.
///
/// Oracle: the ruling that a look's value is written in quotes but for a
/// number and a hex color, everywhere a property's value is written, and
/// that an edit offered removes the refusal it is given with and never
/// makes a wrong program (UNIV-7611), here held to the program compiling;
/// the ruling that a frame's value refused as it varies is refused for
/// that first (UNIV-7611); CSS Animations, a keyframe's value is a value
/// of its property.
#[test]
fn a_frames_look_value_is_written_as_a_styles() {
    let program = |theme: &str, key: &str| {
        format!("{theme}keyframes fade\n  0% opacity=1 background-color=#000000\n  100% {key}\n\n{BASE}  view\n    column\n      text \"Saving…\" animation=\"fade 1s infinite\"\n")
    };
    let one = "theme\n  ink = #111111\n\n";
    let two = "theme\n  ink = \"light-dark(#111111, #eeeeee)\"\n\n";
    for (theme, key, by_hand) in [
        (one, "opacity=40%", "opacity=\"40%\""),
        (one, "background-color=ink", "background-color=\"ink\""),
        (two, "background-color=light-dark(#111111, #111111)", "background-color=\"light-dark(#111111, #111111)\""),
    ] {
        let source = program(theme, key);
        let found = refusals_of(&[("main.pr", source.as_str())]);
        let [refusal] = found.as_slice() else { panic!("{key}: {found:#?}") };
        assert_eq!(refusal.id, "value.unquoted", "{key}: {refusal:#?}");
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("{key}: an edit: {refusal:#?}"));
        let followed = support::with_edit(&source, edit);
        assert_eq!(followed, program(theme, by_hand), "{key}");
        clean(&[("main.pr", followed.as_str())]);
    }
    for key in ["background-color=ink", "background-color=light-dark(#111111, #eeeeee)"] {
        let source = program(two, key);
        let found = refusals_of(&[("main.pr", source.as_str())]);
        let [refusal] = found.as_slice() else { panic!("{key}: {found:#?}") };
        assert_eq!(refusal.id, "keyframes.value", "{key}: {refusal:#?}");
        assert!(refusal.message.contains("is one color in light and another in dark"), "{key}: {refusal:#?}");
        assert!(refusal.write.is_none() && refusal.general(), "{key}: {refusal:#?}");
        assert!(refusal.fix.starts_with("Write the value out"), "{key}: {refusal:#?}");
    }
    clean(&[("main.pr", program(two, "background-color=#111111").as_str())]);
}

/// A frame's curve is written in quotes. A curve written bare, a word or
/// `cubic-bezier(…)` with its numbers, is refused (`value.unquoted`) with
/// the message and fix a look's value written bare is given, and the edit
/// that quotes it as written; with the edit in place the program is the
/// one written by hand and compiles. A bare word or call that is no curve
/// is refused as its quoted form is (`easing.value`), with no edit.
///
/// Oracle: the ruling that a frame's curve is written in quotes only, as
/// a look's value is (UNIV-7837); the ruling that an edit offered removes
/// the refusal it is given with (UNIV-7611), here held to the program
/// compiling; CSS Easing, which names the curves.
#[test]
fn a_frames_curve_is_written_in_quotes() {
    let program = |curve: &str| {
        format!("keyframes rise\n  0% opacity=0 animation-timing-function={curve}\n  100% opacity=1\n\n{BASE}  view\n    column\n      text \"Saving…\" animation=\"rise 1s\"\n")
    };
    for curve in ["\"ease-out\"", "\"cubic-bezier(0.2, 0, 0, 1)\"", "\"step-end\""] {
        clean(&[("main.pr", program(curve).as_str())]);
    }
    for (bare, by_hand) in [("ease-out", "\"ease-out\""), ("cubic-bezier(0.2, 0, 0, 1)", "\"cubic-bezier(0.2, 0, 0, 1)\"")] {
        let source = program(bare);
        let found = refusals_of(&[("main.pr", source.as_str())]);
        let [refusal] = found.as_slice() else { panic!("{bare}: {found:#?}") };
        assert_eq!(refusal.id, "value.unquoted", "{bare}: {refusal:#?}");
        assert_eq!((refusal.at.start.line, refusal.at.start.column), place(&source, bare, 0), "{bare}: {refusal:#?}");
        assert_eq!(refusal.message, format!("`animation-timing-function` takes this value in quotes, and `{bare}` is written bare"), "{refusal:#?}");
        assert_eq!(refusal.fix, format!("Write `animation-timing-function={by_hand}`."), "{refusal:#?}");
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("{bare}: an edit: {refusal:#?}"));
        assert_eq!(edit.text, by_hand, "{refusal:#?}");
        let followed = support::with_edit(&source, edit);
        assert_eq!(followed, program(by_hand), "{bare}");
        clean(&[("main.pr", followed.as_str())]);
    }
    for (written, message) in [
        ("bouncy", "`bouncy` is not a curve a key eases along"),
        ("\"bouncy\"", "`bouncy` is not a curve a key eases along"),
        ("cubic-bezier(1.5, 0, 0, 1)", "`cubic-bezier(1.5, 0, 0, 1)` is not a curve: `cubic-bezier` takes four numbers, its two x values from 0 to 1"),
    ] {
        let source = program(written);
        let found = refusals_of(&[("main.pr", source.as_str())]);
        let [refusal] = found.as_slice() else { panic!("{written}: {found:#?}") };
        assert_eq!((refusal.id, refusal.message.as_str()), ("easing.value", message), "{refusal:#?}");
        assert!(refusal.write.is_none(), "{written}: {refusal:#?}");
    }
}

/// An edit of a value of the look is offered only where the value is
/// written. Over a value written in quotes, a call of a `fn` handed the
/// text, a `fn` that gives it as a constant and a choice's side, each
/// with a word spelled near a token, a unit on a plain number and a
/// `calc()` with a unit inside, on a tag and in a frame: each refusal
/// either offers no edit, or its edit made to the program's source gives
/// a program that compiles, as each program here holds one mistake. Text
/// worked out, as a frame's call of a `fn`, is refused at the whole call,
/// never inside its name.
///
/// Oracle: compiling the program with the edit made, for these programs
/// of one mistake each; the ruling that an edit is offered only for text
/// written where it stands, and that an edit offered removes the refusal
/// it is given with and never makes a wrong program (UNIV-7611).
#[test]
fn an_edit_of_a_look_value_is_made_only_where_it_is_written() {
    // The property, its value in the frame at 0%, the text read, and a
    // text the property takes for a choice's other side.
    let values = [
        ("background-color", "#000000", "inkk", "\"ink\""),
        ("opacity", "1", "1px", "\"40%\""),
        ("padding-top", "0", "calc(1px)", "\"10%\""),
        ("opacity", "1", "calc(1px)", "\"40%\""),
    ];
    for (property, start, inner, other) in values {
        let forms = [
            ("written", String::new(), format!("\"{inner}\"")),
            ("folded", "fn pad(value: string): string = value\n\n".to_string(), format!("pad(\"{inner}\")")),
            ("constant", format!("fn pad_value(): string = \"{inner}\"\n\n"), "pad_value()".to_string()),
            ("choice", String::new(), format!("(true ? \"{inner}\" : {other})")),
        ];
        for (form, tops, value) in &forms {
            for in_frame in [false, true] {
                let (key, tag) = if in_frame { (format!("{property}={value}"), String::new()) } else { (format!("{property}={start}"), format!(" {property}={value}")) };
                let source = format!(
                    "theme\n  ink = #111111\n\n{tops}keyframes fade\n  0% {property}={start}\n  100% {key}\n\n{BASE}  view\n    column{tag}\n      text \"Saving…\" animation=\"fade 1s infinite\"\n"
                );
                let Err(refused) = support::checked(&[("main.pr", source.as_str())], "main") else { continue };
                for refusal in &refused.refusals {
                    let Some(edit) = &refusal.write else { continue };
                    let followed = support::with_edit(&source, edit);
                    assert!(support::checked(&[("main.pr", followed.as_str())], "main").is_ok(), "{form} {property}={value}, in a frame {in_frame}: {refusal:#?}\n{followed}");
                }
            }
        }
    }
    // A frame's call of a `fn` that gives the text: worked out, so refused
    // at the whole call with its kind's general fix, never with the
    // reader's edit inside the call's name. A length takes a number worked
    // out, as a value bound on a tag does, so a text is refused by its type
    // (UNIV-7823).
    for property in ["width", "padding-top"] {
        let source = format!(
            "fn pad_value(): string = \"calc(1px)\"\n\nkeyframes fade\n  0% opacity=1\n  100% {property}=pad_value()\n\n{BASE}  view\n    column\n      text \"Saving…\" animation=\"fade 1s infinite\"\n"
        );
        let (line, column) = place(&source, "pad_value()", 1);
        let end = column + u32::try_from("pad_value()".len()).expect("a short name");
        let found = refusals_of(&[("main.pr", source.as_str())]);
        let on_call: Vec<_> = found.iter().filter(|refusal| refusal.at.start.line == line && (column..=end).contains(&refusal.at.start.column)).collect();
        for refusal in &on_call {
            assert_eq!((refusal.at.start.column, refusal.at.end.line, refusal.at.end.column), (column, line, end), "{property}: {refusal:#?}");
            assert!(refusal.write.is_none() && refusal.general(), "{property}: {refusal:#?}");
        }
        if property == "padding-top" {
            let [refusal] = found.as_slice() else { panic!("{property}: {found:#?}") };
            assert_eq!(refusal.id, "style.value", "{refusal:#?}");
            assert_eq!(on_call.len(), 1, "{found:#?}");
        }
    }
}

/// A trial reading of an edit offers no edit and reads none back, so a
/// value with many places the reader would edit is read once, and each
/// edit of it once: a `calc()` of thousands of terms each with a unit is
/// refused, with no edit, since the source with the first edit made still
/// has the others.
///
/// Oracle: the ruling that a trial reading offers no edit (UNIV-7611);
/// the program returns its refusal rather than overflowing the stack.
#[test]
fn a_value_with_many_edits_is_read_back_once() {
    let terms = vec!["1px"; 3000].join(" + ");
    let source = looked("width", &format!("\"calc({terms})\""), false);
    let found = refusals_of(&[("main.pr", source.as_str())]);
    assert!(found.iter().any(|refusal| refusal.id == "number.into_word"), "{found:#?}");
    assert!(found.iter().all(|refusal| refusal.write.is_none() && refusal.general()), "{found:#?}");
}

/// A value below 0 is one a margin and `letter-spacing` take, and no
/// size: CSS has a negative size as no value of the property. A percent
/// is a length's; a value worked out is no value of a style.
#[test]
fn a_size_is_at_least_zero_and_a_percent_is_a_lengths() {
    let mut wrong = Vec::new();
    for &(property, look) in LOOKS {
        let numbered = !matches!(look, Look::Color | Look::Word);
        let signed = matches!(look, Look::Margin | Look::MarginSides | Look::Signed);
        let lengths = matches!(look, Look::Size | Look::Margin | Look::Sides | Look::MarginSides);
        // Each value in its one spelling: a number bare, a percent and a
        // length in `rem` in quotes.
        let mut expect = |value: &str, accepted: bool| {
            let spelled = if value.parse::<f64>().is_ok() { value.to_string() } else { format!("\"{value}\"") };
            for in_style in [true, false] {
                let outcome = look_outcome(property, &spelled, in_style);
                let right = match &outcome {
                    Ok(_) => accepted,
                    Err(refusals) => !accepted && refusals.iter().all(|(id, _)| id == "style.value"),
                };
                if !right {
                    let place = if in_style { "in a style" } else { "on a tag" };
                    let wanted = if accepted { "accepted" } else { "refused as style.value" };
                    wrong.push(format!("{property}={spelled} {place}: wanted {wanted}, got {outcome:?}"));
                }
            }
        };
        if numbered {
            expect("-8", signed);
            expect("-0.4", signed);
            expect("50%", lengths);
        }
        if lengths {
            expect("-10%", signed);
        }
        // A length in `rem` goes wherever a length goes, and below 0 only
        // where a length goes below it: the text size is above 0.
        if numbered {
            expect("1.5rem", lengths || matches!(look, Look::Points | Look::Signed));
            expect("-1rem", signed);
        }
        // A value worked out is no value of a style.
        let outcome = look_outcome(property, "(8 * 2)", true);
        if !matches!(&outcome, Err(refusals) if refusals.iter().all(|(id, _)| id == "style.value")) {
            wrong.push(format!("{property}=(8 * 2) in a style: wanted refused as style.value, got {outcome:?}"));
        }
    }
    // Each side of several is held to the same rule.
    for (property, value, accepted) in [("padding", "\"8 -4\"", false), ("padding", "\"8 -4%\"", false), ("margin", "\"8 -4\"", true), ("margin", "\"8 -4% 0 -2\"", true)] {
        for in_style in [true, false] {
            let outcome = look_outcome(property, value, in_style);
            if outcome.is_ok() != accepted {
                wrong.push(format!("{property}={value}: wanted accepted {accepted}, got {outcome:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} values wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Every wrong form of `box-shadow` is refused at its place with
/// `style.shadow`, a scheme-varying shadow in `keyframes` with
/// `keyframes.value`, and `box-shadow` on an `svg` part with
/// `svg.part_property`.
#[test]
fn a_box_shadow_refuses_every_wrong_form_at_its_place() {
    for (view, needle) in [
        ("box box-shadow=\"\"", "\"\""),
        ("box box-shadow=\"inset 0 4 12 #00000040\"", "inset"),
        ("box box-shadow=\"0 2 4 #00000020, 0 8 24 #00000015\"", ", 0 8 24 #00000015"),
        ("box box-shadow=\"0 4 -6 #00000040\"", "-6"),
        ("box box-shadow=\"0 4 12\"", "0 4 12"),
        ("box box-shadow=\"4 #00000040\"", "4 #00000040"),
        ("box box-shadow=\"0 4 12 2 5 #00000040\"", "5"),
        ("box box-shadow=\"0 4 1rem #00000040\"", "1rem"),
        ("box box-shadow=\"0 #00000040 4\"", "#00000040"),
        ("box box-shadow=\"0 4 12 rgba(0, 0, 0, 0.25)\"", "rgba(0, 0, 0, 0.25)"),
        ("box box-shadow=none", "none"),
        ("box box-shadow=4", "4"),
    ] {
        refused(&with_view(view), "style.shadow", needle);
    }
    let keyed_scheme = format!(
        "keyframes pulse\n  0% box-shadow=\"0 4 12 light-dark(#00000026, #00000080)\"\n  100% box-shadow=\"0 8 24 #00000040\"\n\n{}",
        with_view("box width=40 height=40 animation=\"pulse 300ms\"")
    );
    refused(&keyed_scheme, "keyframes.value", "\"0 4 12 light-dark(#00000026, #00000080)\"");
    let keyed_part = format!(
        "keyframes pulse\n  0% box-shadow=\"0 4 12 #00000040\"\n  100% box-shadow=\"0 8 24 #00000040\"\n\n{}",
        with_view("svg viewBox=\"0 0 24 24\" width=24 height=24\n  rect x=0 y=0 width=24 height=24 fill=#000000 animation=\"pulse 300ms\"")
    );
    refused(&keyed_part, "svg.part_property", "\"pulse 300ms\"");
}

/// `border-radius` takes one to four corner lengths (top-left, top-right,
/// bottom-right, bottom-left) and expands into its four corner longhands,
/// while refusing elliptical `/` pairs, five values, negative corners, and
/// two-value corner longhands.
///
/// Oracle: CSS Backgrounds and Borders 3, "Corner Shaping" (1-to-4 corner
/// shorthand expansion) and CSS Cascade 4 (later declaration wins).
#[test]
fn per_corner_radii_shorthand_longhands_cascade_and_refusals() {
    for in_style in [false, true] {
        assert_eq!(look_outcome("border-radius", "16", in_style), Ok("16".to_string()), "one corner collapses to uniform");
        assert_eq!(look_outcome("border-radius", "\"16 8\"", in_style), Ok("16 8 16 8".to_string()), "two corners");
        assert_eq!(look_outcome("border-radius", "\"16 8 4\"", in_style), Ok("16 8 4 8".to_string()), "three corners");
        assert_eq!(look_outcome("border-radius", "\"100px 100px 24px 24px\"", in_style), Ok("100 100 24 24".to_string()), "four corners in px");
        assert_eq!(look_outcome("border-radius", "\"50% 0 0 50%\"", in_style), Ok("50% 0 0 50%".to_string()), "mixed percent and points");
        assert_eq!(look_outcome("border-radius", "\"calc(32 / 2) 8\"", in_style), Ok("16 8 16 8".to_string()), "division inside calc is not an elliptical slash");

        for bad in ["\"16 / 8\"", "\"16px 12px / 8px 4px\"", "\"16/8\""] {
            let err = look_outcome("border-radius", bad, in_style).expect_err("elliptical slash refused");
            assert_eq!(err.len(), 1, "{bad}: {err:?}");
            assert_eq!(err[0].0, "style.value", "{bad}: {err:?}");
            assert!(err[0].1.contains("no `/` elliptical pair"), "{bad}: {}", err[0].1);
        }
        let five = look_outcome("border-radius", "\"16 12 8 4 2\"", in_style).expect_err("five values refused");
        assert_eq!(five[0].0, "style.value", "{five:?}");
        let neg = look_outcome("border-radius", "\"16 -4\"", in_style).expect_err("negative corner refused");
        assert_eq!(neg[0].0, "style.value", "{neg:?}");
        for corner in ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"] {
            assert_eq!(look_outcome(corner, "12", in_style), Ok("12".to_string()), "{corner}");
            assert_eq!(look_outcome(corner, "\"25%\"", in_style), Ok("25%".to_string()), "{corner}");
            let pair = look_outcome(corner, "\"24 12\"", in_style).expect_err("two values on a corner longhand refused");
            assert_eq!(pair[0].0, "style.value", "{corner}: {pair:?}");
            let neg = look_outcome(corner, "-4", in_style).expect_err("negative corner longhand refused");
            assert_eq!(neg[0].0, "style.value", "{corner}: {neg:?}");
        }
    }

    // Cascade: later longhand overrides shorthand, and later shorthand overrides earlier longhand.
    let corners = |source: &str| {
        let checked = check(&[("main.pr", source)], "main").expect("clean");
        let home = checked.components.iter().find(|component| component.name.text == "Home").expect("Home");
        let Some(primer_compile::checked::ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
        ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"].map(|name| {
            column
                .attributes
                .iter()
                .find(|attribute| attribute.name.text == name)
                .map(|attribute| format!("{:?}", attribute.value))
                .unwrap_or_else(|| "none".to_string())
        })
    };
    let after = format!("{BASE}  view\n    column border-radius=\"16 16 0 0\" border-top-left-radius=24\n");
    let after_values = corners(&after);
    assert!(after_values[0].contains("24.0") && after_values[1].contains("16.0") && after_values[2].contains("0.0") && after_values[3].contains("0.0"), "{after_values:?}");

    let before = format!("{BASE}  view\n    column border-top-left-radius=24 border-radius=\"16 16 0 0\"\n");
    let before_values = corners(&before);
    assert!(before_values[0].contains("16.0") && before_values[1].contains("16.0") && before_values[2].contains("0.0") && before_values[3].contains("0.0"), "{before_values:?}");

    // `:disabled` overrides only the named corner of a style's `border-radius`.
    let disabled_part = format!(
        "style Card\n  border-radius=16\n  :disabled\n    border-bottom-left-radius=0\n\n{BASE}  state busy = false\n  view\n    button class=Card disabled=busy press=close\n      text \"Go\"\n"
    );
    clean(&[("main.pr", &disabled_part)]);

    // `keyframes` accepts `border-radius` (1 to 4 values) and places it onto
    // its four corner longhands, with a later shorthand or corner winning.
    let shorthand_key = format!("keyframes round\n  0% border-radius=0\n  100% border-radius=16\n\n{BASE}  view\n    column animation=\"round 300ms\"\n");
    clean(&[("main.pr", &shorthand_key)]);
    let multi_and_cascade = format!(
        "keyframes morph\n  0% border-radius=\"4 8 12 16\" border-top-left-radius=20\n  50% border-top-left-radius=2 border-radius=10\n  100% border-radius=24\n\n{BASE}  view\n    column animation=\"morph 300ms\"\n"
    );
    clean(&[("main.pr", &multi_and_cascade)]);
}

/// `overflow-x` and `overflow-y` are refused with `style.property` pointing at
/// `overflow="hidden"` and `scroll`; `overflow="scroll"` and `overflow="auto"`
/// (quoted or bare) are refused with `overflow.scroll`; bare `overflow=hidden`
/// with `value.unquoted`; `overflow="clip"` with `enum.not_member`; and
/// `overflow` in `keyframes` or `transition` is refused as non-animatable.
#[test]
fn overflow_refuses_axes_scroll_values_and_animation() {
    for (view, needle) in [
        ("box overflow-x=\"hidden\"", "overflow-x"),
        ("box overflow-y=\"scroll\"", "overflow-y"),
    ] {
        let source = with_view(view);
        refused(&source, "style.property", needle);
        let list = refusals_of(&[("main.pr", &source)]);
        assert!(list.iter().any(|one| one.fix.contains("overflow=\"hidden\"") && one.fix.contains("scroll")), "{list:?}");
    }
    for (view, needle) in [
        ("box overflow=\"scroll\"", "\"scroll\""),
        ("box overflow=\"auto\"", "\"auto\""),
        ("box overflow=scroll", "scroll"),
        ("box overflow=auto", "auto"),
    ] {
        let source = with_view(view);
        refused(&source, "overflow.scroll", needle);
        let list = refusals_of(&[("main.pr", &source)]);
        assert!(list.iter().any(|one| one.fix.contains("overflow=\"hidden\"") && one.fix.contains("scroll")), "{list:?}");
    }
    refused(&with_view("box overflow=hidden"), "value.unquoted", "hidden");
    refused(&with_view("box overflow=\"clip\""), "enum.not_member", "\"clip\"");
    let keyed = format!(
        "keyframes cut\n  0% overflow=\"visible\"\n  100% overflow=\"hidden\"\n\n{}",
        with_view("box width=40 height=40 animation=\"cut 200ms\"")
    );
    refused(&keyed, "keyframes.property", "overflow");
    refused(&with_view("box width=40 height=40 transition=\"overflow 200ms\""), "transition.property", "overflow");
}

/// `text-transform` takes one of `"none"`, `"uppercase"`, `"lowercase"` or
/// `"capitalize"` in quotes, and cannot be keyed in `keyframes` or eased by
/// `transition=`.
#[test]
fn text_transform_refuses_bad_values_bare_words_and_motion() {
    refused(&with_view("text \"Hi\" text-transform=uppercase"), "value.unquoted", "uppercase");
    refused(&with_view("text \"Hi\" text-transform=none"), "value.unquoted", "none");
    refused(&with_view("text \"Hi\" text-transform=\"caps\""), "enum.not_member", "\"caps\"");
    refused(&with_view("text \"Hi\" text-transform=\"full-width\""), "enum.not_member", "\"full-width\"");
    refused(&with_view("text \"Hi\" text-transform=12"), "style.value", "12");
    let keyed = format!(
        "keyframes shout\n  0% text-transform=\"none\"\n  100% text-transform=\"uppercase\"\n\n{}",
        with_view("text \"Hi\" animation=\"shout 300ms\"")
    );
    refused(&keyed, "keyframes.property", "text-transform");
    refused(&with_view("text \"Hi\" transition=\"text-transform 200ms\""), "transition.property", "text-transform");
}

/// `scroll-timeline="--row x"` and `"--row inline"` on a `scroll` are refused
/// with `scroll-timeline.value` because `scroll` only scrolls up and down, and
/// the refusal offers a `y` fix (with an edit that compiles cleanly).
#[test]
fn scroll_timeline_refuses_x_and_inline_with_y_fix() {
    for written in ["\"--row x\"", "\"--row inline\""] {
        let source = with_view(&format!("column height=\"100%\"\n  scroll flex=1 scroll-timeline={written}\n    text \"Body\""));
        refused(&source, "scroll-timeline.value", written);
        let list = refusals_of(&[("main.pr", &source)]);
        let refusal = list.iter().find(|one| one.id == "scroll-timeline.value").expect("scroll-timeline.value refusal");
        assert!(refusal.fix.contains("scroll-timeline=\"--row y\""), "fix must offer y: {:?}", refusal.fix);
        let edit = refusal.write.as_ref().expect("rewrite edit to y");
        assert_eq!(edit.text, "\"--row y\"");
        let fixed = applied(&source, &edit.at, &edit.text);
        clean(&[("main.pr", &fixed)]);

        // Also check with a follower that applying the offered edit compiles clean.
        let with_follower = format!(
            "keyframes fade\n  0% opacity=0.4\n  100% opacity=1\n\n{}",
            with_view(&format!(
                "column height=\"100%\"\n  box animation=\"fade linear\" animation-timeline=\"--row\"\n    text \"Header\"\n  scroll flex=1 scroll-timeline={written}\n    text \"Body\""
            ))
        );
        let follower_list = refusals_of(&[("main.pr", &with_follower)]);
        let follower_refusal = follower_list.iter().find(|one| one.id == "scroll-timeline.value").expect("scroll-timeline.value refusal with follower");
        let follower_edit = follower_refusal.write.as_ref().expect("rewrite edit to y");
        let fixed_follower = applied(&with_follower, &follower_edit.at, &follower_edit.text);
        clean(&[("main.pr", &fixed_follower)]);
    }
}

/// `scroll-timeline="--row y"`, `"--row block"`, and `"--row"` (omitted axis)
/// continue to compile all the way through emit.
#[test]
fn scroll_timeline_accepts_y_block_and_omitted_axis_through_emit() {
    let header = Header {
        app: "app",
        experience: "exp",
        version: 1,
    };
    for written in ["\"--row y\"", "\"--row block\"", "\"--row\""] {
        let source = format!(
            "keyframes fade\n  0% opacity=0.4\n  100% opacity=1\n\n{}",
            with_view(&format!(
                "column height=\"100%\"\n  box animation=\"fade linear\" animation-timeline=\"--row\"\n    text \"Header\"\n  scroll flex=1 scroll-timeline={written}\n    text \"Body\""
            ))
        );
        let files = [("main.pr", source.as_str())];
        let checked = check(&files, "main").unwrap_or_else(|refused| panic!("{written} refused at check: {refused:?}"));
        let plan = emit(&checked, &header).unwrap_or_else(|refused| panic!("{written} refused at emit: {refused:?}"));
        assert!(!plan.tables().components.is_empty(), "{written} emitted plan");
    }
}

/// `:active` is accepted only in a `style` and only on an element that can be
/// pressed (`press=`, `button`, `scroll`, `input`, or swipeable). Inside
/// `:active`, only `background-color`, `opacity` and `-primer-press-scale` are
/// accepted; `color`, `scale` and any other property are refused with
/// `active.property` and a fix pointing at those three. `-primer-press-scale` is
/// a bare number whose out-of-range values are held, never refused.
#[test]
fn active_part_checks_properties_placements_and_limits() {
    let with_style = |style: &str, body: &str| {
        format!("theme\n  ink = \"light-dark(#102040, #204080)\"\n\n{style}\n\n{BASE}  state on = true\n  state name = \"\"\n  action rename(text: string)\n    name = text\n  view\n    column\n{body}\n")
    };
    let card = "\
style Card
  padding=16
  background-color=#204080
  :active
    background-color=#102040
    opacity=0.85
    -primer-press-scale=0.97";

    // Accepted on every pressable kind and via `from` inheritance.
    clean(&[("main.pr", &with_style(card, "      box class=Card press=close\n        text \"Go\""))]);
    clean(&[("main.pr", &with_style(card, "      button class=Card press=close\n        text \"Go\""))]);
    clean(&[("main.pr", &with_style(card, "      button class=Card\n        text \"Go\""))]);
    clean(&[("main.pr", &with_style(card, "      scroll class=Card\n        text \"Go\""))]);
    clean(&[("main.pr", &with_style(card, "      input id=\"f\" value=name change=rename label=\"Name\" class=Card"))]);
    clean(&[("main.pr", &with_style(card, "      box class=Card swiperight=close\n        text \"Swipe\""))]);
    clean(&[("main.pr", &with_style(card, "      box class=Card swipeleft=close\n        text \"Swipe\""))]);
    let inherited = format!("{card}\n\nstyle Child from Card\n  border-radius=12");
    clean(&[("main.pr", &with_style(&inherited, "      box class=Child press=close\n        text \"Go\""))]);

    // Theme token, `light-dark()`, percent opacity, and out-of-range
    // `-primer-press-scale` (held at limits, never refused).
    let clamped = "\
style Clamped
  :active
    background-color=\"ink\"
    opacity=\"50%\"
    -primer-press-scale=-2
style Huge
  :active
    background-color=\"light-dark(#ddeeff, #112233)\"
    opacity=2.5
    -primer-press-scale=0
style Giant
  :active
    -primer-press-scale=9999999999999999999999999999999999999999";
    clean(&[(
        "main.pr",
        &with_style(
            clamped,
            "      box class=Clamped press=close\n        text \"A\"\n      box class=Huge press=close\n        text \"B\"\n      box class=Giant press=close\n        text \"C\"",
        ),
    )]);

    // Refused on non-pressable elements (box, column, text, styled run, and
    // state-chosen class with an `:active` style).
    for non_pressable in [
        "      box class=Card\n        text \"Plain\"",
        "      column class=Card\n        text \"Plain\"",
        "      text \"Plain\" class=Card",
        "      box class=(on ? Card : Card)\n        text \"Plain\"",
    ] {
        let source = with_style(card, non_pressable);
        let found = refusals_of(&[("main.pr", &source)]);
        assert_eq!(found.iter().map(|r| r.id).collect::<Vec<_>>(), ["active.not_pressable"], "{non_pressable}: {found:#?}");
    }
    let run_style = "style RunActive\n  color=#204080\n  :active\n    opacity=0.8";
    let run_source = with_style(run_style, "      text\n        text \"Hi \" class=RunActive");
    let found = refusals_of(&[("main.pr", &run_source)]);
    assert_eq!(found.iter().map(|r| r.id).collect::<Vec<_>>(), ["active.not_pressable"], "styled run: {found:#?}");

    // `:active` and `::active` under an element are refused (`view.part`);
    // `::active` inside a style is refused (`style.part`).
    refused(
        &with_style("", "      box press=close\n        :active\n          opacity=0.8\n        text \"Go\""),
        "view.part",
        ":active",
    );
    refused(
        &with_style("", "      box press=close\n        ::active\n          opacity=0.8\n        text \"Go\""),
        "view.part",
        "::active",
    );
    refused(
        &with_style("style Bad\n  ::active\n    opacity=0.8", "      box class=Bad press=close\n        text \"Go\""),
        "style.part",
        "::active",
    );

    // Inside `:active`, `color`, `scale`, `padding`, `border-radius` and
    // `transition` are refused with `active.property` and a fix pointing at
    // the three accepted properties (never saying unbuilt or coming).
    for (bad_prop, bad_line) in [
        ("color", "color=#ffffff"),
        ("scale", "scale=0.97"),
        ("padding", "padding=12"),
        ("border-radius", "border-radius=8"),
        ("transition", "transition=\"opacity 120ms\""),
    ] {
        let source = with_style(&format!("style Bad\n  :active\n    {bad_line}"), "      box class=Bad press=close\n        text \"Go\"");
        let found = refusals_of(&[("main.pr", &source)]);
        assert_eq!(found.iter().map(|r| r.id).collect::<Vec<_>>(), ["active.property"], "{bad_line}: {found:#?}");
        let one = &found[0];
        assert!(
            one.fix.contains("background-color") && one.fix.contains("opacity") && one.fix.contains("-primer-press-scale"),
            "{bad_prop} fix: {}",
            one.fix
        );
        let lower_msg = format!("{} {}", one.message, one.fix).to_ascii_lowercase();
        for forbidden in ["unbuilt", "coming", "not yet", "later", "todo"] {
            assert!(!lower_msg.contains(forbidden), "{bad_prop} must not say `{forbidden}`: {lower_msg}");
        }
    }

    // `-primer-press-scale` outside `:active` (in a style or on a tag) is refused
    // with a hint pointing at `:active`.
    let in_style = with_style("style Bad\n  -primer-press-scale=0.97", "      box class=Bad press=close\n        text \"Go\"");
    let found = refusals_of(&[("main.pr", &in_style)]);
    assert_eq!(found.iter().map(|r| r.id).collect::<Vec<_>>(), ["style.unknown_property"], "{found:#?}");
    assert!(found[0].message.contains(":active"), "{}", found[0].message);

    let on_tag = with_style("", "      box -primer-press-scale=0.97 press=close\n        text \"Go\"");
    let found = refusals_of(&[("main.pr", &on_tag)]);
    assert_eq!(found.iter().map(|r| r.id).collect::<Vec<_>>(), ["view.unknown_attribute"], "{found:#?}");
    assert!(found[0].message.contains(":active"), "{}", found[0].message);

    // Bad `-primer-press-scale` values inside `:active`.
    let quoted_num = with_style("style Bad\n  :active\n    -primer-press-scale=\"0.97\"", "      box class=Bad press=close\n        text \"Go\"");
    let found = refusals_of(&[("main.pr", &quoted_num)]);
    assert_eq!(found.iter().map(|r| r.id).collect::<Vec<_>>(), ["style.value"], "{found:#?}");
    assert_eq!(found[0].write.as_ref().map(|e| e.text.as_str()), Some("0.97"));

    for bad_val in ["\"97%\"", "\"big\"", "#ff0000"] {
        let source = with_style(&format!("style Bad\n  :active\n    -primer-press-scale={bad_val}"), "      box class=Bad press=close\n        text \"Go\"");
        let found = refusals_of(&[("main.pr", &source)]);
        assert_eq!(found.iter().map(|r| r.id).collect::<Vec<_>>(), ["style.value"], "{bad_val}: {found:#?}");
    }

    // Duplicate property in `:active` and duplicate `:active` block.
    let dup_prop = with_style("style Bad\n  :active\n    opacity=0.8\n    opacity=0.5", "      box class=Bad press=close\n        text \"Go\"");
    let found = refusals_of(&[("main.pr", &dup_prop)]);
    assert_eq!(found.iter().map(|r| r.id).collect::<Vec<_>>(), ["attribute.twice"], "{found:#?}");
    assert!(found[0].message.contains(":active"), "{}", found[0].message);
    let dup_block = with_style("style Bad\n  :active\n    opacity=0.8\n  :active\n    -primer-press-scale=0.97", "      box class=Bad press=close\n        text \"Go\"");
    let found = refusals_of(&[("main.pr", &dup_block)]);
    assert_eq!(found.iter().map(|r| r.id).collect::<Vec<_>>(), ["syntax.twice"], "{found:#?}");
}
