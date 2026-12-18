//! `${` in quoted text (`text.template_in_quotes`): quoted text is shown
//! as written, so it is refused once for a text, at its first `${…}`. Its
//! edit writes the text between backticks, where the text is plain: no
//! backtick and no escape; otherwise there is no edit. `\$` writes the
//! character, and a lone `$` is any other character.

mod support;

use primer_compile::refusals::{Refusal, Refused};
use primer_compile::syntax::{Pos, Span};
use primer_compile::{Header, compile_with_tests};

const HEADER: Header<'static> = Header { app: "app", experience: "texts", version: 1 };

type Answer = Result<(primer_plan::Plan, Vec<primer_compile::CompiledTest>), Refused>;

fn compile(source: &str) -> Answer {
    compile_with_tests(&[("main.pr", source)], "main", &HEADER)
}

/// A program that shows `text`, written as given, with a number `price`
/// in reach.
fn showing(text: &str) -> String {
    format!("component App\n  state price = 4\n  derive label = {text}\n")
}

/// The one refusal of `source`, of this kind.
fn refused_once(source: &str) -> Refusal {
    let refused = compile(source).expect_err("refused");
    support::assert_places(&refused, &[("main.pr", source)], "main");
    assert_eq!(refused.refusals.len(), 1, "{refused:#?}");
    let refusal = refused.refusals[0].clone();
    assert_eq!(refusal.id, "text.template_in_quotes", "{refusal:#?}");
    refusal
}

/// Where `needle` is on the program's third line, the derive's, as a
/// span of its characters.
fn on_derive_line(source: &str, needle: &str) -> Span {
    let line = source.lines().nth(2).expect("a third line");
    let start = line.find(needle).expect("the needle on the line");
    let column = line[..start].chars().count() as u32 + 1;
    Span::new(Pos::new(3, column), Pos::new(3, column + needle.chars().count() as u32))
}

/// The plan of a program that compiles.
fn plan(source: &str) -> primer_plan::Plan {
    compile(source).unwrap_or_else(|refused| panic!("{source} is refused: {refused:#?}")).0
}

/// Refused at the `${…}`, with the edit to backticks, which compiles to the
/// plan of the template written by hand, and reads the value.
#[test]
fn a_template_in_quotes_gets_backticks() {
    let wrong = showing("\"Only ${price} a month\"");
    let right = showing("`Only ${price} a month`");
    let refusal = refused_once(&wrong);
    assert_eq!(refusal.at, on_derive_line(&wrong, "${price}"), "{refusal:#?}");
    let edit = refusal.write.as_ref().expect("an edit");
    assert_eq!(edit.at, on_derive_line(&wrong, "\"Only ${price} a month\""), "{edit:?}");
    let (edited, answer) = support::run_edit(&[("main.pr", wrong.as_str())], &refusal, |files| compile_with_tests(files, "main", &HEADER))
        .expect("an edit");
    assert_eq!(edited, vec![("main.pr".to_string(), right.clone())]);
    let edited_plan = answer.expect("the edited program compiles").0;
    assert_eq!(edited_plan, plan(&right));
    // It reads the value: not the plan of the characters written.
    assert_ne!(edited_plan, plan(&showing("\"Only \\${price} a month\"")));
}

/// Many `${` in one text: one refusal, at the first.
#[test]
fn one_refusal_for_a_text() {
    let wrong = showing("\"${price} and ${price} and ${price}\"");
    let refusal = refused_once(&wrong);
    let first = on_derive_line(&wrong, "${price}");
    assert_eq!(refusal.at, first, "{refusal:#?}");
    assert!(refusal.write.is_some(), "{refusal:#?}");
}

/// `\$` writes the character: the text compiles, and the plan holds the
/// characters `${price}`.
#[test]
fn an_escaped_dollar_writes_the_characters() {
    let plan = plan(&showing("\"costs \\${price}\""));
    assert!(format!("{plan:?}").contains("costs ${price}"), "{plan:?}");
}

/// A lone `$`, and one not followed by `{`, are characters.
#[test]
fn a_lone_dollar_is_a_character() {
    for text in ["$4 a month, or $ 40 a year", "price in $", "{$}"] {
        let plan = plan(&showing(&format!("\"{text}\"")));
        assert!(format!("{plan:?}").contains(text), "{text}: {plan:?}");
    }
}

/// A `${` with no `}` before the closing quote: the place runs to the end
/// of the text, and there is no edit, since a template would not end.
#[test]
fn an_unclosed_template_runs_to_the_end_and_gets_no_edit() {
    let wrong = showing("\"Only ${price a month\"");
    let refusal = refused_once(&wrong);
    assert_eq!(refusal.at, on_derive_line(&wrong, "${price a month"), "{refusal:#?}");
    assert!(refusal.write.is_none(), "{refusal:#?}");
}

/// A text that holds a backtick, or an escape anywhere (before its
/// `${…}`, inside it or after it), gets no edit.
#[test]
fn a_text_that_reads_otherwise_in_backticks_gets_no_edit() {
    for text in ["\"a ` and ${price}\"", "\"Only\\n${price}\"", "\"${\\\"price\\\"}\"", "\"${price} a\\n month\""] {
        let wrong = showing(text);
        let refusal = refused_once(&wrong);
        assert!(refusal.write.is_none(), "{text}: {refusal:#?}");
    }
}
