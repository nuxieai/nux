//! Refusal checks for the `lengths` family.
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
/// A token of the theme is written in quotes where a property takes a
/// color. Each side of a choice between values written out that is a
/// token written bare is refused where it is written (`value.unquoted`),
/// with the edit that quotes it, on every property that takes a color;
/// with each edit in place the program compiles. A bare word there that
/// is no token is none of the theme's (`enum.not_member`), with the edit
/// to the token spelled near it. A token read as a value, in a derive or
/// beside a side that reads a state, is refused as a name nothing in
/// reach has (`name.unknown`), with the place's own fix.
///
/// Oracle: the ruling that a token is written in quotes where a property
/// takes a color and is no value an expression reads (UNIV-7611), and
/// following each edit gives a program that compiles.
#[test]
fn a_theme_color_is_written_in_quotes_where_a_property_takes_a_color() {
    let theme = "theme\n  rose = #e11d48\n  quiet = #6b7280\n\n";
    let at = |source: &str, needle: &str, nth: usize, refusal: &Refusal| {
        assert_eq!((refusal.at.start.line, refusal.at.start.column), place(source, needle, nth), "{refusal:#?}");
    };
    let edit = |refusal: &Refusal| refusal.write.as_ref().map(|edit| edit.text.clone());

    // Each bare token of a choice, on each property that takes a color.
    for property in ["color", "background-color", "border-color"] {
        let line = format!("column\n  box {property}=(expanded ? rose : quiet)\n    text \"Like\"");
        let source = format!("{theme}{}", with_view(&line));
        let found = refusals_of(&[("main.pr", &source)]);
        let [rose, quiet] = found.as_slice() else { panic!("{found:#?}") };
        for (refusal, needle) in [(rose, "rose"), (quiet, "quiet")] {
            assert_eq!(refusal.id, "value.unquoted", "{refusal:#?}");
            at(&source, needle, 1, refusal);
            assert_eq!(edit(refusal), Some(format!("\"{needle}\"")), "{refusal:#?}");
        }
        let fixed = source.replacen("(expanded ? rose : quiet)", "(expanded ? \"rose\" : \"quiet\")", 1);
        support::clean(&[("main.pr", fixed.as_str())], "main");
    }

    // A word that is no token.
    let source = format!("{theme}{}", with_view("column\n  text \"Like\" color=(expanded ? rosy : quiet)"));
    let found = refusals_of(&[("main.pr", &source)]);
    let rosy = found.iter().find(|refusal| refusal.id == "enum.not_member").unwrap_or_else(|| panic!("{found:#?}"));
    at(&source, "rosy", 0, rosy);
    assert_eq!(edit(rosy), Some("\"rose\"".to_string()), "{rosy:#?}");

    // A token read as a value.
    for (view, tops) in [
        ("column\n  text \"Like\"", "  derive tint = rose\n"),
        ("column\n  text \"Like\" color=(expanded ? rose : quiet)", "  state quiet = \"#00ff00\"\n"),
    ] {
        let source = format!("{theme}{}", with_view(view).replacen("  state expanded = false\n", &format!("  state expanded = false\n{tops}"), 1));
        let found = refusals_of(&[("main.pr", &source)]);
        let [rose] = found.as_slice() else { panic!("{found:#?}") };
        assert_eq!((rose.id, rose.written), ("name.unknown", Some(refusals::Written::ThemeColorRead)), "{rose:#?}");
        at(&source, "rose", 1, rose);
    }
}

/// `BASE` with a theme of `tokens`, each a line, and a view of `view`.
fn themed(tokens: &str, view: &str) -> String {
    format!("theme\n{tokens}\n{BASE}  view\n{view}")
}

/// The colors the token `name` holds in a program that checks clean.
fn token_colors(source: &str, name: &str) -> primer_compile::checked::Colors {
    let checked = check(&[("main.pr", source)], "main").unwrap_or_else(|refused| panic!("{refused:#?}"));
    checked.tokens.iter().find(|token| token.name.text == name).map(|token| token.colors.clone()).expect("the token")
}

/// `light-dark(light, dark)` is one color with two values wherever a
/// color is written: on a tag, in a style, and as a token's value. A side
/// may be a token, whose own side it takes, or another `light-dark()`,
/// whose light side is taken in light and whose dark side in dark; two
/// sides of one color are one value.
///
/// Oracle: CSS Color 5, `light-dark()`: two colors, the first used in
/// light and the second in dark; a `light-dark()` inside another resolves
/// to its own side.
#[test]
fn light_dark_is_one_color_on_a_tag_in_a_style_and_as_a_token() {
    for in_style in [false, true] {
        assert_eq!(look_outcome("color", "\"light-dark(#f6f8f7, #0d1214)\"", in_style), Ok("#f6f8f7 #0d1214".to_string()), "in a style: {in_style}");
        assert_eq!(look_outcome("background-color", "\"light-dark(ink, #222222)\"", in_style), Ok("#111111 #222222".to_string()), "a token's side");
        assert_eq!(
            look_outcome("border-color", "\"light-dark(light-dark(#111111, #222222), light-dark(#333333, #444444))\"", in_style),
            Ok("#111111 #444444".to_string()),
            "nested"
        );
        assert_eq!(look_outcome("color", "\"light-dark(#ABCDEF, #abcdef)\"", in_style), Ok("#ABCDEF".to_string()), "the same color twice is one");
    }
    let token = themed("  ink = \"light-dark(#111111, #eeeeee)\"\n", "    text \"Hi\" color=\"ink\"\n");
    assert_eq!(token_colors(&token, "ink"), primer_compile::checked::Colors { light: "#111111".to_string(), dark: Some("#eeeeee".to_string()) });
    let nested = themed("  ink = \"light-dark(light-dark(#111111, #222222), light-dark(#333333, #444444))\"\n", "    text \"Hi\" color=\"ink\"\n");
    assert_eq!(token_colors(&nested, "ink"), primer_compile::checked::Colors { light: "#111111".to_string(), dark: Some("#444444".to_string()) });
    let one = themed("  ink = #111111\n  same = \"light-dark(#111111, #111111)\"\n", "    text \"Hi\" color=\"same\"\n");
    assert_eq!(token_colors(&one, "same"), primer_compile::checked::Colors { light: "#111111".to_string(), dark: None });
    clean(&[("main.pr", token.as_str())]);
    clean(&[("main.pr", nested.as_str())]);
}

/// `light-dark()` takes two colors, each `#` and hex digits, a token or
/// another `light-dark()`, and is written only where a color goes, as the
/// whole of its value.
#[test]
fn light_dark_written_wrong() {
    for value in ["\"light-dark(#111111)\"", "\"light-dark(#111111, #222222, #333333)\"", "\"light-dark(#111111, 4)\"", "\"light-dark(#111111, nothing)\"", "\"light-dark(#111111, dark=#222222)\""] {
        let outcome = look_outcome("color", value, false).expect_err(value);
        assert!(outcome.iter().all(|(id, _)| id == "color.light_dark"), "{value}: {outcome:?}");
    }
    let width = look_outcome("width", "\"light-dark(#111111, #222222)\"", false).expect_err("a width");
    assert!(width.iter().all(|(id, _)| id == "style.value"), "{width:?}");
    refused(&with_derive("light-dark(#111111, #222222)"), "color.light_dark", "light-dark");
    // A token's value is read by the reader: one color, or two.
    for value in ["light-dark(#111111)", "light-dark(#111111, ink)"] {
        let source = themed(&format!("  ink = #111111\n  two = \"{value}\"\n"), "    text \"Hi\" color=\"ink\"\n");
        refused(&source, "syntax.expected", if value.ends_with("ink)") { "ink)" } else { "light-dark" });
    }
}

/// The word `dark` after a token's color is not a form: refused where the
/// two colors are written, with `light-dark()` of the same two, quoted,
/// as its edit, which checks clean.
#[test]
fn the_dark_word_is_refused_with_light_dark_as_its_edit() {
    let source = themed("  ink = #432D25 dark #F3E9E0\n", "    text \"Hi\" color=\"ink\"\n");
    refused(&source, "color.dark_word", "#432D25 dark #F3E9E0");
    let refusals = refusals_of(&[("main.pr", source.as_str())]);
    let [refusal] = &refusals[..] else { panic!("one refusal: {refusals:#?}") };
    let edit = refusal.write.as_ref().expect("an edit");
    assert_eq!(edit.text, "\"light-dark(#432D25, #F3E9E0)\"");
    let fixed = applied(&source, &edit.at, &edit.text);
    clean(&[("main.pr", fixed.as_str())]);
    assert_eq!(token_colors(&fixed, "ink"), primer_compile::checked::Colors { light: "#432D25".to_string(), dark: Some("#F3E9E0".to_string()) });
}

/// The scheme `color-scheme` fixes on a checked element: `"light"` or
/// `"dark"`, or none.
fn scheme_of(source: &str) -> Option<primer_compile::checked::Scheme> {
    let checked = check(&[("main.pr", source)], "main").unwrap_or_else(|refused| panic!("{refused:#?}"));
    let home = checked.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
    column.scheme
}

/// `color-scheme` takes `"light"` or `"dark"`, written out in quotes, on an
/// element or a component use (including above a component use); either
/// written bare, any other word, or a value worked out is refused; in a style
/// it is an attribute of a tag.
#[test]
fn color_scheme_is_a_word_on_an_element_or_use() {
    use primer_compile::checked::Scheme;
    let view = |value: &str| format!("    column color-scheme={value}\n      text \"Hi\" color=\"light-dark(#111111, #eeeeee)\"\n");
    assert_eq!(scheme_of(&themed("  ink = #111111\n", &view("\"dark\""))), Some(Scheme::Dark));
    assert_eq!(scheme_of(&themed("  ink = #111111\n", &view("\"light\""))), Some(Scheme::Light));
    assert_eq!(scheme_of(&themed("  ink = #111111\n", "    column\n")), None);
    for value in ["normal", "auto", "\"light dark\""] {
        refused(&themed("  ink = #111111\n", &view(value)), "enum.not_member", value);
    }
    refused(&themed("  ink = #111111\n", &view("dark")), "value.unquoted", "dark\n");
    refused(&themed("  ink = #111111\n", &view("`dark`")), "color_scheme.value", "`dark`");
    // A component used beneath it, directly or under an `if`, or on the use
    // itself, is accepted and inherits the scheme.
    let badge = "\ncomponent Badge\n  view\n    text \"New\" color=\"light-dark(#111111, #eeeeee)\"\n";
    let above = format!("{}{badge}", themed("  ink = #111111\n", "    column color-scheme=\"dark\"\n      row\n        Badge\n"));
    clean(&[("main.pr", above.as_str())]);
    let under_if = format!("theme\n  ink = #111111\n\n{BASE}  state on = true\n  view\n    column color-scheme=\"dark\"\n      if on\n        Badge\n{badge}");
    clean(&[("main.pr", under_if.as_str())]);
    let on_use = format!("{}{badge}", themed("  ink = #111111\n", "    column\n      Badge color-scheme=\"dark\"\n"));
    clean(&[("main.pr", on_use.as_str())]);
    let own_root = format!(
        "{}\ncomponent Badge\n  view\n    text \"New\" color=\"light-dark(#111111, #eeeeee)\" color-scheme=\"dark\"\n",
        themed("  ink = #111111\n", "    column\n      Badge\n")
    );
    clean(&[("main.pr", own_root.as_str())]);
    let styled = format!("theme\n  ink = #111111\n\nstyle S\n  color-scheme=\"dark\"\n\n{BASE}  view\n    column class=S\n");
    refused(&styled, "style.unknown_property", "color-scheme");
}

/// What `source` gives each longhand of `property` on its first element
/// under `Home`'s view (its `column`, or the use it holds), in the order
/// top, right, bottom, left, with no span: a number, a percent, or a length
/// the machine works out; `none` for a longhand it does not give.
fn longhands_of(source: &str, property: &str, use_of: Option<&str>) -> Vec<String> {
    use primer_compile::checked::{ExprKind, Shown};
    let checked = check(&[("main.pr", source)], "main").unwrap_or_else(|refused| panic!("{refused:#?}"));
    let home = checked.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
    let attributes = match use_of {
        Some(name) => match column.children.first() {
            Some(ViewNode::Use(used)) if used.name.text == name => &used.attributes,
            other => panic!("a use of {name}: {other:?}"),
        },
        None => &column.attributes,
    };
    assert!(attributes.iter().all(|attribute| attribute.name.text != property), "the shorthand is placed as its longhands: {attributes:#?}");
    let said = |shown: &Shown| match shown {
        Shown::Fixed(expr) => match &expr.kind {
            ExprKind::Number(number) => format!("{number}"),
            other => format!("fixed {other:?}"),
        },
        Shown::Percent(percent) => format!("{percent}%"),
        other => format!("{other:?}"),
    };
    ["top", "right", "bottom", "left"]
        .iter()
        .map(|side| {
            let name = format!("{property}-{side}");
            let found: Vec<_> = attributes.iter().filter(|attribute| attribute.name.text == name).collect();
            match found[..] {
                [] => "none".to_string(),
                [one] => match &one.disabled {
                    Some(disabled) => format!("{} disabled {}", said(&one.value), said(disabled)),
                    None => said(&one.value),
                },
                _ => panic!("`{name}` placed twice: {found:#?}"),
            }
        })
        .collect()
}

/// `env(safe-area-inset-..)` and `calc()` over it are a length the
/// machine works out, wherever a length is written: on a tag, in a style,
/// quoted alone; with `+`, `-`, `*` and `/` by a number on either side of
/// `*`, a `-` before it, and `calc()` inside `calc()`. A part that reads no
/// inset is worked out.
///
/// Oracle: CSS Values 4, `calc()`: `+` and `-` between lengths, `*` by a
/// number on either side, `/` by a number; nested `calc()` is its value;
/// and CSS Environment Variables: `env(safe-area-inset-top)`, `-right`,
/// `-bottom` and `-left`, each a length.
#[test]
fn env_and_calc_are_a_length_the_machine_works_out() {
    let cases = [
        ("padding-top", "\"env(safe-area-inset-top)\"", "Length(Inset(Top))"),
        ("padding-top", "\"calc(env(safe-area-inset-top) + 16)\"", "Length(Add(Inset(Top), Points(16.0)))"),
        ("padding-bottom", "\"calc(env(safe-area-inset-bottom) - 8)\"", "Length(Subtract(Inset(Bottom), Points(8.0)))"),
        ("width", "\"calc(env(safe-area-inset-left) * 2)\"", "Length(Multiply(Inset(Left), 2.0))"),
        ("width", "\"calc(2 * env(safe-area-inset-left))\"", "Length(Multiply(Inset(Left), 2.0))"),
        ("margin-right", "\"calc(env(safe-area-inset-right) / 2)\"", "Length(Divide(Inset(Right), 2.0))"),
        ("margin-top", "\"calc(-env(safe-area-inset-top))\"", "Length(Multiply(Inset(Top), -1.0))"),
        ("padding-top", "\"calc(calc(env(safe-area-inset-top) + 8) * 2)\"", "Length(Multiply(Add(Inset(Top), Points(8.0)), 2.0))"),
        ("padding-top", "\"calc(env(safe-area-inset-top) + (4 + 4))\"", "Length(Add(Inset(Top), Points(8.0)))"),
        ("gap", "\"calc(env(safe-area-inset-bottom) / 2 + 4)\"", "Length(Add(Divide(Inset(Bottom), 2.0), Points(4.0)))"),
    ];
    for in_style in [false, true] {
        for (property, value, expected) in cases {
            assert_eq!(look_outcome(property, value, in_style), Ok(expected.to_string()), "{property}={value}, in a style: {in_style}");
        }
    }
}

/// A `calc()` that reads no inset is the number it gives, read as that
/// number written out is: the same value, or the same refusal.
///
/// Oracle: CSS Values 4: a `calc()` of numbers alone is its number.
#[test]
fn a_calc_of_numbers_is_the_number_it_gives() {
    let same = [
        ("padding-top", "\"calc(8 * 2 + 4)\"", "20"),
        ("padding-top", "\"calc(12 / 2)\"", "6"),
        ("padding-top", "\"calc(-(2) + 6)\"", "4"),
        ("width", "\"calc(calc(10 - 4) * 3)\"", "18"),
        ("padding", "\"calc(12 / 2) 4\"", "\"6 4\""),
        ("margin", "\"calc(0 - 8) calc(2 * 2)\"", "\"-8 4\""),
    ];
    for in_style in [false, true] {
        for (property, worked, plain) in same {
            let (worked_out, written) = (look_outcome(property, worked, in_style), look_outcome(property, plain, in_style));
            assert!(written.is_ok(), "{property}={plain}: {written:?}");
            assert_eq!(worked_out, written, "{property}={worked} is {property}={plain}, in a style: {in_style}");
        }
        // Below 0 where a length is at least 0: refused as the number is.
        let below = look_outcome("padding-top", "\"calc(4 - 8)\"", in_style).expect_err("below 0");
        assert!(below.iter().all(|(id, _)| id == "style.value"), "{below:?}");
    }
}

/// A quoted list of sides where a side reads an inset is placed as its
/// four longhands, each side as CSS reads one to four, each a number or a
/// length worked out on its own; on a tag, in a style, under a style
/// chosen as the view runs, and on a use's margin. A longhand placed after
/// it replaces its side, as a later declaration does in CSS.
#[test]
fn a_quoted_side_that_reads_an_inset_is_its_own_longhand() {
    let top = "Length(Add(Inset(Top), Points(64.0)))";
    let right = "Length(Add(Inset(Right), Points(24.0)))";
    let bottom = "Length(Add(Inset(Bottom), Points(34.0)))";
    let left = "Length(Add(Inset(Left), Points(24.0)))";
    // Stillwater's page: every side reads its inset.
    let page = "\"calc(env(safe-area-inset-top) + 64) calc(env(safe-area-inset-right) + 24) calc(env(safe-area-inset-bottom) + 34) calc(env(safe-area-inset-left) + 24)\"";
    for in_style in [false, true] {
        let source = looked("padding", page, in_style);
        assert_eq!(longhands_of(&source, "padding", None), [top, right, bottom, left], "in a style: {in_style}");
    }
    let three = looked("padding", "\"calc(env(safe-area-inset-top) + 64) 24 calc(env(safe-area-inset-bottom) + 34)\"", false);
    assert_eq!(longhands_of(&three, "padding", None), [top, "24", bottom, "24"], "three parts");
    let two = looked("padding", "\"calc(env(safe-area-inset-top) + 64) 10%\"", false);
    assert_eq!(longhands_of(&two, "padding", None), [top, "10%", top, "10%"], "two parts");
    let four = looked("margin", "\"1 calc(env(safe-area-inset-right) + 2) 3 -4\"", false);
    assert_eq!(longhands_of(&four, "margin", None), ["1", "Length(Add(Inset(Right), Points(2.0)))", "3", "-4"], "four parts");
    // Placed after it, a longhand replaces its side; placed before, its side
    // replaces the longhand.
    let after = format!("theme\n  ink = #111111\n\n{BASE}  view\n    column padding={page} padding-top=12\n");
    assert_eq!(longhands_of(&after, "padding", None), ["12", right, bottom, left], "own, after");
    let before = format!("theme\n  ink = #111111\n\n{BASE}  view\n    column padding-top=12 padding={page}\n");
    assert_eq!(longhands_of(&before, "padding", None), [top, right, bottom, left], "own, before");
    let styled = format!("theme\n  ink = #111111\n\nstyle S\n  padding-top=12\n\n{BASE}  view\n    column class=S padding={page}\n");
    assert_eq!(longhands_of(&styled, "padding", None), [top, right, bottom, left], "the element's own over its style's");
    // A style chosen as the view runs: each side one value, choosing where
    // the styles do not agree.
    let chosen = format!(
        "style Roomy\n  padding={page}\nstyle Tight\n  padding=8\n\n{}  state on = true\n  view\n    column class=(on ? Roomy : Tight)\n",
        BASE
    );
    let sides = longhands_of(&chosen, "padding", None);
    assert!(sides[0].starts_with("Chosen") && sides[0].contains(top) && sides[0].contains("Number(8.0)"), "{sides:?}");
    assert!(sides[1].starts_with("Chosen") && sides[1].contains(right) && sides[1].contains("Number(8.0)"), "{sides:?}");
    assert!(sides[3].starts_with("Chosen") && sides[3].contains(left) && sides[3].contains("Number(8.0)"), "{sides:?}");
    // A use's margin.
    let used = format!("{BASE}  view\n    column\n      Tile margin=\"calc(env(safe-area-inset-top) * 2) 0\"\n\ncomponent Tile\n  view\n    column\n");
    let doubled = "Length(Multiply(Inset(Top), 2.0))";
    assert_eq!(longhands_of(&used, "margin", Some("Tile")), [doubled, "0", doubled, "0"], "a use's margin");
    clean(&[("main.pr", used.as_str())]);
}

/// A property of sides that reads an inset is placed as its longhands
/// before a style's parts and choices are worked out: a longhand that a
/// `:disabled` part or the other style of a choice gives changes its one
/// side where it holds, and the shorthand's sides hold everywhere else.
/// Written in either order, in a part, a choice or one style, the later
/// declaration of a side wins.
///
/// Oracle: CSS Cascade 4: a shorthand sets each of its longhands; a
/// declaration applies only while its rule matches, and over the same
/// longhand of equal weight the later one wins. So `padding: env(..) 24`
/// with `padding-top: 0` while disabled keeps the inset at the top while
/// enabled.
#[test]
fn a_part_or_a_choice_over_a_side_that_reads_an_inset_keeps_every_other_value() {
    let top = "Length(Add(Inset(Top), Points(8.0)))";
    let pad = "\"calc(env(safe-area-inset-top) + 8) 24\"";
    let button = |styles: &str, class: &str| {
        format!("theme\n  ink = #111111\n\n{styles}\n{BASE}  state busy = false\n  view\n    button class={class} disabled=busy press=close\n      text \"Go\"\n")
    };
    // The shorthand in the look, a longhand while disabled: enabled, the
    // inset holds at the top.
    let part = button(&format!("style Pad\n  padding={pad}\n  :disabled\n    padding-top=0\n"), "Pad");
    assert_eq!(longhands_of(&part, "padding", None), [format!("{top} disabled 0").as_str(), "24", top, "24"], "a longhand while disabled");
    clean(&[("main.pr", part.as_str())]);
    // The other way round: a longhand in the look, the shorthand while
    // disabled.
    let reversed = button(&format!("style Pad\n  padding-top=8\n  :disabled\n    padding={pad}\n"), "Pad");
    assert_eq!(
        longhands_of(&reversed, "padding", None),
        [format!("8 disabled {top}"), "Unset disabled 24".to_string(), format!("Unset disabled {top}"), "Unset disabled 24".to_string()],
        "the shorthand while disabled"
    );
    clean(&[("main.pr", reversed.as_str())]);
    // A choice of styles, one giving the shorthand and the other one
    // longhand, in each order: each side chooses between the two.
    for (then, otherwise) in [("Roomy", "Tight"), ("Tight", "Roomy")] {
        let chosen = format!(
            "style Roomy\n  padding={pad}\nstyle Tight\n  padding-top=12\n\n{BASE}  state on = true\n  view\n    column class=(on ? {then} : {otherwise})\n"
        );
        let sides = longhands_of(&chosen, "padding", None);
        assert!(sides[0].starts_with("Chosen") && sides[0].contains(top) && sides[0].contains("Number(12.0)"), "{then} first: {sides:?}");
        assert!(sides[1].starts_with("Chosen") && sides[1].contains("Number(24.0)") && sides[1].contains("Unset"), "{then} first: {sides:?}");
        clean(&[("main.pr", chosen.as_str())]);
    }
    // In one style, and in a style and the one it starts from, the side
    // written later wins.
    let one = |rows: &str| format!("style Pad\n{rows}\n{BASE}  view\n    column class=Pad\n");
    assert_eq!(longhands_of(&one(&format!("  padding={pad}\n  padding-top=12\n")), "padding", None), ["12", "24", top, "24"], "the longhand after");
    assert_eq!(longhands_of(&one(&format!("  padding-top=12\n  padding={pad}\n")), "padding", None), [top, "24", top, "24"], "the shorthand after");
    let from = |base: &str, own: &str| format!("style Base\n{base}\nstyle Pad from Base\n{own}\n{BASE}  view\n    column class=Pad\n");
    assert_eq!(longhands_of(&from(&format!("  padding={pad}\n"), "  padding-top=12\n"), "padding", None), ["12", "24", top, "24"], "the longhand in the style");
    assert_eq!(longhands_of(&from("  padding-top=12\n", &format!("  padding={pad}\n")), "padding", None), [top, "24", top, "24"], "the shorthand in the style");
    // The base's side written before its `padding` is the base's
    // `padding`'s; the style's own side wins over both.
    let base = format!("  padding-top=1\n  padding={pad}\n");
    assert_eq!(longhands_of(&from(&base, "  padding-top=12\n"), "padding", None), ["12", "24", top, "24"], "the style's own side over its base's `padding`");
    assert_eq!(longhands_of(&from(&base, "  margin=0\n"), "padding", None), [top, "24", top, "24"], "the base's `padding` over its own side before it");
}

/// A `padding` or `margin` of numbers is placed as its longhands before a
/// style's parts and choices are worked out, as one that reads an inset
/// is: a side a `:disabled` or `:checked` part gives changes that side
/// while the part holds and keeps the `padding`'s side while it does not;
/// a side the other style of a choice gives chooses that side alone; a
/// style's own side wins over its base's `padding`, written before or
/// after it.
///
/// Oracle: CSS Cascade 4: a shorthand sets each of its longhands; a
/// declaration applies only while its rule matches, and over the same
/// longhand of equal weight the later one wins.
#[test]
fn a_part_or_a_choice_over_a_side_of_numbers_keeps_every_other_value() {
    let button = |styles: &str, attributes: &str| {
        format!("{styles}\n{BASE}  state busy = false\n  view\n    button class=Pad {attributes} press=close\n      text \"Go\"\n")
    };
    let pad = "style Pad\n  padding=\"12 24\"\n  :disabled\n    padding-top=0\n";
    assert_eq!(longhands_of(&button(pad, "disabled=busy"), "padding", None), ["12 disabled 0", "24", "12", "24"], "a side while disabled");
    assert_eq!(longhands_of(&button(pad, "disabled=false"), "padding", None), ["12 disabled 0", "24", "12", "24"], "written out false, the part held beside it");
    let checked = "style Pad\n  padding=\"12 24\"\n  :checked\n    padding-left=4\n";
    let radio = |checked_is: &str| {
        format!("{checked}\n{BASE}  view\n    row role=\"radiogroup\" label=\"Plan\"\n      button role=\"radio\" class=Pad checked={checked_is} press=close\n        text \"Go\"\n")
    };
    let first_of_row = |source: &str| {
        let checked = check(&[("main.pr", source)], "main").unwrap_or_else(|refused| panic!("{refused:#?}"));
        let home = checked.components.iter().find(|component| component.name.text == "Home").expect("Home");
        let Some(ViewNode::Element(row)) = home.view.first() else { panic!("a row") };
        let Some(ViewNode::Element(radio)) = row.children.first() else { panic!("a radio") };
        radio.attributes.iter().filter(|attribute| attribute.name.text.starts_with("padding")).map(|attribute| (attribute.name.text.clone(), format!("{:?}", attribute.value))).collect::<Vec<_>>()
    };
    let unchecked = first_of_row(&radio("false"));
    let left = unchecked.iter().find(|(name, _)| name == "padding-left").expect("the left");
    assert!(left.1.contains("Number(24.0)") && !left.1.contains("Number(4.0)"), "not checked: the `padding`'s left: {unchecked:?}");
    let held = first_of_row(&radio("true"));
    let left = held.iter().find(|(name, _)| name == "padding-left").expect("the left");
    assert!(left.1.contains("Number(4.0)") && !left.1.contains("Number(24.0)"), "checked: the part's left: {held:?}");
    let chosen = format!("style Roomy\n  padding=\"12 24\"\nstyle Tight\n  padding-top=4\n\n{BASE}  state on = true\n  view\n    column class=(on ? Roomy : Tight)\n");
    let sides = longhands_of(&chosen, "padding", None);
    assert!(sides[0].starts_with("Chosen") && sides[0].contains("Number(12.0)") && sides[0].contains("Number(4.0)"), "{sides:?}");
    assert!(sides[1].starts_with("Chosen") && sides[1].contains("Number(24.0)") && sides[1].contains("Unset"), "{sides:?}");
    let one = |rows: &str| format!("style Pad\n{rows}\n{BASE}  view\n    column class=Pad\n");
    assert_eq!(longhands_of(&one("  padding-top=1\n  padding=\"10 20\"\n"), "padding", None), ["10", "20", "10", "20"], "in one style, the `padding` after the side");
    assert_eq!(longhands_of(&one("  padding=\"10 20\"\n  padding-top=1\n"), "padding", None), ["1", "20", "10", "20"], "in one style, the side after the `padding`");
    let from = |base: &str, own: &str| format!("style Base\n{base}\nstyle Pad from Base\n{own}\n{BASE}  view\n    column class=Pad\n");
    assert_eq!(longhands_of(&from("  padding-top=1\n  padding=\"10 20\"\n", "  padding-top=2\n"), "padding", None), ["2", "20", "10", "20"], "the style's own side over its base's `padding` written after");
    assert_eq!(longhands_of(&from("  padding=\"10 20\"\n", "  padding-top=2\n"), "padding", None), ["2", "20", "10", "20"], "and written before");
    assert_eq!(longhands_of(&from("  padding-top=2\n", "  padding=\"10 20\"\n"), "padding", None), ["10", "20", "10", "20"], "the style's own `padding` over its base's side");
}

/// A property of sides is placed as its longhands when it reads an inset
/// however its value is written: one value, `env()` or a `calc()` over
/// one, as two to four sides do. So a part's longhand over
/// one value changes its one side, for `padding` and `margin` alike, on a
/// tag, in a style and on a use.
///
/// Oracle: CSS Box Model 3: `padding` and `margin` with one value set all
/// four sides to it, the same as four values that are all it; and CSS
/// Cascade 4, as for the test above.
#[test]
fn one_value_that_reads_an_inset_is_placed_as_its_longhands_too() {
    let inset = "Length(Inset(Top))";
    for property in ["padding", "margin"] {
        for value in ["\"env(safe-area-inset-top)\"", "\"calc(env(safe-area-inset-top))\""] {
            for in_style in [false, true] {
                let source = looked(property, value, in_style);
                assert_eq!(longhands_of(&source, property, None), [inset; 4], "{property}={value}, in a style: {in_style}");
                clean(&[("main.pr", source.as_str())]);
            }
            let part = format!(
                "theme\n  ink = #111111\n\nstyle S\n  {property}={value}\n  :disabled\n    {property}-top=0\n\n{BASE}  state busy = false\n  view\n    button class=S disabled=busy press=close\n      text \"Go\"\n"
            );
            assert_eq!(longhands_of(&part, property, None), [format!("{inset} disabled 0").as_str(), inset, inset, inset], "{property}={value} under `:disabled`");
            clean(&[("main.pr", part.as_str())]);
        }
    }
    let used = format!("{BASE}  view\n    column\n      Tile margin=\"env(safe-area-inset-top)\" margin-left=4\n\ncomponent Tile\n  view\n    column\n");
    assert_eq!(longhands_of(&used, "margin", Some("Tile")), [inset, inset, inset, "4"], "a use's margin of one value");
    clean(&[("main.pr", used.as_str())]);
}

/// A length that reads an inset is one tree, however many elements, sides
/// and styles take it: each holds the tree the checker read, not a copy,
/// so a large `calc()` in a style many others start from costs no more
/// memory for each.
///
/// Oracle: identity: every value is the same allocation as the first.
#[test]
fn a_length_that_reads_an_inset_is_one_tree_however_many_take_it() {
    use primer_compile::checked::Shown;
    let source = format!(
        "style S\n  padding-top=\"calc(env(safe-area-inset-top) + 1)\"\nstyle T from S\n  width=10\nstyle U from T\n  height=10\n\n{BASE}  view\n    column\n      box class=S\n      box class=S\n      box class=T\n      box class=U\n"
    );
    let checked = check(&[("main.pr", source.as_str())], "main").unwrap_or_else(|refused| panic!("{refused:#?}"));
    let home = checked.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
    let trees: Vec<_> = column
        .children
        .iter()
        .map(|child| {
            let ViewNode::Element(element) = child else { panic!("a box: {child:?}") };
            match element.attributes.iter().find(|attribute| attribute.name.text == "padding-top").map(|attribute| &attribute.value) {
                Some(Shown::Length(tree)) => tree,
                other => panic!("a length: {other:?}"),
            }
        })
        .collect();
    assert_eq!(trees.len(), 4);
    assert!(trees.iter().all(|tree| tree.is(trees[0])), "one tree: {trees:?}");
}

/// Two checks of one program that holds `calc()`s give equal results
/// (`==`), though each check reads trees of its own: `==` compares two
/// trees read apart by the arithmetic they hold. A program that differs
/// only inside one `calc()`, at the same places, gives a result that is
/// not equal.
///
/// Oracle: a check is a function of its files.
#[test]
fn two_checks_of_one_program_holding_a_calc_are_equal() {
    use primer_compile::checked::trees_walked;
    let source = format!(
        "style S\n  padding-top=\"calc(env(safe-area-inset-top) * 2 + 8)\"\n\n{BASE}  view\n    column\n      box class=S\n      box padding=\"calc(env(safe-area-inset-bottom) - 4) 12\"\n"
    );
    let checked = |source: &str| check(&[("main.pr", source)], "main").unwrap_or_else(|refused| panic!("{refused:#?}"));
    let (first, second) = (checked(&source), checked(&source));
    let walked = trees_walked();
    assert!(first == second, "one program checked twice gave two results");
    assert!(trees_walked() > walked, "the two checks' trees are read apart, so `==` walks them");
    let other = checked(&source.replace("* 2 + 8)", "* 2 + 9)"));
    assert!(first != other, "a program that differs inside a `calc()` is another program");
}

/// Two styles that each write a `calc()` agree where the arithmetic is the
/// same, though each is a tree of its own: a `class=` that chooses between
/// them gives the one length, as it gives one number where two styles
/// write the same number. Where the arithmetic differs, the value chooses.
///
/// Oracle: CSS: two declarations of one value are that value whichever
/// applies.
#[test]
fn two_styles_that_write_one_calc_agree() {
    use primer_compile::checked::Shown;
    let padding = |then: &str, otherwise: &str| {
        let source = format!(
            "style A\n  padding-top={then}\nstyle B\n  padding-top={otherwise}\n\n{BASE}  state on = true\n  view\n    column class=(on ? A : B)\n"
        );
        let checked = check(&[("main.pr", source.as_str())], "main").unwrap_or_else(|refused| panic!("{refused:#?}"));
        let home = checked.components.iter().find(|component| component.name.text == "Home").expect("Home");
        let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
        column.attributes.iter().find(|attribute| attribute.name.text == "padding-top").map(|attribute| attribute.value.clone()).expect("padding-top")
    };
    let written = "\"calc(env(safe-area-inset-top) * 2 + (env(safe-area-inset-left) - 4) / 2)\"";
    assert!(matches!(padding(written, written), Shown::Length(_)), "the one length: {:?}", padding(written, written));
    let other = "\"calc(env(safe-area-inset-top) * 2 + (env(safe-area-inset-left) - 4) / 3)\"";
    assert!(matches!(padding(written, other), Shown::Chosen { .. }), "a value that chooses: {:?}", padding(written, other));
    assert!(matches!(padding("\"env(safe-area-inset-top)\"", "\"env(safe-area-inset-bottom)\""), Shown::Chosen { .. }));
}

/// A `%` inside `calc()` is refused by name where it is written, on a tag,
/// in a style and in a quoted side.
#[test]
fn a_percent_inside_calc_is_refused_by_name() {
    for in_style in [false, true] {
        refused(&looked("padding-top", "\"calc(env(safe-area-inset-top) + 10%)\"", in_style), "calc.percent", "10%");
        refused(&looked("width", "\"calc(50%)\"", in_style), "calc.percent", "50%");
    }
    refused(&looked("padding", "\"calc(env(safe-area-inset-top) + 10%) 24\"", false), "calc.percent", "10%");
}

/// `env()` takes one of the safe-area or keyboard insets (or width/height), written bare;
/// anything else is refused where the `env()` is written.
#[test]
fn env_takes_one_of_the_four_insets() {
    for value in ["\"env(safe-area-top)\"", "\"env(safe-area-inset-top, 8)\"", "\"env()\"", "env(\"safe-area-inset-top\")", "\"calc(env(not-an-inset) + 8)\""] {
        let needle = if value.starts_with("\"calc") { "env(not-an-inset)" } else { "env(" };
        for in_style in [false, true] {
            refused(&looked("padding-top", value, in_style), "env.name", needle);
        }
    }
    // Keyboard insets check clean in both inline attributes and styles.
    for value in [
        "\"env(keyboard-inset-height)\"",
        "\"calc(env(keyboard-inset-height) + 8)\"",
        "\"env(bottom-inset)\"",
        "\"calc(env(bottom-inset) + 16)\"",
    ] {
        for in_style in [false, true] {
            assert!(
                look_outcome("padding-bottom", value, in_style).is_ok(),
                "expected {value} (in_style={in_style}) to check clean"
            );
        }
    }
    // Whether the host places the platform's controls is the
    // environment's too, and no author reads it.
    refused(&with_view("column padding-top=\"env(platform-controls)\"\n  text \"Hi\""), "env.name", "env(platform-controls)");
    let refusals = refusals_of(&[("main.pr", looked("padding-top", "\"env(safe-area-top)\"", false).as_str())]);
    assert!(refusals[0].fix.contains("safe-area-inset-left"), "the four names: {}", refusals[0].fix);
}

/// `env()` and `calc()` are a length of the look: in logic, a derive or
/// a value in brackets on a tag, each is refused by name; where no length
/// goes, as a color's value, it is refused as a value the property does
/// not take; and inside `calc()`, anything but lengths and numbers is
/// refused.
#[test]
fn env_and_calc_are_only_a_length_of_the_look() {
    refused(&with_derive("env(safe-area-inset-top)"), "env.in_logic", "env(");
    refused(&with_derive("calc(1 + 2)"), "env.in_logic", "calc(");
    refused(&looked("padding-top", "(env(safe-area-inset-top) + 16)", false), "env.in_logic", "env(");
    for in_style in [false, true] {
        let color = look_outcome("color", "\"env(safe-area-inset-top)\"", in_style).expect_err("a color");
        assert!(color.iter().all(|(id, _)| id == "style.value"), "{color:?}");
        for value in ["\"calc(env(safe-area-inset-top) * env(safe-area-inset-left))\"", "\"calc(16 / env(safe-area-inset-top))\"", "\"calc(16 / 0)\"", "\"calc(ink + 8)\"", "\"calc(8, 8)\""] {
            let refused = look_outcome("padding-top", value, in_style).expect_err(value);
            assert!(refused.iter().all(|(id, _)| id == "style.value"), "{value}: {refused:?}");
        }
    }
}

/// A length in `rem` is a length the machine works out from the person's
/// text size, on every property that takes a length, in quotes: alone,
/// after `-`, inside `calc()` with numbers and `env()`, and as a side.
///
/// Oracle: CSS Values 4: `rem` is a length relative to the root's font
/// size, one of them alone or inside `calc()`, where `+` and `-` add it to
/// any length and `*` and `/` scale it by a number.
#[test]
fn a_length_in_rem_is_a_length_the_machine_works_out() {
    let cases = [
        ("font-size", "\"1.88rem\"", "Length(Rem(1.88))"),
        ("line-height", "\"2.24rem\"", "Length(Rem(2.24))"),
        ("letter-spacing", "\"-0.02rem\"", "Length(Rem(-0.02))"),
        ("border-width", "\"0.1rem\"", "Length(Rem(0.1))"),
        ("height", "\"calc(2.36rem + 12)\"", "Length(Add(Rem(2.36), Points(12.0)))"),
        ("padding-top", "\"calc(env(safe-area-inset-top) + 1.41rem)\"", "Length(Add(Inset(Top), Rem(1.41)))"),
        ("width", "\"calc(2 * 1rem)\"", "Length(Multiply(Rem(1.0), 2.0))"),
        ("border-top-left-radius", "\"calc(3.29rem / 2)\"", "Length(Divide(Rem(3.29), 2.0))"),
        ("margin-top", "\"calc(-1rem)\"", "Length(Rem(-1.0))"),
        ("min-height", "\"calc(1rem - 1rem + 44)\"", "Length(Add(Subtract(Rem(1.0), Rem(1.0)), Points(44.0)))"),
        ("flex-basis", "\"4rem\"", "Length(Rem(4.0))"),
        ("top", "\"-0.5rem\"", "Length(Rem(-0.5))"),
    ];
    for in_style in [false, true] {
        for (property, value, expected) in cases {
            assert_eq!(look_outcome(property, value, in_style), Ok(expected.to_string()), "{property}={value}, in a style: {in_style}");
        }
        assert_eq!(look_outcome("padding", "\"0 1.18rem\"", in_style), Ok("0 Length(Rem(1.18)) 0 Length(Rem(1.18))".to_string()), "in a style: {in_style}");
        assert_eq!(
            look_outcome("border-radius", "\"calc(3.29rem / 2)\"", in_style),
            Ok("Length(Divide(Rem(3.29), 2.0))".to_string()),
            "in a style: {in_style}"
        );
        assert_eq!(
            look_outcome("border-radius", "\"1rem 1rem 0 0\"", in_style),
            Ok("Length(Rem(1.0)) Length(Rem(1.0)) 0 0".to_string()),
            "in a style: {in_style}"
        );
        assert_eq!(
            look_outcome("margin", "\"calc(1rem + 4) -0.5rem 8\"", in_style),
            Ok("Length(Add(Rem(1.0), Points(4.0))) Length(Rem(-0.5)) 8 Length(Rem(-0.5))".to_string()),
            "in a style: {in_style}"
        );
    }
}

/// A length in `rem` that reads no inset and is below 0 at every text
/// size is refused where a length is at least 0, as a number below 0 is;
/// one that may be above 0 at some text size, or reads an inset, is the
/// machine's to work out.
///
/// Oracle: CSS Values 4: a negative value is invalid for a property that
/// takes none, and the root's font size is above 0, so `-1rem` is below 0
/// at every font size, as `calc(-1rem - 2)` is.
#[test]
fn a_length_in_rem_below_0_at_every_text_size_is_refused_as_a_number_is() {
    for in_style in [false, true] {
        let number = look_outcome("font-size", "-16", in_style).expect_err("a number below 0");
        for (property, value) in [
            ("font-size", "-1rem"),
            ("font-size", "\"-1rem\""),
            ("line-height", "\"calc(-1rem - 2)\""),
            ("padding-top", "\"calc(0 - 1rem)\""),
            ("height", "\"calc(-2 * 1rem)\""),
            ("padding", "\"0 -1rem\""),
        ] {
            let refused = look_outcome(property, value, in_style).expect_err(value);
            assert!(refused.iter().all(|(id, _)| id == "style.value"), "{property}={value}: {refused:?}");
            assert!(refused.iter().any(|(_, message)| message.contains("below 0 at every text size")), "{property}={value}: {refused:?}");
            assert_eq!(number.iter().map(|(id, _)| id).collect::<Vec<_>>(), refused.iter().map(|(id, _)| id).collect::<Vec<_>>(), "{property}={value}");
        }
        for (property, value) in [
            ("margin-top", "\"-1rem\""),
            ("letter-spacing", "\"-0.02rem\""),
            ("font-size", "\"calc(2rem - 20)\""),
            ("height", "\"calc(48 - 1rem)\""),
            ("padding-top", "\"calc(env(safe-area-inset-top) - 1rem)\""),
        ] {
            assert!(look_outcome(property, value, in_style).is_ok(), "{property}={value}, in a style: {in_style}");
        }
    }
}

/// A length in `rem` is a length of the look: in logic, a derive or a
/// value in brackets on a tag it is refused by name; where no length goes
/// it is refused as a value the property does not take; and inside
/// `calc()` it is multiplied and divided only by a number, and a percent
/// beside it is refused by name.
#[test]
fn a_length_in_rem_is_only_a_length_of_the_look() {
    refused(&with_derive("1rem"), "env.in_logic", "1rem");
    refused(&looked("padding-top", "(1rem + 4)", false), "env.in_logic", "1rem");
    let message = &refusals_of(&[("main.pr", with_derive("1.5rem").as_str())])[0].message;
    assert!(message.contains("`1.5rem` is a length of the look"), "{message}");
    for in_style in [false, true] {
        for (property, value) in [("color", "\"1rem\""), ("flex", "\"1rem\""), ("font-weight", "\"1rem\""), ("aspect-ratio", "\"1rem\""), ("text-align", "\"-1rem\"")] {
            let refused = look_outcome(property, value, in_style).expect_err(value);
            assert!(refused.iter().all(|(id, _)| id == "style.value"), "{property}={value}: {refused:?}");
        }
        for value in ["\"calc(1rem * 1rem)\"", "\"calc(16 / 1rem)\"", "\"calc(1rem * env(safe-area-inset-top))\"", "\"calc(1rem + ink)\""] {
            let refused = look_outcome("padding-top", value, in_style).expect_err(value);
            assert!(refused.iter().all(|(id, _)| id == "style.value"), "{value}: {refused:?}");
        }
        refused(&looked("height", "\"calc(1rem + 10%)\"", in_style), "calc.percent", "10%");
    }
    refused(&looked("padding", "\"calc(1rem + 10%) 24\"", false), "calc.percent", "10%");
}

/// Two checks of one program that holds lengths in `rem` give equal
/// results (`==`), though each reads trees of its own; a program that
/// differs only in one number of `rem` gives a result that is not equal.
/// Two styles that write one length in `rem` agree, and two that write
/// two choose.
///
/// Oracle: a check is a function of its files; CSS: two declarations of
/// one value are that value whichever applies.
#[test]
fn two_checks_of_one_program_holding_rem_are_equal() {
    use primer_compile::checked::Shown;
    let source = format!(
        "style S\n  padding-top=\"calc(1.41rem * 2 + 8)\"\n\n{BASE}  view\n    column\n      box class=S\n      box padding=\"1rem 12\"\n      text \"Hi\" font-size=\"1.88rem\"\n"
    );
    let checked = |source: &str| check(&[("main.pr", source)], "main").unwrap_or_else(|refused| panic!("{refused:#?}"));
    let (first, second) = (checked(&source), checked(&source));
    assert!(first == second, "one program checked twice gave two results");
    let other = checked(&source.replace("font-size=\"1.88rem\"", "font-size=\"1.89rem\""));
    assert!(first != other, "a program that differs in one length in `rem` is another program");
    let padding = |then: &str, otherwise: &str| {
        let source = format!(
            "style A\n  padding-top={then}\nstyle B\n  padding-top={otherwise}\n\n{BASE}  state on = true\n  view\n    column class=(on ? A : B)\n"
        );
        let checked = checked(&source);
        let home = checked.components.iter().find(|component| component.name.text == "Home").expect("Home");
        let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
        column.attributes.iter().find(|attribute| attribute.name.text == "padding-top").map(|attribute| attribute.value.clone()).expect("padding-top")
    };
    assert!(matches!(padding("\"calc(1.41rem + 4)\"", "\"calc(1.41rem + 4)\""), Shown::Length(_)), "the one length");
    assert!(matches!(padding("\"calc(1.41rem + 4)\"", "\"calc(1.42rem + 4)\""), Shown::Chosen { .. }), "a value that chooses");
    assert!(matches!(padding("\"1rem\"", "\"env(safe-area-inset-top)\""), Shown::Chosen { .. }), "a value that chooses");
}

/// A quoted list of numbers is placed as its four longhands too, each side
/// as CSS reads one to four, in a style and on a tag alike; a `calc()` of
/// numbers in it is the number it gives.
///
/// Oracle: CSS Box Model 3: three values are the top's, the sides' and the
/// bottom's.
#[test]
fn a_quoted_list_of_numbers_is_placed_as_its_longhands() {
    for in_style in [false, true] {
        assert_eq!(look_outcome("padding", "\"64 24 34\"", in_style), Ok("64 24 34 24".to_string()), "in a style: {in_style}");
        assert_eq!(look_outcome("padding", "\"calc(60 + 4) 24 34\"", in_style), look_outcome("padding", "\"64 24 34\"", in_style));
        assert_eq!(longhands_of(&looked("margin", "\"8 -4% 0 -2\"", in_style), "margin", None), ["8", "-4%", "0", "-2"], "in a style: {in_style}");
    }
}
