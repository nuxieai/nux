//! Refusal checks for the `media` family.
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
/// The folder the picture tests are checked beside: a photograph, a font
/// and a text file.
const FOLDER: &[Asset<'static>] = &[
    Asset { path: "assets/hero.jpg", kind: AssetKind::Picture { width: 1200, height: 800 }, bytes: 4096 },
    Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 2048 },
    Asset { path: "notes.txt", kind: AssetKind::Other, bytes: 12 },
];

/// The refusals of [`with_view`] of `view`, checked beside `assets`.
fn refusals_beside(view: &str, assets: &[Asset<'_>]) -> Vec<Refusal> {
    check_in(&[("main.pr", &with_view(view))], assets, &[], "main").err().map(|refused| refused.refusals).unwrap_or_default()
}

/// [`with_view`] of `view`, checked beside `assets`, is refused with `id`
/// alone, once, at the `nth` `needle`; that refusal is returned.
fn refused_beside(view: &str, assets: &[Asset<'_>], id: &str, needle: &str, nth: usize) -> Refusal {
    let source = with_view(view);
    let (line, column) = place(&source, needle, nth);
    let found = refusals_beside(view, assets);
    let [refusal] = found.as_slice() else { panic!("expected one {id} at {needle:?}, found {found:#?}") };
    assert_eq!((refusal.id, refusal.at.start.line, refusal.at.start.column), (id, line, column), "{found:#?}");
    assert!(refusals::kind_of(id).is_some(), "{id} is a kind of the table");
    refusal.clone()
}

/// The picture of the `nth` element beneath the column at the top of
/// `Home`'s view, [`with_view`] of `view` checked beside [`FOLDER`].
fn picture_of(view: &str, nth: usize) -> Option<Picture> {
    let program = check_in(&[("main.pr", &with_view(view))], FOLDER, &[], "main").unwrap_or_else(|refused| panic!("{refused:#?}"));
    let home = program.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
    let Some(ViewNode::Element(image)) = column.children.get(nth) else { panic!("an element: {:#?}", column.children) };
    image.picture.clone()
}

/// An `image` shows a file of the folder, named in quotes by its path: it
/// carries the path, the picture's size in pixels from its row, and its
/// `fit`, `fill` when none is written.
#[test]
fn an_image_shows_a_file_of_the_folder() {
    let hero = |fit| Some(Picture { path: "assets/hero.jpg".to_string(), width: 1200, height: 800, fit });
    assert_eq!(picture_of("column\n  image \"assets/hero.jpg\" width=320", 0), hero(ImageFit::Fill));
    assert_eq!(picture_of("column\n  text \"Hi\"\n  image \"assets/hero.jpg\" height=160 fit=\"cover\" label=\"A lake\"", 1), hero(ImageFit::Cover));
    assert_eq!(picture_of("column\n  image \"assets/hero.jpg\" width=320 height=160 fit=\"contain\"", 0), hero(ImageFit::Contain));
    assert_eq!(picture_of("column\n  image \"assets/hero.jpg\" width=320 fit=\"fill\"", 0), hero(ImageFit::Fill));
    // A `text` has no picture.
    assert_eq!(picture_of("column\n  text \"Hi\"", 0), None);
    // Beside a picture in a `stack`, and in a `button` with a label.
    assert!(refusals_beside("stack\n  image \"assets/hero.jpg\" width=320\n  text \"Good morning\"", FOLDER).is_empty());
    assert!(refusals_beside("button press=expand label=\"Open\"\n  image \"assets/hero.jpg\" width=40", FOLDER).is_empty());
}

/// What an `image` names is a file of the folder (`asset.missing`), a
/// picture (`asset.kind`), and written as its path in quotes
/// (`image.source`); each is refused at what is written after the tag, or
/// at the tag when nothing is.
#[test]
fn an_image_names_a_picture_of_the_folder() {
    refused_beside("column\n  image \"assets/photo.jpg\" width=320", FOLDER, "asset.missing", "\"assets/photo.jpg\"", 0);
    // With no file in the folder at all.
    refused_beside("column\n  image \"assets/hero.jpg\" width=320", &[], "asset.missing", "\"assets/hero.jpg\"", 0);
    // A path near a file of the folder is written as that file's.
    let near = refused_beside("column\n  image \"assets/Hero.jpg\" width=320", FOLDER, "asset.missing", "\"assets/Hero.jpg\"", 0);
    assert_eq!(near.write.as_ref().map(|edit| edit.text.clone()), Some("\"assets/hero.jpg\"".to_string()), "{near:#?}");
    refused_beside("column\n  image \"assets/brand.ttf\" width=320", FOLDER, "asset.kind", "\"assets/brand.ttf\"", 0);
    refused_beside("column\n  image \"notes.txt\" width=320", FOLDER, "asset.kind", "\"notes.txt\"", 0);
    refused_beside("column\n  image hero width=320", FOLDER, "image.source", "hero", 0);
    refused_beside("column\n  image `${expanded ? \"a\" : \"b\"}` width=320", FOLDER, "image.source", "`", 0);
    refused_beside("column\n  image width=320", FOLDER, "image.source", "image", 0);
    // `text=` is not how an `image` names its file.
    refused_beside("column\n  image text=\"assets/hero.jpg\" width=320", FOLDER, "view.unknown_attribute", "text", 0);
}

/// `fit` takes `"cover"`, `"contain"` or `"fill"`, written out in quotes,
/// on an `image` alone; an `image` holds nothing beneath it.
#[test]
fn an_image_takes_a_fit_and_holds_nothing() {
    refused_beside("column\n  image \"assets/hero.jpg\" width=320 fit=crop", FOLDER, "enum.not_member", "crop", 0);
    refused_beside("column\n  image \"assets/hero.jpg\" width=320 fit=\"crop\"", FOLDER, "enum.not_member", "\"crop\"", 0);
    refused_beside("column\n  image \"assets/hero.jpg\" width=320 fit=cover", FOLDER, "value.unquoted", "cover", 0);
    refused_beside("column\n  image \"assets/hero.jpg\" width=320 fit=(expanded ? \"cover\" : \"fill\")", FOLDER, "fit.value", "expanded ?", 0);
    assert!(refusals_beside("column\n  image \"assets/hero.jpg\" width=320 fit=\"cover\"", FOLDER).is_empty());
    refused_beside("column\n  box width=320 fit=\"cover\"", FOLDER, "view.unknown_attribute", "fit", 0);
    refused_beside("column\n  image \"assets/hero.jpg\" width=320\n    text \"Good morning\"", FOLDER, "image.children", "image", 0);
}

/// A file is at most 32 MB, a picture at most 8,192 pixels on a side and
/// 16,777,216 pixels in all, and the files the views show at most 128 MB
/// together, each file counted once however many times it is shown; past
/// any of them the `image` is refused at its path (`asset.too_large`).
#[test]
fn a_picture_too_large_for_the_phone_is_refused() {
    let picture = |path: &'static str, width: u32, height: u32, bytes: u64| Asset { path, kind: AssetKind::Picture { width, height }, bytes };
    let shown = "column\n  image \"a.png\" width=40";
    assert!(refusals_beside(shown, &[picture("a.png", 8_192, 2_048, 32 << 20)]).is_empty());
    refused_beside(shown, &[picture("a.png", 80, 80, (32 << 20) + 1)], "asset.too_large", "\"a.png\"", 0);
    refused_beside(shown, &[picture("a.png", 8_193, 80, 1_024)], "asset.too_large", "\"a.png\"", 0);
    refused_beside(shown, &[picture("a.png", 80, 8_193, 1_024)], "asset.too_large", "\"a.png\"", 0);
    refused_beside(shown, &[picture("a.png", 4_097, 4_096, 1_024)], "asset.too_large", "\"a.png\"", 0);
    // Four files of 32 MB are 128 MB together; a fifth goes past.
    let five = [picture("a.png", 80, 80, 32 << 20), picture("b.png", 80, 80, 32 << 20), picture("c.png", 80, 80, 32 << 20), picture("d.png", 80, 80, 32 << 20), picture("e.png", 80, 80, 1)];
    let four = "column\n  image \"a.png\" width=40\n  image \"b.png\" width=40\n  image \"c.png\" width=40\n  image \"d.png\" width=40";
    assert!(refusals_beside(four, &five).is_empty());
    refused_beside(&format!("{four}\n  image \"e.png\" width=40"), &five, "asset.too_large", "\"e.png\"", 0);
    // The same file shown again is counted once.
    assert!(refusals_beside(&format!("{four}\n  image \"a.png\" width=40\n  image \"d.png\" width=40"), &five).is_empty());
    // A file of the folder no view shows counts for nothing.
    let unshown = [picture("a.png", 80, 80, 32 << 20), picture("z.png", 80, 80, 32 << 20), picture("y.png", 80, 80, 32 << 20), picture("x.png", 80, 80, 32 << 20), picture("w.png", 80, 80, 32 << 20)];
    assert!(refusals_beside(shown, &unshown).is_empty());
}

/// The drawing the symbol tests are checked beside: Lucide's `x`, which
/// the bare name `close` stands for.
const ICONS: &[Drawing<'static>] = &[Drawing {
    set: "lucide",
    name: "x",
    width: 24.0,
    height: 24.0,
    body: "<path fill=\"none\" stroke=\"currentColor\" stroke-linecap=\"round\" stroke-linejoin=\"round\" stroke-width=\"2\" d=\"M18 6L6 18M6 6l12 12\"/>",
}];

/// The refusals of [`with_tops`] of `tops` and `view`, checked beside
/// [`ICONS`].
fn symbol_refusals(tops: &str, view: &str) -> Vec<Refusal> {
    check_in(&[("main.pr", &with_tops(tops, view))], &[], ICONS, "main").err().map(|refused| refused.refusals).unwrap_or_default()
}

/// [`with_tops`] of `tops` and `view`, checked beside [`ICONS`], is
/// refused with `id` alone, once, at the `nth` `needle`; that refusal is
/// returned.
fn symbol_refused(tops: &str, view: &str, id: &str, needle: &str, nth: usize) -> Refusal {
    let (line, column) = place(&with_tops(tops, view), needle, nth);
    let found = symbol_refusals(tops, view);
    let [refusal] = found.as_slice() else { panic!("expected one {id} at {needle:?}, found {found:#?}") };
    assert_eq!((refusal.id, refusal.at.start.line, refusal.at.start.column), (id, line, column), "{found:#?}");
    assert!(refusals::kind_of(id).is_some(), "{id} is a kind of the table");
    refusal.clone()
}

/// The box, in points, of the `symbol` first beneath the column at the
/// top of `Home`'s view: [`with_tops`] of `tops` and `view`, checked
/// beside [`ICONS`].
fn symbol_box(tops: &str, view: &str) -> (f64, f64) {
    let program = check_in(&[("main.pr", &with_tops(tops, view))], &[], ICONS, "main").unwrap_or_else(|refused| panic!("{view}: {refused:#?}"));
    let home = program.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
    let Some(ViewNode::Element(symbol)) = column.children.first() else { panic!("an element: {:#?}", column.children) };
    symbol.symbol.as_ref().unwrap_or_else(|| panic!("{view}: a symbol")).size
}

/// A `symbol`'s box is any size the compiler works out to a number of
/// points: a number written on the tag, a `calc()` of numbers, and a
/// style's number, the side not given following the drawing's shape. A
/// side known only as the view runs is refused (`symbol.size`): a
/// percent of its container, a length that reads the phone (an inset, a
/// `rem`), a value read from state, where it is written on the tag; and a
/// style's percent or a style chosen as the view runs, at the `class=`.
/// A token of the theme is a color, and a size takes no word: a size
/// written as one bare names nothing in reach, and is refused as any
/// element's is, as a word the size does not take (`style.value`), never
/// as a size.
///
/// Oracle: the numbers written, and `calc()` of numbers as CSS Values 4
/// works it out (`16 * 2` is 32); the drawing is 24 by 24, so one side
/// given is both; and the brief's rule (UNIV-7118) that the drawing is
/// placed in its box when the plan is made.
#[test]
fn a_symbol_is_sized_by_any_number_the_compiler_works_out() {
    let big = "style Big\n  width=40\n";
    let two = "style Big\n  width=40\n\nstyle Small\n  width=16\n";
    let wide = "style Wide\n  width=\"50%\"\n";
    for (tops, line, size) in [
        ("", "symbol \"close\"", (24.0, 24.0)),
        ("", "symbol \"close\" width=32", (32.0, 32.0)),
        ("", "symbol \"close\" height=20", (20.0, 20.0)),
        ("", "symbol \"close\" width=\"calc(16 * 2)\" height=\"calc(10 + 2)\"", (32.0, 12.0)),
        (big, "symbol \"close\" class=Big", (40.0, 40.0)),
        (big, "symbol \"close\" class=Big height=20", (40.0, 20.0)),
        // Its own `width` wins over its style's.
        (big, "symbol \"close\" class=Big width=28", (28.0, 28.0)),
        // A style's percent is not met when the tag gives its own side.
        (wide, "symbol \"close\" class=Wide width=30", (30.0, 30.0)),
    ] {
        assert_eq!(symbol_box(tops, &format!("column\n  {line}")), size, "{line}");
    }
    for (tops, line, needle) in [
        ("", "symbol \"close\" width=\"50%\"", "width"),
        ("", "symbol \"close\" height=\"calc(env(safe-area-inset-top) + 8)\"", "height"),
        ("", "symbol \"close\" width=\"1.5rem\"", "width"),
        ("", "symbol \"close\" width=(expanded ? 32 : 48)", "width"),
        (wide, "symbol \"close\" class=Wide", "class"),
        (two, "symbol \"close\" class=(expanded ? Big : Small)", "class"),
    ] {
        symbol_refused(tops, &format!("column\n  {line}"), "symbol.size", needle, 0);
    }
    let theme = "theme\n  ink = #111111\n";
    symbol_refused(theme, "column\n  symbol \"close\" width=ink", "style.value", "ink", 1);
}

/// A drawing written in the view checks clean: its parts by SVG's tags,
/// their geometry and paint by SVG's names, a token of the theme that is
/// one color, `currentColor`, an `hsl()` written out with a signed hue, a
/// `title`, moves about an origin, and a box sized by one side or both.
#[test]
fn a_drawing_checks_clean() {
    let theme = "theme\n  brand = #f97316\n";
    let view = "\
column
  svg viewBox=\"0 0 24 24\" width=48 color=#111111 stroke-width=2
    title \"Streak\"
    desc \"A flame\"
    g id=\"flame\" fill=\"brand\" opacity=0.5
      path d=\"M12 2 C8 8 6 12 12 22 Z\" fill-rule=\"evenodd\"
      circle cx=12 cy=14 r=3 fill=\"currentColor\"
    rect x=2 y=2 width=4 height=4 rx=1 rotate=45 transform-origin=\"center\" transform-box=\"fill-box\"
    line x1=0 y1=0 x2=24 y2=24 stroke=\"rgb(255, 0, 0)\" stroke-linecap=\"round\" stroke-dasharray=\"4 2\"
    polyline points=\"0,0 4,4 8,0\" fill=\"none\" stroke=\"currentColor\"
    polygon points=\"0 0 4 4 8 0\" transform=\"translate(2 2) scale(0.5)\"
    ellipse cx=12 cy=12 rx=4 ry=2 fill=\"red\"
    circle cx=4 cy=4 r=2 fill=\"hsl(-30, 100%, 50%)\"
  svg width=24 height=24
    circle cx=12 cy=12 r=10";
    assert!(symbol_refusals(theme, view).is_empty(), "{:#?}", symbol_refusals(theme, view));
}

/// Each mistake of a drawing is refused where it is written, under its
/// own id: a part outside any `svg` (`svg.outside`), a tag a drawing does
/// not hold (`svg.tag`), an attribute a part or the `svg` does not take
/// (`svg.attribute`), a `viewBox` (`svg.view_box`), path data that stops
/// reading (`svg.path_data`), any other value (`svg.value`), a value
/// worked out as the view runs (`svg.not_written_out`), and the box's
/// size (`svg.size`).
///
/// Oracle: SVG's own grammar for each value (a `viewBox` is four
/// numbers, path data starts with a move, `points` are pairs), the
/// approved rules of UNIV-7784, the rule that a number past a kept limit
/// is held, never refused, so only text that is no number is, and the
/// place each was written.
#[test]
fn each_mistake_of_a_drawing_is_refused_where_it_is_written() {
    let theme = "theme\n  ink = \"light-dark(#111111, #eeeeee)\"\n";
    let svg = "  svg viewBox=\"0 0 24 24\" width=24\n";
    for (tops, body, id, needle, nth) in [
        ("", "  circle cx=12 cy=12 r=10".to_owned(), "svg.outside", "circle", 0),
        ("", format!("{svg}    stop"), "svg.tag", "stop", 0),
        ("", format!("{svg}    circl cx=12 cy=12 r=10"), "svg.tag", "circl", 0),
        ("", format!("{svg}    text \"Hi\""), "svg.tag", "text", 0),
        ("", format!("{svg}    circle cx=12 cy=12 r=10\n      rect width=2 height=2"), "svg.tag", "rect", 0),
        ("", format!("{svg}    circle cx=12 cy=12 r=10 strokeWidth=2"), "svg.attribute", "strokeWidth", 0),
        ("", format!("{svg}    rect width=4 height=4 r=2"), "svg.attribute", "r=", 0),
        ("", format!("{svg}    circle cx=12 cy=12 r=10 background=#ff0000"), "svg.attribute", "background", 0),
        ("", format!("{svg}    circle cx=12 cy=12 r=10 press=expand"), "svg.attribute", "press", 0),
        ("", "  svg viewBox=\"0 0 24 24\" width=24 x=4\n    circle cx=12 cy=12 r=10".to_owned(), "svg.attribute", "x=", 1),
        ("", "  svg viewBox=\"0 0 24\" width=24\n    circle cx=12 cy=12 r=10".to_owned(), "svg.view_box", "\"0 0 24\"", 0),
        ("", "  svg viewBox=\"0 0 0 24\" width=24\n    circle cx=12 cy=12 r=10".to_owned(), "svg.view_box", "\"0 0 0 24\"", 0),
        ("", format!("{svg}    path d=\"M4 12 X20 12\""), "svg.path_data", "X20", 0),
        ("", format!("{svg}    path d=\"L4 12\""), "svg.path_data", "L4", 0),
        ("", format!("{svg}    circle cx=12 cy=12 r=\"1em\""), "svg.value", "\"1em\"", 0),
        ("", format!("{svg}    circle cx=12 cy=12 r=-2"), "svg.value", "-2", 0),
        ("", format!("{svg}    circle cx=12 cy=12 r=1rem"), "svg.value", "1rem", 0),
        ("", format!("{svg}    circle cx=12 cy=12 r=10 fill=\"nocolor\""), "svg.value", "\"nocolor\"", 0),
        ("", format!("{svg}    polygon points=\"0 0 4\""), "svg.value", "\"0 0 4\"", 0),
        ("", format!("{svg}    circle cx=12 cy=12 r=10 fill-rule=odd"), "svg.value", "odd", 0),
        ("", format!("{svg}    circle cx=12 cy=12 r=10 transform=\"spin(4)\""), "svg.value", "\"spin(4)\"", 0),
        ("", format!("{svg}    circle cx=12 cy=12 r=10 rotate=\"x 45deg\""), "svg.value", "\"x 45deg\"", 0),
        // A stroke stretched by an uneven scale, at the part's tag.
        ("", format!("{svg}    circle cx=12 cy=12 r=10 stroke=#000000 scale=\"2 1\""), "svg.value", "circle", 0),
        // An infinity written as such is no number: a number past what the
        // scene holds is held instead (`numbers_past_what_the_scene_holds_are_held`).
        ("", format!("{svg}    circle cx=12 cy=12 r=\"inf\""), "svg.value", "\"inf\"", 0),
        ("", "  svg viewBox=\"0 0 NaN 24\" width=24\n    circle cx=12 cy=12 r=10".to_owned(), "svg.view_box", "\"0 0 NaN 24\"", 0),
        // The fourth `expanded`: the base's state and its action use three.
        ("", format!("{svg}    circle cx=12 cy=12 r=expanded"), "svg.not_written_out", "expanded", 3),
        (theme, format!("{svg}    circle cx=12 cy=12 r=10 fill=\"ink\""), "svg.not_written_out", "\"ink\"", 0),
        ("", format!("{svg}    if expanded\n      circle cx=12 cy=12 r=10"), "svg.not_written_out", "if", 0),
        ("", "  svg viewBox=\"0 0 24 24\"\n    circle cx=12 cy=12 r=10".to_owned(), "svg.size", "svg", 0),
        ("", "  svg width=24\n    circle cx=12 cy=12 r=10".to_owned(), "svg.size", "svg", 0),
        ("", "  svg width=\"50%\" height=24\n    circle cx=12 cy=12 r=10".to_owned(), "svg.size", "svg", 0),
        ("", "  svg width=32 height=32 padding-left=(expanded ? 8 : 0)\n    circle cx=12 cy=12 r=10".to_owned(), "svg.size", "svg", 0),
    ] {
        symbol_refused(tops, &format!("column\n{body}"), id, needle, nth);
    }
}

/// On a drawing's part, and on the paint and fit of its `svg`, a number
/// and `#` and hex are written bare and every other value in quotes. For
/// every kind of value a part takes, and the `svg`'s paint and fit, a
/// word written bare (one the attribute takes, one it does not, a token
/// of the theme of one color and, where a color goes, one of two) is
/// refused once, and the edit that quotes it is offered exactly when the
/// program with the value in quotes checks clean: then the refusal is
/// `value.unquoted`, and its edit writes that program.
///
/// Oracle: the coordinator's ruling for UNIV-7784 (a number or a hex
/// color bare, everything else quoted), the rule of #9734 that an edit
/// offered removes its refusal and never makes a wrong program, and the
/// checker run on the program written by hand in quotes.
#[test]
fn a_word_on_a_part_is_quoted_by_its_edit_exactly_when_quoting_draws_it() {
    let theme = "theme\n  brand = #f97316\n  ink = \"light-dark(#111111, #eeeeee)\"\n";
    let circle = "circle cx=12 cy=12 r=10";
    let stroked = "circle cx=12 cy=12 r=10 stroke=#000000";
    let line = "line x1=0 y1=0 x2=24 y2=24 stroke=#000000";
    let rect = "rect x=2 y=2 width=4 height=4";
    // The part's line before the attribute, or `svg` for the `svg`'s
    // own; the attribute; a word it takes; a word it does not take.
    let rows: &[(&str, &str, &str, &str)] = &[
        (circle, "fill", "none", "nocolor"),
        (circle, "stroke", "currentColor", "bogus"),
        (circle, "color", "red", "bogus"),
        (stroked, "stroke-width", "50%", "bogus"),
        (circle, "opacity", "50%", "bogus"),
        (circle, "fill-opacity", "50%", "bogus"),
        (stroked, "stroke-opacity", "50%", "bogus"),
        ("path d=\"M0 0 L4 4 L0 4 Z\"", "fill-rule", "evenodd", "bogus"),
        (line, "stroke-linecap", "round", "bogus"),
        (line, "stroke-linejoin", "bevel", "bogus"),
        (line, "stroke-miterlimit", "50%", "bogus"),
        (stroked, "stroke-dasharray", "none", "bogus"),
        (stroked, "stroke-dashoffset", "50%", "bogus"),
        (circle, "transform", "none", "bogus"),
        (rect, "rotate", "none", "bogus"),
        (rect, "scale", "50%", "bogus"),
        (rect, "translate", "50%", "bogus"),
        (rect, "transform-origin", "center", "bogus"),
        (rect, "transform-box", "fill-box", "bogus"),
        ("circle cy=12 r=10", "cx", "50%", "bogus"),
        ("circle cx=12 r=10", "cy", "50%", "bogus"),
        ("circle cx=12 cy=12", "r", "50%", "bogus"),
        ("ellipse cx=12 cy=12 ry=2", "rx", "50%", "bogus"),
        ("ellipse cx=12 cy=12 rx=2", "ry", "50%", "bogus"),
        ("rect y=2 width=4 height=4", "x", "50%", "bogus"),
        ("rect x=2 width=4 height=4", "y", "50%", "bogus"),
        ("rect x=2 y=2 height=4", "width", "50%", "bogus"),
        ("rect x=2 y=2 width=4", "height", "50%", "bogus"),
        ("line y1=0 x2=24 y2=24 stroke=#000000", "x1", "50%", "bogus"),
        ("line x1=0 x2=24 y2=24 stroke=#000000", "y1", "50%", "bogus"),
        ("line x1=0 y1=0 y2=24 stroke=#000000", "x2", "50%", "bogus"),
        ("line x1=0 y1=0 x2=24 stroke=#000000", "y2", "50%", "bogus"),
        ("path", "d", "none", "bogus"),
        ("polygon", "points", "none", "bogus"),
        ("svg", "fill", "none", "nocolor"),
        ("svg", "stroke", "currentColor", "bogus"),
        ("svg", "color", "red", "bogus"),
        ("svg", "stroke-width", "50%", "bogus"),
        ("svg", "opacity", "50%", "bogus"),
        ("svg", "fill-rule", "evenodd", "bogus"),
        ("svg", "stroke-linecap", "round", "bogus"),
        ("svg", "stroke-miterlimit", "50%", "bogus"),
        ("svg", "stroke-dasharray", "none", "bogus"),
        ("svg", "stroke-dashoffset", "50%", "bogus"),
        ("svg", "preserveAspectRatio", "none", "bogus"),
    ];
    let view = |before: &str, attribute: &str, value: &str| {
        if before == "svg" {
            format!("column\n  svg viewBox=\"0 0 24 24\" width=24 {attribute}={value}\n    {circle}")
        } else {
            format!("column\n  svg viewBox=\"0 0 24 24\" width=24\n    {before} {attribute}={value}")
        }
    };
    let mut offered = 0;
    for &(before, attribute, takes, not) in rows {
        let colored = matches!(attribute, "fill" | "stroke" | "color");
        let tokens: &[&str] = if colored { &["brand", "ink"] } else { &["brand"] };
        for word in [takes, not].iter().chain(tokens) {
            let bare = view(before, attribute, word);
            let quoted = view(before, attribute, &format!("\"{word}\""));
            let draws = symbol_refusals(theme, &quoted).is_empty();
            let refused = symbol_refusals(theme, &bare);
            let [refusal] = refused.as_slice() else { panic!("{bare}: one refusal, found {refused:#?}") };
            let edit = refusal.write.as_ref().filter(|edit| edit.text == format!("\"{word}\""));
            assert_eq!(edit.is_some(), draws, "{bare}: the edit is offered exactly when {quoted} checks clean: {refusal:#?}");
            if let Some(edit) = edit {
                offered += 1;
                assert_eq!(refusal.id, "value.unquoted", "{bare}: {refusal:#?}");
                let source = with_tops(theme, &bare);
                let (line, column) = place(&source, &format!(" {attribute}={word}"), 0);
                let value = (line, column + u32::try_from(attribute.len() + 2).unwrap());
                assert_eq!((edit.at.start.line, edit.at.start.column), value, "{bare}: the edit is made where the value is written");
            }
        }
    }
    assert!(offered > 0, "some bare words are quoted by their edit");
}

/// What a use of a component that is only a `symbol` does today with a
/// percent written at the use: it is taken, as the use's box's width,
/// with no refusal; the same `width=50%` written on the `symbol` itself
/// is refused (`symbol.size`) at the `width`.
///
/// Oracle: the ruling that a size written where a component is used sizes
/// its box and the `symbol` inside keeps its own, so the use's percent
/// asks nothing of the drawing; and the rule of `symbol.size`, a size the
/// compiler can work out to a number of points.
#[test]
fn a_percent_at_a_use_of_a_symbol_is_taken_and_on_the_symbol_is_refused() {
    let source = format!("{}\ncomponent Icon\n  view\n    symbol \"close\"\n", with_view("column\n  Icon width=\"50%\""));
    let found = check_in(&[("main.pr", &source)], &[], ICONS, "main").err().map(|refused| refused.refusals).unwrap_or_default();
    assert!(found.is_empty(), "a use's percent is its box's: {found:#?}");
    symbol_refused("", "column\n  symbol \"close\" width=\"50%\"", "symbol.size", "width", 0);
}

/// A side of a `symbol` written holds its padding and border, and the
/// drawing is scaled into what is left when the plan is made: a padding
/// or border on that side the compiler cannot work out is refused
/// (`symbol.size`), where it is written, or at the `class=` for a style's.
/// On a side not written, or across a side written, a padding worked out
/// as the view runs is taken: the engine sizes that side around the
/// drawing.
///
/// Oracle: every box's size holds its padding and border (`border-box`),
/// so `width=32` with 4 and 4 of padding and a border 2 wide leaves the
/// drawing 32 - 8 - 4 = 20, its square drawing as tall; and the brief's
/// 24 by 24 with no side written.
#[test]
fn a_symbol_s_written_side_takes_padding_the_compiler_can_work_out() {
    let running = "style Pad\n  padding-left=\"calc(env(safe-area-inset-left) + 4)\"\n";
    for (line, size) in [
        ("symbol \"close\" width=32 padding-left=4 padding-right=4 border-width=2", (20.0, 20.0)),
        ("symbol \"close\" padding-left=(expanded ? 0 : 8)", (24.0, 24.0)),
        ("symbol \"close\" height=32 padding-left=(expanded ? 0 : 8)", (32.0, 32.0)),
        ("symbol \"close\" width=32 padding-top=(expanded ? 0 : 8)", (32.0, 32.0)),
    ] {
        assert_eq!(symbol_box("", &format!("column\n  {line}")), size, "{line}");
    }
    assert_eq!(symbol_box(running, "column\n  symbol \"close\" class=Pad"), (24.0, 24.0));
    let stays = |side: &str, what: &str| {
        format!("A `symbol` with a `{side}` takes {what} the compiler can work out. Take the `{side}` off and the icon stays 24 points with the {what} around it, or write the {what} as a number.")
    };
    let keeps = |side: &str, what: &str| {
        format!("A `symbol` with a `{side}` takes {what} the compiler can work out. Take the `{side}` off and the icon keeps its own size with the {what} around it, or write the {what} as a number.")
    };
    for (tops, line, needle, message) in [
        ("", "symbol \"close\" width=32 padding-left=(expanded ? 0 : 8)", "padding-left", stays("width", "padding")),
        ("", "symbol \"close\" width=32 padding-right=\"10%\"", "padding-right", stays("width", "padding")),
        ("", "symbol \"close\" height=32 padding-bottom=(expanded ? 0 : 8)", "padding-bottom", stays("height", "padding")),
        ("", "symbol \"close\" height=32 border-width=(expanded ? 0 : 2)", "border-width", stays("height", "border")),
        // The other side written: the icon follows it with this one off.
        ("", "symbol \"close\" width=32 height=32 padding-left=(expanded ? 0 : 8)", "padding-left", keeps("width", "padding")),
        ("", "symbol \"close\" width=32 height=32 padding-top=(expanded ? 0 : 8)", "padding-top", keeps("height", "padding")),
        ("", "symbol \"close\" width=32 height=32 border-width=(expanded ? 0 : 2)", "border-width", keeps("width", "border")),
        (running, "symbol \"close\" width=32 class=Pad", "class", stays("width", "padding")),
        ("", "symbol \"close\" width=\"50%\"", "width", "A `symbol`'s `width` is a number of points the compiler can work out.".to_string()),
    ] {
        let refusal = symbol_refused(tops, &format!("column\n  {line}"), "symbol.size", needle, 0);
        assert_eq!(refusal.message, message, "{line}");
    }
}

/// A `symbol`'s box is limited as CSS limits a box, its `max-` first and
/// its `min-` winning, by each limit the compiler works out to a number,
/// and the drawing has the box as limited, whole: a side not written
/// follows the one a limit moved, as a square of 24 with neither written.
/// A limit known only as the view runs is refused (`symbol.size`), and a
/// limit holds its padding and border as a side written does.
///
/// Oracle: CSS Sizing 3 and CSS 2.1 10.4, a used size is its `max-`
/// limit, then its `min-` (so 10 limited to at least 20 and at most 15
/// is 20); every box's size holds its padding (`border-box`), so 24 + 2 +
/// 2 limited to 20 leaves the drawing 16; and Lucide's `x` is square.
#[test]
fn a_symbol_s_box_takes_the_limits_the_compiler_can_work_out() {
    for (line, size) in [
        ("symbol \"close\" width=48 max-width=24", (24.0, 24.0)),
        ("symbol \"close\" max-height=12", (12.0, 12.0)),
        ("symbol \"close\" min-width=48", (48.0, 48.0)),
        ("symbol \"close\" width=10 min-width=20 max-width=15", (20.0, 20.0)),
        ("symbol \"close\" width=48 height=48 max-width=24", (24.0, 48.0)),
        ("symbol \"close\" height=40 max-width=20", (20.0, 40.0)),
        ("symbol \"close\" max-width=20 padding-left=2 padding-right=2", (16.0, 16.0)),
    ] {
        assert_eq!(symbol_box("", &format!("column\n  {line}")), size, "{line}");
    }
    let stays = "A `symbol` with a `max-width` takes padding the compiler can work out. Take the `max-width` off and the icon stays 24 points with the padding around it, or write the padding as a number.";
    for (line, needle, message) in [
        ("symbol \"close\" max-width=\"50%\"", "max-width", "A `symbol`'s `max-width` is a number of points the compiler can work out, such as `max-width=24`."),
        ("symbol \"close\" min-width=\"50%\"", "min-width", "A `symbol`'s `min-width` is a number of points the compiler can work out, such as `min-width=24`."),
        ("symbol \"close\" max-height=\"50%\"", "max-height", "A `symbol`'s `max-height` is a number of points the compiler can work out, such as `max-height=24`."),
        ("symbol \"close\" min-height=(expanded ? 0 : 8)", "min-height", "A `symbol`'s `min-height` is a number of points the compiler can work out, such as `min-height=24`."),
        ("symbol \"close\" max-width=32 padding-left=(expanded ? 0 : 8)", "padding-left", stays),
    ] {
        let refusal = symbol_refused("", &format!("column\n  {line}"), "symbol.size", needle, 0);
        assert_eq!(refusal.message, message, "{line}");
    }
}

/// A `button` that shows only a `symbol` is named by a `label` on the
/// button or on the symbol, which a screen reader reads as an image named
/// by its label; with neither it has no words (`button.unnamed`), refused
/// at its tag, and its fix says both.
///
/// Oracle: `label`, the words a screen reader says, and the
/// rule of `button.unnamed`: a button is named by its label or by what it
/// shows, a `symbol` with a `label` among it.
#[test]
fn a_button_that_shows_only_a_symbol_is_named_by_a_label() {
    let refusal = symbol_refused("", "column\n  button press=expand\n    symbol \"close\"", "button.unnamed", "button", 0);
    assert!(refusal.fix.starts_with("Give it `label=") && refusal.fix.contains("give the `symbol` beneath it `label="), "{refusal:#?}");
    assert!(!refusal.fix.contains("put a `text`"), "{refusal:#?}");
    for view in [
        "column\n  button press=expand label=\"Close\"\n    symbol \"close\"",
        "column\n  button press=expand\n    symbol \"close\" label=\"Close\"",
    ] {
        let found = symbol_refusals("", view);
        assert!(found.is_empty(), "{view}: {found:#?}");
    }
}

/// The message a bare name that is none is refused with
/// (`symbol.unknown`), at the name.
fn bare_refusal(name: &str) -> String {
    let quoted = format!("\"{name}\"");
    symbol_refused("", &format!("column\n  symbol {quoted}"), "symbol.unknown", &quoted, 0).message
}

/// A bare name written another way is refused with the bare name it reads
/// as, lowercased with `.`, `_` and spaces read as `-`.
///
/// Oracle: UNIV-7325's table, step 1: `chevron.right` is `chevron-right`.
#[test]
fn a_bare_name_written_with_dots_offers_the_name_it_reads_as() {
    assert_eq!(bare_refusal("chevron.right"), "No icon is named `chevron.right`. The nearest is `chevron-right`.");
    assert_eq!(bare_refusal("Chevron_Right"), "No icon is named `Chevron_Right`. The nearest is `chevron-right`.");
}

/// A bare name with a filled or outlined icon's ending is refused with
/// the bare name without it.
///
/// Oracle: UNIV-7325's table, step 2: `heart.fill` is `heart`.
#[test]
fn a_bare_name_with_a_fill_ending_offers_the_name_without_it() {
    assert_eq!(bare_refusal("heart.fill"), "No icon is named `heart.fill`. The nearest is `heart`.");
    assert_eq!(bare_refusal("star-outlined"), "No icon is named `star-outlined`. The nearest is `star`.");
}

/// The name of the drawing a bare name stands for is refused with that
/// bare name.
///
/// Oracle: UNIV-7325's table, step 3, from `SYMBOL_NAMES`' second column:
/// `x` is `close`, `plus` is `add`, `trash-2` is `delete`.
#[test]
fn a_drawing_s_name_offers_the_bare_name_that_stands_for_it() {
    for (name, bare) in [("x", "close"), ("plus", "add"), ("trash-2", "delete")] {
        assert_eq!(bare_refusal(name), format!("No icon is named `{name}`. The nearest is `{bare}`."));
    }
}

/// Another spelling of a bare name is refused with that bare name.
///
/// Oracle: UNIV-7325's table, step 4: `xmark` is `close`, `gear` is
/// `settings`, `magnifyingglass` is `search`.
#[test]
fn another_spelling_offers_the_bare_name_it_spells() {
    for (name, bare) in [("xmark", "close"), ("gear", "settings"), ("magnifyingglass", "search")] {
        assert_eq!(bare_refusal(name), format!("No icon is named `{name}`. The nearest is `{bare}`."));
    }
}

/// The steps combine: a spelling with dots and a fill ending is read
/// with `-`, its ending taken off, then as another spelling.
///
/// Oracle: UNIV-7325's table: `xmark.circle.fill` is `close-circle`.
#[test]
fn a_spelling_with_dots_and_a_fill_ending_offers_its_bare_name() {
    assert_eq!(bare_refusal("xmark.circle.fill"), "No icon is named `xmark.circle.fill`. The nearest is `close-circle`.");
}

/// Every bare name the table of other spellings offers is one of the
/// language's bare names.
///
/// Oracle: the language's 69 bare names, `SYMBOL_NAMES`.
#[test]
fn every_spelling_offers_a_bare_name() {
    use primer_compile::words::{SYMBOL_NAMES, SYMBOL_SPELLINGS};
    assert_eq!(SYMBOL_NAMES.len(), 69, "the language's bare names");
    for (bare, _) in SYMBOL_SPELLINGS {
        assert!(SYMBOL_NAMES.iter().any(|(name, _)| name == bare), "`{bare}` is a bare name");
    }
}

/// No other spelling is itself a bare name, the drawing a different bare
/// name stands for, or the spelling of two bare names: each reads as one
/// bare name, and only by the table.
///
/// Oracle: UNIV-7325's table and the language's bare names, `SYMBOL_NAMES`.
#[test]
fn no_spelling_is_a_bare_name_a_drawing_or_twice_given() {
    use primer_compile::words::{SYMBOL_NAMES, SYMBOL_SPELLINGS};
    let mut seen: Vec<&str> = Vec::new();
    for (bare, spellings) in SYMBOL_SPELLINGS {
        for spelling in *spellings {
            assert!(!SYMBOL_NAMES.iter().any(|(name, _)| name == spelling), "`{spelling}` is a bare name");
            assert!(!SYMBOL_NAMES.iter().any(|(name, drawn)| drawn == spelling && name != bare), "`{spelling}` is another bare name's drawing");
            assert!(!seen.contains(spelling), "`{spelling}` is given twice");
            seen.push(*spelling);
        }
    }
}

/// An explicit empty placeholder `image ""` compiles cleanly with no folder
/// assets, emits a valid scene without referencing missing assets, and maps
/// its `"file"` look entry for the inspector; bare `image` without quotes stays
/// refused (`image.source`).
#[test]
fn empty_placeholder_image_compiles_emits_scene_and_maps_file_look() {
    let source = with_view("column\n  image \"\" width=260 height=160");
    let checked = check_in(&[("main.pr", &source)], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("expected `image \"\"` to check cleanly:\n{}", refused.text(&[("main.pr", &source)])));
    let home = checked.components.iter().find(|c| c.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("column") };
    let Some(ViewNode::Element(image)) = column.children.first() else { panic!("image") };
    assert!(image.picture.is_none());
    assert!(image.picture_placeholder);

    let host = primer_compile::emit_for_host(&checked, &[("main.pr", &source)], &Header { app: "app", experience: "placeholder", version: 1 })
        .expect("emit_for_host should succeed for `image \"\"`");
    assert!(host.scene.assets.is_empty(), "placeholder image must not emit missing assets: {:?}", host.scene.assets);
    assert!(!host.plan.tables().elements.is_empty(), "placeholder image must emit element descriptions");
    assert!(!host.plan.tables().element_objects.is_empty(), "placeholder image must emit element objects");
    let map_home = host.map.components.iter().find(|c| c.name == "Home").expect("Home in map");
    let map_image = map_home.elements.iter().find(|e| e.tag == "image").expect("image in map");
    assert!(
        map_image.looks.iter().any(|look| look.property == "file"),
        "expected `\"file\"` look entry on placeholder `image \"\"`: {:?}",
        map_image.looks
    );

    // Explicit background-color on `image ""` also compiles and emits cleanly.
    let styled = with_view("column\n  image \"\" width=260 height=160 background-color=\"#222222\"");
    let checked_styled = check_in(&[("main.pr", &styled)], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("expected styled `image \"\"` to check cleanly:\n{}", refused.text(&[("main.pr", &styled)])));
    primer_compile::emit_for_host(&checked_styled, &[("main.pr", &styled)], &Header { app: "app", experience: "placeholder", version: 1 })
        .expect("emit_for_host should succeed for styled `image \"\"`");

    // Bare `image` without quoted text remains refused.
    refused_beside("column\n  image width=320", &[], "image.source", "image", 0);
}
