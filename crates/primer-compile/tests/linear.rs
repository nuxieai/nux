//! The reader's work is linear in the length of its text. Each input here
//! is about a megabyte of one shape. Read in linear time each takes well
//! under a second; read in time that grows with the square of its length,
//! any one of them would take minutes and the test would time out. The
//! sizes keep that gap at more than two orders of magnitude.

use primer_compile::limits::MAX_SOURCE_BYTES;
use primer_compile::read;
use primer_compile::refusals::LIMIT_SOURCE_BYTES;
use primer_compile::syntax::{Parsed, Pos};

const MANY: usize = 150_000;

fn clean(source: &str) -> Parsed {
    let parsed = read(source);
    assert_eq!(parsed.refusals, Vec::new());
    parsed
}

/// The items of a list or the arguments of a call, one a line.
fn one_a_line(indent: &str, item: &str) -> String {
    vec![format!("{indent}{item}"); MANY].join(",\n")
}

#[test]
fn a_call_over_many_lines() {
    clean(&format!("component A\n  action a\n    go(\n{}\n    )\n", one_a_line("      ", "1")));
}

#[test]
fn a_list_over_many_lines() {
    clean(&format!("derive x = [\n{}\n]\n", one_a_line("  ", "1")));
}

#[test]
fn a_very_long_line() {
    clean(&format!("derive x = [{}1]\n", "1, ".repeat(2 * MANY)));
}

#[test]
fn very_many_short_lines() {
    clean(&format!("component A\n{}", "  state s = 1\n".repeat(MANY)));
}

/// A `match` written as a value with very many cases on its one line.
#[test]
fn a_value_match_with_very_many_cases() {
    clean(&format!("derive x = match y {{ {}}}\n", "case none => 1, ".repeat(MANY)));
}

/// Very many `match`es written as values side by side, in a list and in
/// a call on one line: each finds its text by one look a place, not by a
/// walk of the line from its start.
#[test]
fn very_many_value_matches_side_by_side() {
    let matches = "match y { case none => 1 }, ".repeat(MANY);
    clean(&format!("derive x = [{matches}1]\n"));
    clean(&format!("derive x = f({matches}1)\n"));
}

#[test]
fn a_very_long_template() {
    clean(&format!("derive x = `{}`\n", "a ${b} ".repeat(MANY)));
}

/// Quoted text holding very many `${`, and very many quoted texts each
/// holding one: each text is refused once.
#[test]
fn very_many_templates_in_quotes() {
    let parsed = read(&format!("derive x = \"{}\"\n", "a ${b} ".repeat(MANY)));
    assert_eq!(parsed.refusals.len(), 1);
    let parsed = read(&"derive x = \"a ${b}\"\n".repeat(MANY));
    assert_eq!(parsed.refusals.len(), MANY);
}

#[test]
fn very_long_quoted_text() {
    clean(&format!("derive x = \"{}\"\n", "a".repeat(8 * MANY)));
}

#[test]
fn a_very_long_comment() {
    let parsed = clean(&format!("//{}\ncomponent A\n", "a".repeat(8 * MANY)));
    let primer_compile::syntax::Declaration::Component(component) = &parsed.file.declarations[0] else { panic!() };
    assert_eq!(component.comments[0].text.len(), 8 * MANY);
}

#[test]
fn very_many_comments() {
    let parsed = clean(&format!("{}component A\n{}", "// c\n".repeat(MANY), "  // d\n".repeat(MANY)));
    let primer_compile::syntax::Declaration::Component(component) = &parsed.file.declarations[0] else { panic!() };
    assert_eq!((component.comments.len(), parsed.file.comments_after.len()), (MANY, MANY));
}

#[test]
fn very_many_comments_inside_a_bracket() {
    clean(&format!("component A\n  action a\n    go(\n{}      1\n    )\n", "      // c\n".repeat(MANY)));
}

#[test]
fn very_many_refusals() {
    let parsed = read(&format!("component A\n{}", "  state = =\n".repeat(MANY)));
    assert_eq!(parsed.refusals.len(), MANY);
}

/// A text longer than the limit is refused at its start, and nothing in it
/// is read; a text of exactly the limit is read.
#[test]
fn the_longest_text_the_reader_reads() {
    clean(&" ".repeat(MAX_SOURCE_BYTES));
    let parsed = read(&format!("{}component A\n", " ".repeat(MAX_SOURCE_BYTES)));
    let [refused] = parsed.refusals.as_slice() else { panic!("{:?}", parsed.refusals) };
    assert_eq!((refused.id, refused.at.start, refused.at.end), (LIMIT_SOURCE_BYTES.id, Pos::new(1, 1), Pos::new(1, 1)));
    assert!(refused.message.contains("16 MiB"), "{}", refused.message);
    assert!(parsed.file.declarations.is_empty());
}

/// A very large file indented with tabs: each line is refused, and the
/// first carries the edit that indents the file with spaces, judged by
/// reading the file so written once more, which is linear too.
#[test]
fn a_very_large_file_indented_with_tabs() {
    let source = format!("component A\n{}", (0..MANY).map(|i| format!("\tstate s{i} = 1\n")).collect::<String>());
    let parsed = read(&source);
    assert_eq!(parsed.refusals.iter().filter(|refused| refused.id == "syntax.bad_indent").count(), MANY);
    assert!(parsed.refusals[0].write.is_some(), "{:?}", parsed.refusals[0]);
}

/// A file indented with tabs whose text written with spaces would be past
/// the longest the reader reads is given no edit; one byte shorter, its
/// text so written is exactly the longest, and it is.
#[test]
fn a_file_too_long_once_written_with_spaces_has_no_edit() {
    let head = "component A\n\tstate s = 1\n//";
    for (length, edit) in [(MAX_SOURCE_BYTES, false), (MAX_SOURCE_BYTES - 1, true)] {
        let source = format!("{head}{}", "a".repeat(length - head.len()));
        let parsed = read(&source);
        let [refused] = parsed.refusals.as_slice() else { panic!("{:?}", parsed.refusals) };
        assert_eq!((refused.id, refused.write.is_some()), ("syntax.bad_indent", edit), "{length} bytes");
    }
}

/// A file written in other languages: every line a form Nux does not
/// have, with blocks opened and closed by braces.
const FOREIGN: &str = include_str!("../fixtures/foreign/main.pr");

/// Reads `source`, which is refused, and requires at most one refusal a
/// line: a form from another language is refused once.
fn refused(source: &str) -> Parsed {
    let parsed = read(source);
    assert!(!parsed.refusals.is_empty());
    assert!(parsed.refusals.len() <= source.split('\n').count(), "{} refusals", parsed.refusals.len());
    parsed
}

#[test]
fn a_file_made_of_forms_from_other_languages() {
    refused(&FOREIGN.repeat(8 * MANY / FOREIGN.len()));
}

/// `type Level = "v0" | "v1" | …` with very many values, each a different
/// one: its fix writes them all in place, in their order, and a repeat is
/// looked for in a set, not in the values found before it.
#[test]
fn a_type_with_very_many_values() {
    let values: Vec<String> = (0..MANY).map(|n| format!("\"v{n}\"")).collect();
    let parsed = refused(&format!("type Level = {}\n", values.join(" | ")));
    let [only] = parsed.refusals.as_slice() else { panic!("{} refusals", parsed.refusals.len()) };
    assert_eq!(only.id, "foreign.type_keyword");
    assert!(only.fix.as_str().starts_with(&format!("Write `enum<{}, {}", values[0], values[1])), "{}", &only.fix.as_str()[..80]);
}

#[test]
fn a_very_long_run_of_semicolons() {
    refused(&";".repeat(8 * MANY));
    refused(&format!("derive x = 1{}\n", ";".repeat(8 * MANY)));
    refused(&";\n".repeat(MANY));
}

#[test]
fn a_very_long_run_of_braces() {
    refused(&"{".repeat(8 * MANY));
    refused(&format!("derive x = {}\n", "{".repeat(8 * MANY)));
    refused(&"{\n".repeat(MANY));
    refused(&"}\n".repeat(MANY));
    refused(&"component A {\n}\n".repeat(MANY / 2));
    refused(&format!("component A\n  action a\n    if x {{\n{}    }}\n", "    } else if y {\n".repeat(MANY / 2)));
}

#[test]
fn an_unclosed_block_comment() {
    refused(&format!("/*{}\n", " a".repeat(4 * MANY)));
    refused(&format!("derive x = 1 /*{}\n", " a".repeat(4 * MANY)));
    refused(&format!("/*\n{}", "a\n".repeat(MANY)));
    refused(&format!("<!--{}\n", " a".repeat(4 * MANY)));
}

#[test]
fn a_single_quote_with_no_closing_quote() {
    refused(&format!("derive x = '{}\n", "a".repeat(8 * MANY)));
    refused(&"derive x = '\n".repeat(MANY / 2));
    refused(&format!("derive x = `{}`\n", "${'a}".repeat(MANY)));
}

#[test]
fn very_many_lines_of_an_action_from_other_languages() {
    refused(&format!("component A\n  action a\n{}", "    n++\n    this.n += 1\n    try\n    catch\n".repeat(MANY / 4)));
    refused(&"function f() {\n  return 1\n}\n".repeat(MANY / 2));
}

/// Refusals that carry an edit, very many of them, and forms whose line
/// opens a block of very many lines: an edit is made from the form alone,
/// so none reads its line or block again.
#[test]
fn edits_are_made_from_the_form_alone() {
    refused(&"derive x = a === b\n".repeat(MANY));
    refused(&format!("component A\n  action a\n{}", "    count += 1;\n".repeat(MANY / 2)));
    refused(&format!("component A {{\n{}", "  state s = 1\n".repeat(MANY)));
    refused(&format!("component A\n  action a {{\n{}", "    go(b)\n".repeat(MANY)));
    refused(&"component A {\n  state s = 1\n}\n".repeat(MANY / 2));
}

/// `&&` and `||`: very many lines of them, a line with very many of them,
/// and one with very many brackets before one.
#[test]
fn joins_are_refused_once() {
    refused(&format!("component A\n  action a\n{}", "    if a == 1 || not (b && c)\n      exit\n".repeat(MANY / 2)));
    refused(&format!("component A\n  action a\n    if a{}\n      exit\n", " || a".repeat(2 * MANY)));
    refused(&format!("component A\n  action a\n    if a{} || b\n      exit\n", " and (a)".repeat(MANY)));
    refused(&format!("derive x = {}a || b{}\n", "(".repeat(MANY), ")".repeat(MANY)));
    refused(&format!("derive x = {}a || b\n", "f(".repeat(MANY)));
}

/// Runs of the marks a join is spelled with, longer than any join, are
/// read in time linear in their length: a lookup reads nothing again.
#[test]
fn runs_of_join_marks() {
    refused(&format!("derive x = a {} b\n", "|".repeat(8 * MANY)));
    refused(&format!("derive x = a {} b\n", "&".repeat(8 * MANY)));
    refused(&format!("derive x = a {} b\n", "|&".repeat(4 * MANY)));
    refused(&format!("derive x = a{}\n", " ||| a".repeat(MANY)));
    refused(&"derive x = a ||| b\n".repeat(MANY));
    refused(&format!("component A\n  action a\n{}", "    if a &&& b\n      exit\n".repeat(MANY / 2)));
}

/// What the reader leaves of the lines it refused is read in time linear
/// in their length: the names of a refused `use` that lists very many,
/// and very many refused lines each declaring names, at the top of a file,
/// in a component, in `props` and in `routes`, written with a mark from
/// another language, with their indentation refused, or as a component's
/// own line at the top of the file.
#[test]
fn what_refused_lines_leave() {
    let parsed = read(&format!("use {} from \"x\" ===\n", vec!["a"; MANY].join(", ")));
    assert_eq!(parsed.file.broken.first().map(|broken| broken.names.len()), Some(MANY));
    for source in [
        "derive e = a + b ===\n".repeat(MANY),
        format!("component A\n{}", "  state s = 1 ===\n".repeat(MANY)),
        format!("component A\n{}", "   state s = 1\n".repeat(MANY)),
        format!("component A\n{}", "\tstate s = 1\n".repeat(MANY)),
        format!("component A\n{}", "props\n".repeat(MANY)),
        format!("component A\n  props\n{}", "    s: number ===\n".repeat(MANY)),
        format!("component A\n  props\n{}", "     s: number\n".repeat(MANY)),
        format!("routes nav\n{}", "  home \"/home\" ===\n".repeat(MANY)),
    ] {
        assert!(read(&source).refusals.len() >= MANY);
    }
}

/// `count` distinct characters that mean nothing to the reader, one a
/// line: each line is refused with a message of its own.
fn unreadable_lines(count: usize) -> String {
    // The private use characters of plane 15: none is a letter, a digit
    // or a space, and each is its own.
    let unreadable = (0xf_0000..0xf_fffe).filter_map(char::from_u32).filter(|c| !c.is_alphabetic() && !c.is_whitespace() && !c.is_numeric());
    let lines: Vec<String> = unreadable.take(count).map(|c| format!("{c}\n")).collect();
    assert_eq!(lines.len(), count, "enough distinct characters");
    lines.concat()
}

/// How many distinct characters the judge's inputs hold.
const DISTINCT: usize = 60_000;

/// A file indented with tabs, with very many distinct unreadable lines
/// between its two components: the edit that indents it with spaces spans
/// every line, and the judge reads the file so written once and asks of
/// each refusal there whether it was refused before, by one look each.
/// Judged by a scan of what was refused before for each refusal after, it
/// would take minutes.
#[test]
fn an_edit_over_very_many_refused_lines_is_judged_in_linear_time() {
    let source = format!("component A\n\tstate s = 1\n{}component B\n\tstate t = 1\n", unreadable_lines(DISTINCT));
    assert!(read(&source).refusals.len() > DISTINCT, "each line is refused");
    let refused = primer_compile::check(&[("main.pr", source.as_str())], "main").expect_err("the file is refused");
    // The first is the tab's, whose edit was judged and reads.
    let first = refused.refusals.first().expect("a refusal");
    assert!(first.id == "syntax.bad_indent" && first.write.is_some(), "{first:?}");
}

/// Very many refusals of the reader, and twenty listed refusals before
/// them that each carry an edit: each edit is judged with one more read of the
/// file, linear in it and in the two lists of refusals.
#[test]
fn twenty_edits_among_very_many_refusals_are_judged_in_linear_time() {
    // Forms from other languages the reader gives an edit for. A mistake
    // written again is listed three times, so eight of them, each three
    // times, fill the twenty listed.
    let forms = ["derive x = 1;", "derive x = 'a'", "derive x = 1 ~= 1", "derive x = 1 === 1", "derive x = 1 !== 1", "# a note", "/* a note */", "<!-- a note -->"];
    let edits: String = (0..24).map(|i| format!("{}\n", forms[i % forms.len()].replace("x =", &format!("x{i} =")))).collect();
    let source = format!("{edits}{}", unreadable_lines(DISTINCT));
    assert!(read(&source).refusals.len() >= DISTINCT, "each line is refused");
    let refused = primer_compile::check(&[("main.pr", source.as_str())], "main").expect_err("the file is refused");
    let edits = refused.refusals.iter().filter(|refusal| refusal.write.is_some()).count();
    assert_eq!(edits, 20, "{:?}", refused.refusals.first());
}
