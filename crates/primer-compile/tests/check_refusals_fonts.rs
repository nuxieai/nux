//! Refusal checks for the `fonts` family.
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
/// A font with a file at 400 and one at 700.
const TWO_FACES: &str = "font \"Brand\"\n  400 = \"assets/brand.ttf\"\n  700 = \"assets/brand-bold.ttf\"\n";

/// [`with_tops`] of `tops` and `view`, checked beside `assets`, is refused
/// with `id` alone, once, at the `nth` `needle`; that refusal is returned.
fn refused_with(tops: &str, view: &str, assets: &[Asset<'_>], id: &str, needle: &str, nth: usize) -> Refusal {
    let source = with_tops(tops, view);
    let (line, column) = place(&source, needle, nth);
    let found = refusals_with(tops, view, assets);
    let [refusal] = found.as_slice() else { panic!("expected one {id} at {needle:?}, found {found:#?}") };
    assert_eq!((refusal.id, refusal.at.start.line, refusal.at.start.column), (id, line, column), "{found:#?}");
    assert!(refusals::kind_of(id).is_some(), "{id} is a kind of the table");
    refusal.clone()
}

/// The face each element beneath the column at the top of `Home`'s view
/// draws in, `files` checked beside [`FONT_FOLDER`]: `font-family` and
/// `font-style` are never among an element's attributes, which the face
/// replaces.
fn faces_in(files: &[(&str, &str)]) -> Vec<FaceDecl> {
    let program = check_in(files, FONT_FOLDER, &[], "main").unwrap_or_else(|refused| panic!("{refused:#?}"));
    let home = program.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
    column
        .children
        .iter()
        .map(|child| {
            let ViewNode::Element(element) = child else { panic!("an element: {child:#?}") };
            assert!(element.attributes.iter().all(|attribute| !["font-family", "font-style"].contains(&attribute.name.text.as_str())), "{element:#?}");
            element.face.clone()
        })
        .collect()
}

/// [`faces_in`] of [`with_tops`] of `tops` and `view`.
fn faces_of(tops: &str, view: &str) -> Vec<FaceDecl> {
    faces_in(&[("main.pr", &with_tops(tops, view))])
}

/// The faces a text that switches between faces as the view runs may
/// draw in, each once, by its path (`None` for the phone's own face of
/// its slant) and whether it is italic; `None` for a face fixed where the
/// view is written.
fn switching(face: &FaceDecl) -> Option<Vec<(Option<&str>, bool)>> {
    let FaceDecl::Running { files, .. } = face else { return None };
    Some(files.iter().map(|file| (file.path.as_deref(), file.italic)).collect())
}

/// [`switching`] of each face of [`faces_of`] of `tops` and `view`.
fn switching_of(tops: &str, view: &str) -> Vec<Option<Vec<(Option<String>, bool)>>> {
    faces_of(tops, view).iter().map(|face| switching(face).map(|files| files.into_iter().map(|(path, italic)| (path.map(str::to_owned), italic)).collect())).collect()
}

/// The two upright files of [`TWO_FACES`], as [`switching_of`] gives them.
fn both_weights() -> Vec<(Option<String>, bool)> {
    vec![(Some("assets/brand.ttf".to_owned()), false), (Some("assets/brand-bold.ttf".to_owned()), false)]
}

/// A text with `font-family` draws in the face of the font it names that
/// its `font-weight` matches, as CSS matches a face to a weight: the one
/// whose weights hold it; from 400 to 500, the lightest heavier up to 500,
/// then the heaviest lighter; below 400, the heaviest lighter, then the
/// lightest heavier; above 500, the lightest heavier, then the heaviest
/// lighter. With no weight it is 400. A text with no `font-family` draws
/// in the phone's own font. A style gives a face as an element's own
/// attributes do, and a choice of styles whose sides draw in one face
/// draws in it.
///
/// Oracle: CSS Fonts 4, font matching for `font-weight`.
#[test]
fn a_text_draws_in_the_face_its_weight_matches() {
    let (regular, bold) = (FaceDecl::File("assets/brand.ttf".to_string()), FaceDecl::File("assets/brand-bold.ttf".to_string()));
    let view = "\
column
  text \"A\" font-family=\"Brand\"
  text \"B\" font-family=\"Brand\" font-weight=700
  text \"C\" font-family=\"Brand\" font-weight=800
  text \"D\" font-family=\"Brand\" font-weight=400
  text \"E\" font-family=\"Brand\" font-weight=600
  text \"F\" font-family=\"Brand\" font-weight=500
  text \"G\" font-family=\"Brand\" font-weight=450
  text \"H\" font-family=\"Brand\" font-weight=300
  text \"I\" font-family=\"Brand\" font-weight=900
  text \"J\"";
    let want = [&regular, &bold, &bold, &regular, &bold, &regular, &regular, &regular, &bold, &FaceDecl::UPRIGHT].map(Clone::clone);
    assert_eq!(faces_of(TWO_FACES, view), want);
    // A face of a range holds every weight in it; outside, the nearest.
    let ranged = "font \"Brand\"\n  100 450 = \"assets/brand.ttf\"\n  600 900 = \"assets/brand-bold.ttf\"\n";
    let view = "column\n  text \"A\" font-family=\"Brand\" font-weight=450\n  text \"B\" font-family=\"Brand\" font-weight=500\n  text \"C\" font-family=\"Brand\" font-weight=550\n  text \"D\" font-family=\"Brand\" font-weight=950";
    assert_eq!(faces_of(ranged, view), [&regular, &regular, &bold, &bold].map(Clone::clone));
    // One file takes any weight, worked out as the view runs or not.
    let view = "column\n  text \"A\" font-family=\"Brand\" font-weight=900\n  text \"B\" font-family=\"Brand\" font-weight=(expanded ? 700 : 400)";
    assert_eq!(faces_of(ONE_FACE, view), [&regular, &regular].map(Clone::clone));
    // From a style, and from a choice of styles that draw in one face.
    let styled = format!("{TWO_FACES}\nstyle Title\n  font-family=\"Brand\" font-weight=700\n\nstyle Heavy\n  font-family=\"Brand\" font-weight=600\n");
    let view = "column\n  text \"A\" class=Title\n  text \"B\" class=(expanded ? Title : Heavy)\n  text \"C\" class=Title font-weight=400";
    assert_eq!(faces_of(&styled, view), [&bold, &bold, &regular].map(Clone::clone));
}

/// A `font` line in any file is known in every file of the Experience,
/// and the same font declared alike in two files is one.
#[test]
fn a_font_is_known_in_every_file() {
    let view = with_view("column\n  text \"A\" font-family=\"Brand\" font-weight=700");
    let regular = FaceDecl::File("assets/brand.ttf".to_string());
    let bold = FaceDecl::File("assets/brand-bold.ttf".to_string());
    assert_eq!(faces_in(&[("main.pr", &view), ("fonts.pr", TWO_FACES)]), [bold.clone()]);
    let both = format!("{TWO_FACES}\n{view}");
    assert_eq!(faces_in(&[("main.pr", &both), ("fonts.pr", TWO_FACES)]), [bold]);
    let one = with_view("column\n  text \"A\" font-family=\"Brand\"");
    assert_eq!(faces_in(&[("main.pr", &format!("{ONE_FACE}\n{one}")), ("fonts.pr", ONE_FACE)]), [regular]);
}

/// A weight is its number: `bold` and `normal`, bare or quoted, on a tag
/// or in a style, are refused where they are written (`style.value`),
/// with the edit to the number CSS gives the word, and the text then
/// draws in the face that number matches.
///
/// Oracle: CSS Fonts 4, `font-weight`: `normal` is 400 and `bold` is 700.
#[test]
fn a_weight_word_is_refused_with_its_number() {
    let regular = FaceDecl::File("assets/brand.ttf".to_string());
    let bold = FaceDecl::File("assets/brand-bold.ttf".to_string());
    for (word, number, face) in [("bold", "700", &bold), ("normal", "400", &regular), ("\"bold\"", "700", &bold), ("\"normal\"", "400", &regular)] {
        // The word as written, past where the font's lines hold it, as
        // `bold` in `brand-bold.ttf`.
        let nth = TWO_FACES.matches(word).count();
        let view = format!("column\n  text \"A\" font-family=\"Brand\" font-weight={word}");
        let refusal = refused_with(TWO_FACES, &view, FONT_FOLDER, "style.value", word, nth);
        assert_eq!(refusal.at.end.column - refusal.at.start.column, u32::try_from(word.len()).expect("a short word"), "{refusal:#?}");
        assert_eq!(refusal.write.as_ref().map(|edit| edit.text.as_str()), Some(number), "{refusal:#?}");
        let fixed = view.replacen(&format!("font-weight={word}"), &format!("font-weight={number}"), 1);
        assert_eq!(faces_of(TWO_FACES, &fixed), [face.clone()], "{fixed}");
        let styled = format!("{TWO_FACES}\nstyle Title\n  font-weight={word}\n");
        let refusal = refused_with(&styled, "column\n  text \"A\" class=Title", FONT_FOLDER, "style.value", word, nth);
        assert_eq!(refusal.write.as_ref().map(|edit| edit.text.as_str()), Some(number), "{refusal:#?}");
    }
}

/// `font-family` names a font declared with `font`, in quotes: a name no
/// font has is refused where it is written (`font.unknown`), with the
/// edit to the one spelled near it; written bare, a font's name is
/// refused as a value written bare (`value.unquoted`), with the edit to
/// its quoted form, and a name no font has as one (`font.unknown`). On an
/// element that shows no text it is refused as a text's look
/// (`style.text_only`).
#[test]
fn a_font_family_names_a_declared_font() {
    let text = "column\n  text \"Hi\" font-family=\"Brand\"";
    refused_with("", text, FONT_FOLDER, "font.unknown", "\"Brand\"", 0);
    refused_with(ONE_FACE, "column\n  text \"Hi\" font-family=\"Serif\"", FONT_FOLDER, "font.unknown", "\"Serif\"", 0);
    let near = refused_with(ONE_FACE, "column\n  text \"Hi\" font-family=\"brand\"", FONT_FOLDER, "font.unknown", "\"brand\"", 0);
    assert_eq!(near.write.as_ref().map(|edit| edit.text.clone()), Some("\"Brand\"".to_string()), "{near:#?}");
    // In a style, whether an element takes it or not.
    refused_with(&format!("{ONE_FACE}\nstyle Title\n  font-family=\"Serif\"\n"), text, FONT_FOLDER, "font.unknown", "\"Serif\"", 0);
    let bare = refused_with(ONE_FACE, "column\n  text \"Hi\" font-family=Brand", FONT_FOLDER, "value.unquoted", "Brand", 1);
    assert_eq!(bare.write.as_ref().map(|edit| edit.text.clone()), Some("\"Brand\"".to_string()), "{bare:#?}");
    refused_with(&format!("{ONE_FACE}\nstyle Title\n  font-family=Serif\n"), text, FONT_FOLDER, "font.unknown", "Serif", 0);
    refused_with(ONE_FACE, "column\n  text \"Hi\" font-family=4", FONT_FOLDER, "style.value", "4", 0);
    refused_with(ONE_FACE, "column\n  box font-family=\"Brand\"\n    text \"Hi\"", FONT_FOLDER, "style.text_only", "font-family=\"Brand\"", 0);
    let styled = format!("{ONE_FACE}\nstyle Title\n  font-family=\"Brand\"\n");
    refused_with(&styled, "column\n  box class=Title\n    text \"Hi\"", FONT_FOLDER, "style.text_only", "box", 0);
}

/// A font has one set of files in an Experience: one declared again with
/// other files is refused at its name (`font.twice`), and so is a weight
/// two files of one declaration give, at the later file's line. A text
/// that names it is not refused again.
#[test]
fn a_font_has_one_set_of_files() {
    let text = "column\n  text \"Hi\" font-family=\"Brand\"";
    let again = format!("{ONE_FACE}font \"Brand\" = \"assets/brand-bold.ttf\"\n");
    refused_with(&again, text, FONT_FOLDER, "font.twice", "\"Brand\"", 1);
    let fewer = format!("{TWO_FACES}{ONE_FACE}");
    refused_with(&fewer, text, FONT_FOLDER, "font.twice", "\"Brand\"", 1);
    let shared = "font \"Brand\"\n  100 900 = \"assets/brand.ttf\"\n  700 = \"assets/brand-bold.ttf\"\n";
    refused_with(shared, text, FONT_FOLDER, "font.twice", "700 = \"assets/brand-bold.ttf\"", 0);
    let same = "font \"Brand\"\n  400 = \"assets/brand.ttf\"\n  400 = \"assets/brand-bold.ttf\"\n";
    refused_with(same, text, FONT_FOLDER, "font.twice", "400 = \"assets/brand-bold.ttf\"", 0);
    // Declared again alike, it is the one font.
    assert!(refusals_with(&format!("{ONE_FACE}{ONE_FACE}"), text, FONT_FOLDER).is_empty());
    // In two files, with other files.
    let found = check_in(&[("main.pr", &with_tops(ONE_FACE, text)), ("fonts.pr", TWO_FACES)], FONT_FOLDER, &[], "main").err().map(|refused| refused.refusals).unwrap_or_default();
    assert_eq!(found.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["font.twice"], "{found:#?}");
}

/// A text's font is a name written out: a `font-family` that may name two
/// fonts is refused at it (`font.runs`), and a choice whose sides name one
/// font draws in it. A `font-weight` chosen between weights written out,
/// on a font with more than one file, switches between the files they
/// match as the machine writes it ([`FaceDecl::Running`]), and draws in
/// the one file where every side matches it. Chosen between styles, it
/// switches between the files the styles' weights match, and no other.
/// One file takes any weight.
///
/// Oracle: the font's lines as written, each weight matched to a file as
/// CSS matches a face to a weight: `400` and `700` of a font of 400, 700
/// and 900 reach the first two files and never the third; `800` and `700`
/// of a font of 400 and 700 both reach the 700 file.
#[test]
fn a_weight_worked_out_as_the_view_runs_switches_the_face() {
    let two_fonts = format!("{TWO_FACES}font \"Other\" = \"assets/brand.otf\"\n");
    let family = "column\n  text \"Hi\" font-family=(expanded ? \"Brand\" : \"Other\")";
    refused_with(&two_fonts, family, FONT_FOLDER, "font.runs", "font-family=", 0);
    let one_family = "column\n  text \"Hi\" font-family=(expanded ? \"Brand\" : \"Brand\")";
    assert_eq!(faces_of(TWO_FACES, one_family), [FaceDecl::File("assets/brand.ttf".to_string())]);
    let runs = "column\n  text \"Hi\" font-family=\"Brand\" font-weight=(expanded ? 700 : 400)";
    assert_eq!(switching_of(TWO_FACES, runs), [Some(both_weights())]);
    // Each weight it may take draws in one face, so it draws in that face.
    let alike = "column\n  text \"Hi\" font-family=\"Brand\" font-weight=(expanded ? 800 : 700)";
    assert_eq!(faces_of(TWO_FACES, alike), [FaceDecl::File("assets/brand-bold.ttf".to_string())]);
    // Chosen between styles, of a font with a third file neither matches.
    let three = "font \"Brand\"\n  400 = \"assets/brand.ttf\"\n  700 = \"assets/brand-bold.ttf\"\n  900 = \"assets/brand-italic.ttf\"\n";
    let styled = format!("{three}\nstyle Light\n  font-weight=400\n\nstyle Heavy\n  font-weight=700\n");
    let view = "column\n  text \"Hi\" font-family=\"Brand\" class=(expanded ? Heavy : Light)";
    assert_eq!(switching_of(&styled, view), [Some(both_weights())]);
    // One file takes any weight.
    assert_eq!(faces_of(ONE_FACE, runs), [FaceDecl::File("assets/brand.ttf".to_string())]);
}

/// A choice of styles that each take a text style with `font=`, whose
/// weights match different files of the font, switches between those
/// files: with `Body` (`font=body`, 400 at the phone's default setting)
/// on one side and `Heading` (`font=headline`, 600) on the other, the
/// text may draw in either file of a font of 400 and 600, and the weight
/// the machine writes chooses ([`FaceDecl::Running`]).
///
/// Oracle: the phone's default weights of its text styles
/// (`TextStyle::default_weight`: `headline` 600, every other 400), each
/// matched to the font's files as CSS matches a face to a weight.
#[test]
fn a_choice_of_text_styles_switches_between_the_files_they_match() {
    let fonts = "font \"Brand\"\n  400 = \"assets/brand.ttf\"\n  600 = \"assets/brand-bold.ttf\"\n";
    let styled = format!("{fonts}\nstyle Body\n  font=\"body\"\n\nstyle Heading\n  font=\"headline\"\n");
    let view = "column\n  text \"Hi\" font-family=\"Brand\" class=(expanded ? Body : Heading)";
    assert_eq!(switching_of(&styled, view), [Some(both_weights())]);
}

/// Each side of a choice of styles takes a text style's size and weight
/// from its own style's `font`: with `Body` (`font=body`) on one side and
/// `Headline` (`font=headline font-weight=400`) on the other, the weight
/// is `body`'s or 400, and the text draws in the 400 file alone, with no
/// face chosen as the view runs. A side's own `font-size` beside the other
/// side's `font` is likewise that side's alone.
///
/// Oracle: the styles as written. At the phone's default setting `body`
/// is weight 400 and `Headline`'s weight is its own 400, so either side
/// draws in the file at 400, never the one at 600; `font-size=20` is the
/// size of its side alone, and `title1`'s is the other's.
#[test]
fn each_side_of_a_choice_takes_its_own_text_style() {
    let fonts = "font \"Brand\"\n  400 = \"assets/brand.ttf\"\n  600 = \"assets/brand-bold.ttf\"\n";
    let weights = format!("{fonts}\nstyle Body\n  font=\"body\"\n\nstyle Headline\n  font=\"headline\" font-weight=400\n");
    let text = "column\n  text \"Hi\" font-family=\"Brand\" class=(expanded ? Body : Headline)";
    assert_eq!(faces_of(&weights, text), [FaceDecl::File("assets/brand.ttf".to_string())]);

    let sizes = "style Title\n  font=\"title1\"\n\nstyle Plain\n  font-size=20\n";
    let program = check_in(&[("main.pr", &with_tops(sizes, "column\n  text \"Hi\" class=(expanded ? Title : Plain)"))], FONT_FOLDER, &[], "main")
        .unwrap_or_else(|refused| panic!("{refused:#?}"));
    let home = program.components.iter().find(|component| component.name.text == "Home").expect("Home");
    let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
    let Some(ViewNode::Element(text)) = column.children.first() else { panic!("a text") };
    let size = text.attributes.iter().find(|attribute| attribute.name.text == "font-size").expect("a size");
    use primer_compile::checked::{Calc, ExprKind, Shown};
    let Shown::Chosen { then, otherwise, .. } = &size.value else { panic!("a choice: {size:#?}") };
    assert!(
        matches!(&**then, Shown::Length(tree) if matches!(&**tree, Calc::StyleSize(primer_plan::TextStyle::Title1))),
        "title1's size alone, with no choice inside it: {then:#?}"
    );
    assert!(matches!(&**otherwise, Shown::Fixed(expr) if expr.kind == ExprKind::Number(20.0)), "its own 20: {otherwise:#?}");
}

/// A style's `:disabled` part gives a face as the element's `disabled=`
/// holds it, as the look's records take the part: with `true` written out
/// the part's face alone, with `false` the element's own alone. Only a
/// `disabled=` worked out as the view runs keeps both: a weight then
/// switches between the files of the two weights, and a `font-family` is
/// refused (`font.runs`), at the tag, as a style gives it.
#[test]
fn a_disabled_part_draws_in_the_face_disabled_gives() {
    let (regular, bold) = (FaceDecl::File("assets/brand.ttf".to_string()), FaceDecl::File("assets/brand-bold.ttf".to_string()));
    let weight = format!("{TWO_FACES}\nstyle Go\n  font-family=\"Brand\" font-weight=700\n  :disabled\n    font-weight=400\n");
    let fixed = "column\n  button \"Go\" class=Go press=expand disabled=false\n  button \"Go\" class=Go press=expand disabled=true";
    assert_eq!(faces_of(&weight, fixed), [&bold, &regular].map(Clone::clone));
    let family = format!("{TWO_FACES}\nstyle Go\n  font-weight=700\n  :disabled\n    font-family=\"Brand\"\n");
    assert_eq!(faces_of(&family, fixed), [&FaceDecl::UPRIGHT, &bold].map(Clone::clone));
    let bound = "column\n  button \"Go\" class=Go press=expand disabled=expanded";
    assert_eq!(switching_of(&weight, bound), [Some(both_weights())]);
    refused_with(&family, bound, FONT_FOLDER, "font.runs", "button \"Go\"", 0);
}

/// An `input` shows its value as its text, and takes `font-family` as a
/// text does: it draws in the face its `font-weight` matches, and a name
/// no font has is refused as one (`font.unknown`), never as the look of
/// what shows no text.
///
/// Oracle: `ElementDecl::shows_text`, an element's content or an
/// `input`'s value, which the other text looks of an `input` follow.
#[test]
fn an_input_takes_a_font_family_as_a_text_does() {
    let field = |look: &str| format!("column\n  {NAME} {look}");
    let faced = format!("{TWO_FACES}\n{}", with_field(&field("font-family=\"Brand\" font-weight=700")));
    assert_eq!(faces_in(&[("main.pr", &faced)]), [FaceDecl::File("assets/brand-bold.ttf".to_string())]);
    refused_field(&field("font-family=\"Serif\""), "font.unknown", "\"Serif\"", 0);
}

/// A font with an italic file and one at 400 and 700.
const ITALIC_FACE: &str = "font \"Brand\"\n  400 = \"assets/brand.ttf\"\n  400 italic = \"assets/brand-italic.ttf\"\n  700 = \"assets/brand-bold.ttf\"\n";

/// A text with `font-style=italic` draws in an italic face: in a font with
/// an italic file, the italic file its weight matches among the italic
/// files alone, so `700` italic draws in the `400 italic` file; with no
/// `font-family`, the phone's own italic. `normal`, and no `font-style`,
/// draw upright. A style gives it as an element's own attributes do, and
/// a choice of styles whose sides draw in one face draws in it. A font of
/// one file draws every slant in it.
///
/// Oracle: CSS Fonts 4, font matching (`font-style` first, then
/// `font-weight` among the faces of that style).
#[test]
fn a_text_draws_in_the_face_its_slant_and_weight_match() {
    let regular = FaceDecl::File("assets/brand.ttf".to_string());
    let (italic, bold) = (FaceDecl::File("assets/brand-italic.ttf".to_string()), FaceDecl::File("assets/brand-bold.ttf".to_string()));
    let phone_italic = FaceDecl::Platform { italic: true };
    let view = "\
column
  text \"A\" font-family=\"Brand\" font-style=\"italic\"
  text \"B\" font-family=\"Brand\" font-style=\"italic\" font-weight=700
  text \"C\" font-family=\"Brand\" font-style=\"normal\" font-weight=700
  text \"D\" font-family=\"Brand\" font-style=\"normal\"
  text \"E\" font-style=\"italic\"
  text \"F\" font-style=\"normal\"";
    let want = [&italic, &italic, &bold, &regular, &phone_italic, &FaceDecl::UPRIGHT].map(Clone::clone);
    assert_eq!(faces_of(ITALIC_FACE, view), want);
    // From a style, and from a choice of styles that draw in one face.
    let styled = format!("{ITALIC_FACE}\nstyle Aside\n  font-family=\"Brand\" font-style=\"italic\"\n\nstyle Note\n  font-family=\"Brand\" font-style=\"italic\" font-weight=600\n");
    let view = "column\n  text \"A\" class=Aside\n  text \"B\" class=(expanded ? Aside : Note)\n  text \"C\" class=Aside font-style=\"normal\"";
    assert_eq!(faces_of(&styled, view), [&italic, &italic, &regular].map(Clone::clone));
    // One file takes any slant, worked out as the view runs or not.
    let view = "column\n  text \"A\" font-family=\"Brand\" font-style=\"italic\"\n  text \"B\" font-family=\"Brand\" font-style=(expanded ? \"italic\" : \"normal\")";
    assert_eq!(faces_of(ONE_FACE, view), [&regular, &regular].map(Clone::clone));
}

/// Italic asked of a font with no italic file draws in its upright file
/// of the nearest weight, and upright asked of a font with only italic
/// files in its italic file of the nearest weight: never in the phone's
/// own font, and never refused.
///
/// Oracle: CSS Fonts 4, font matching (`font-style` falls back to the
/// faces of the other style, then `font-weight` among them), and the rows
/// handed in.
#[test]
fn a_slant_with_no_file_of_its_own_draws_in_the_other() {
    let (regular, bold) = (FaceDecl::File("assets/brand.ttf".to_string()), FaceDecl::File("assets/brand-bold.ttf".to_string()));
    let view = "column\n  text \"A\" font-family=\"Brand\" font-style=\"italic\"\n  text \"B\" font-family=\"Brand\" font-style=\"italic\" font-weight=700\n  text \"C\" font-family=\"Brand\" font-style=\"italic\" font-weight=300";
    assert_eq!(faces_of(TWO_FACES, view), [&regular, &bold, &regular].map(Clone::clone));
    let slanted = "font \"Brand\"\n  400 italic = \"assets/brand-italic.ttf\"\n  700 italic = \"assets/brand-bold.ttf\"\n";
    let view = "column\n  text \"A\" font-family=\"Brand\"\n  text \"B\" font-family=\"Brand\" font-weight=700";
    let italic = FaceDecl::File("assets/brand-italic.ttf".to_string());
    assert_eq!(faces_of(slanted, view), [&italic, &bold].map(Clone::clone));
}

/// `font-style` takes `"normal"` or `"italic"`: any other word, `oblique`
/// among them, bare or quoted, is refused where it is written as none of
/// them (`enum.not_member`), on a tag or in a style, spelled near neither
/// and so with no edit. On an element that shows no text it is refused as
/// a text's look (`style.text_only`).
#[test]
fn a_font_style_is_normal_or_italic() {
    for word in ["oblique", "\"oblique\""] {
        let tag = refused_with(ITALIC_FACE, &format!("column\n  text \"Hi\" font-family=\"Brand\" font-style={word}"), FONT_FOLDER, "enum.not_member", word, 0);
        assert!(tag.write.is_none(), "{tag:#?}");
        let styled = format!("{ITALIC_FACE}\nstyle Aside\n  font-style={word}\n");
        refused_with(&styled, "column\n  text \"Hi\"", FONT_FOLDER, "enum.not_member", word, 0);
    }
    refused_with(ITALIC_FACE, "column\n  box font-style=\"italic\"\n    text \"Hi\"", FONT_FOLDER, "style.text_only", "font-style=\"italic\"", 0);
    let styled = format!("{ITALIC_FACE}\nstyle Aside\n  font-style=\"italic\"\n");
    refused_with(&styled, "column\n  box class=Aside\n    text \"Hi\"", FONT_FOLDER, "style.text_only", "box", 0);
}

/// A font's line writes `italic` after its weight or range: written
/// first, it is refused there (`syntax.expected`), with the order the
/// line takes.
#[test]
fn a_font_s_italic_line_writes_its_weight_first() {
    let backwards = "font \"Brand\"\n  400 = \"assets/brand.ttf\"\n  italic 400 = \"assets/brand-italic.ttf\"\n";
    let found = refused_with(backwards, "column\n  text \"Hi\"", FONT_FOLDER, "syntax.expected", "italic 400", 0);
    assert!(found.message.contains("expected the weight first, then `italic`, as `400 italic = \"assets/brand-italic.ttf\"`"), "{found:#?}");
    // A range takes it after both weights.
    let ranged = "font \"Brand\"\n  100 500 = \"assets/brand.ttf\"\n  100 500 italic = \"assets/brand-italic.ttf\"\n";
    assert!(refusals_with(ranged, "column\n  text \"Hi\" font-family=\"Brand\" font-style=\"italic\"", FONT_FOLDER).is_empty());
}

/// A font has one upright file and one italic file for each weight: a
/// weight with both is not given twice, and a weight two italic files
/// give is refused at the later file's line (`font.twice`), as two
/// upright files are.
#[test]
fn a_font_has_one_file_for_each_weight_and_slant() {
    let text = "column\n  text \"Hi\" font-family=\"Brand\"";
    assert!(refusals_with(ITALIC_FACE, text, FONT_FOLDER).is_empty());
    let both = "font \"Brand\"\n  100 900 = \"assets/brand.ttf\"\n  700 italic = \"assets/brand-italic.ttf\"\n";
    assert!(refusals_with(both, text, FONT_FOLDER).is_empty());
    let twice = "font \"Brand\"\n  400 italic = \"assets/brand-italic.ttf\"\n  400 italic = \"assets/brand-bold.ttf\"\n";
    refused_with(twice, text, FONT_FOLDER, "font.twice", "400 italic = \"assets/brand-bold.ttf\"", 0);
    let shared = "font \"Brand\"\n  100 900 italic = \"assets/brand-italic.ttf\"\n  700 italic = \"assets/brand-bold.ttf\"\n";
    refused_with(shared, text, FONT_FOLDER, "font.twice", "700 italic = \"assets/brand-bold.ttf\"", 0);
}

/// A `font-style` worked out as the view runs, or chosen between styles,
/// switches the face as the machine writes it ([`FaceDecl::Running`]): on
/// a font with more than one file, between the upright file and the
/// italic file its weight matches; on the phone's own font, between its
/// upright face and its italic one, which the scene then lists. A font of
/// one file draws both slants in it.
///
/// Oracle: CSS Fonts 4, font matching (`font-style` first, then
/// `font-weight` among the faces of that style): 400 upright is
/// `brand.ttf` and 400 italic `brand-italic.ttf`, never `brand-bold.ttf`.
#[test]
fn a_slant_worked_out_as_the_view_runs_switches_the_face() {
    let runs = "column\n  text \"Hi\" font-family=\"Brand\" font-style=(expanded ? \"italic\" : \"normal\")";
    let slants = vec![(Some("assets/brand.ttf".to_owned()), false), (Some("assets/brand-italic.ttf".to_owned()), true)];
    assert_eq!(switching_of(ITALIC_FACE, runs), [Some(slants.clone())]);
    let styled = format!("{ITALIC_FACE}\nstyle Slanted\n  font-style=\"italic\"\n\nstyle Plain\n  font-style=\"normal\"\n");
    assert_eq!(switching_of(&styled, "column\n  text \"Hi\" font-family=\"Brand\" class=(expanded ? Slanted : Plain)"), [Some(slants)]);
    let platform = switching_of("", "column\n  text \"Hi\" font-style=(expanded ? \"italic\" : \"normal\")");
    assert_eq!(platform, [Some(vec![(None, false), (None, true)])]);
    assert_eq!(faces_of(ONE_FACE, runs), [FaceDecl::File("assets/brand.ttf".to_string())]);
}

/// A `font` names files of the folder (`asset.missing`), each a TTF or OTF
/// file (`asset.kind`), refused at its path; a text that names the font is not
/// refused again. A face is within what the phone takes where a text
/// first draws in it, and refused at its path where the font is declared
/// (`asset.too_large`); one no text draws in counts for nothing.
#[test]
fn a_font_names_ttf_or_otf_files_of_the_folder() {
    let text = "column\n  text \"Hi\" font-family=\"Brand\"";
    refused_with("font \"Brand\" = \"assets/missing.ttf\"\n", text, FONT_FOLDER, "asset.missing", "\"assets/missing.ttf\"", 0);
    refused_with("font \"Brand\" = \"assets/hero.jpg\"\n", text, FONT_FOLDER, "asset.kind", "\"assets/hero.jpg\"", 0);
    let large = [Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: (32 << 20) + 1 }];
    refused_with(ONE_FACE, text, &large, "asset.too_large", "\"assets/brand.ttf\"", 0);
    assert!(refusals_with(ONE_FACE, "column\n  text \"Hi\"", &large).is_empty());
    // Drawn in twice, refused once.
    refused_with(ONE_FACE, "column\n  text \"Hi\" font-family=\"Brand\"\n  text \"Yo\" font-family=\"Brand\"", &large, "asset.too_large", "\"assets/brand.ttf\"", 0);
}

/// A `font` names an OTF file as it names a TTF one, and a text in the
/// font draws in that file; a WOFF file is still no font's file, refused
/// at its path with the kinds a font's file is, whether the folder lists
/// it as a font or as another file.
///
/// Oracle: the kinds of `words::FACE_SUFFIXES`, TTF and OTF, which the
/// engine draws alike: skrifa's `outline_glyphs` reads a `CFF ` table's
/// outlines as it reads a `glyf` table's.
#[test]
fn a_font_names_an_otf_file_and_not_a_woff_one() {
    let text = "column\n  text \"Hi\" font-family=\"Brand\"";
    let otf = "font \"Brand\" = \"assets/brand.otf\"\n";
    let refused = refusals_with(otf, text, FONT_FOLDER);
    assert!(refused.is_empty(), "{refused:#?}");
    assert_eq!(faces_of(otf, text), [FaceDecl::File("assets/brand.otf".to_string())]);
    let woff = "font \"Brand\" = \"assets/brand.woff\"\n";
    for kind in [AssetKind::Other, AssetKind::Font] {
        let folder = [Asset { path: "assets/brand.woff", kind, bytes: 2048 }];
        let refusal = refused_with(woff, text, &folder, "asset.kind", "\"assets/brand.woff\"", 0);
        assert_eq!(refusal.message, "`assets/brand.woff` is not a TTF or OTF file");
    }
}
