//! Random text and damaged fixtures, with and without comments, never
//! panic the reader, and every refusal it gives is of a kind the reader
//! gives, at a place inside the text.

mod common;

use primer_compile::read;
use primer_compile::refusals::{self, LIMIT_DEPTH, LIMIT_ELSE_IFS, LIMIT_LEVELS, SYNTAX_UNCLOSED};
use primer_compile::syntax::{Pos, Span};

const FIXTURES: &[&str] = &[
    include_str!("../fixtures/stillwater/main.pr"),
    include_str!("../fixtures/stillwater/main.test.pr"),
    include_str!("../fixtures/stillwater/paywall.pr"),
    include_str!("../fixtures/stillwater/plan-card.pr"),
    include_str!("../fixtures/stillwater/screens.pr"),
    include_str!("../fixtures/stillwater/done.pr"),
    include_str!("../src/library/nux/store.pr"),
    include_str!("../src/library/nuxie/person.pr"),
    include_str!("../src/library/nuxie/experiments.pr"),
    include_str!("../src/library/nux/app.pr"),
    include_str!("../src/library/nuxie/responses.pr"),
    include_str!("../src/library/nuxie/records.pr"),
    include_str!("../src/library/nuxie/realtime.pr"),
    include_str!("../src/library/nuxie/segments.pr"),
];

/// Pieces random text is built from: words of the language, marks, and
/// characters that open or end something.
const PIECES: &[&str] = &[
    "component", "use", "from", "shape", "resource", "extern", "runs", "outcomes", "send", "mutation", "let", "answers", "fails", "fn", "derive",
    "enum", "props", "state", "action", "view", "routes", "entry", "task", "test", "on", "event", "if", "else", "then",
    "once", "goal", "within", "after", "shown", "do", "when", "every", "change", "next", "for", "in", "key=", "match", "and", "or", "not", "none",
    "given", "clock", "to", "tap", "app", "closes", "opens", "expect", "route", "owed", "held", "ended", "client",
    "server", "map", "x", "Plan", "enum<", ">", "enum<\"a\", \"b\">", "18:00", "99:99", "1:5", "14d", "6h", "250ms", "3px", "1.5", "50%", "#fff", "#zz",
    "\"", "\"text\"", "`", "`a ${b} c`", "${", "}", "\\", "(", ")", "[", "]", ",", ".", "?.", "??", ":", "=", "==", "->",
    "=>", "-", "+", "*", "/", "%", "?", "…", " ", " ", " ", "  ", "\n", "\n  ", "\n    ", "\n\t", "\0", "é", "\u{10FFFF}",
    "//", "--", "\n// note\n", "\n  //\n", "\n-- old\n", "// ${", "\"//\"",
    // Forms from other languages, which the reader looks up.
    ";", "{", "{\n", "\n}", "} else {", "'", "'text'", "!", "&&", "||", "~=", "#", "# note", "/*", "*/", "<!--", "-->",
    "===", "!==", "+=", "-=", "++", "..", "() =>", "function", "func", "const", "let", "var", "class", "struct",
    "interface", "import", "export", "async", "local", "def", "return", "await", "try", "catch", "throw", "this.",
    "self.", "else if", "elif", "switch",
];

/// A small seeded generator, so a failure can be run again.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound.max(1) as u64) as usize
    }
}

fn check(source: &str) {
    let parsed = read(source);
    let lines = u32::try_from(source.split('\n').count()).unwrap_or(u32::MAX);
    for refusal in &parsed.refusals {
        assert!(refusals::reader_gives(refusal.id), "{refusal:?} in {source:?}");
        assert!(refusal.at.start.line >= 1 && refusal.at.end.line <= lines && refusal.at.start.column >= 1, "{refusal:?} is outside {source:?}");
    }
    common::assert_read_places(source, &parsed.refusals);
}

#[test]
fn random_text_never_panics() {
    let mut rng = Rng(0x6e75_785f_7265_6164);
    for _ in 0..4000 {
        let length = rng.below(60);
        let source: String = (0..length).map(|_| PIECES[rng.below(PIECES.len())]).collect();
        check(&source);
    }
}

#[test]
fn damaged_fixtures_never_panic() {
    let mut rng = Rng(0x5374_696c_6c77_6174);
    let mut fixtures: Vec<String> = FIXTURES.iter().map(|fixture| fixture.to_string()).collect();
    fixtures.extend(FIXTURES.iter().map(|fixture| common::commented(fixture)));
    for _ in 0..4000 {
        let fixture = &fixtures[rng.below(fixtures.len())];
        let mut chars: Vec<char> = fixture.chars().collect();
        for _ in 0..=rng.below(6) {
            let at = rng.below(chars.len().saturating_add(1));
            match rng.below(4) {
                0 if at < chars.len() => {
                    chars.remove(at);
                }
                1 if at < chars.len() => {
                    let end = (at + rng.below(40)).min(chars.len());
                    chars.drain(at..end);
                }
                2 => {
                    let piece = PIECES[rng.below(PIECES.len())];
                    for (offset, c) in piece.chars().enumerate() {
                        chars.insert(at + offset, c);
                    }
                }
                _ if at + 1 < chars.len() => chars.swap(at, at + 1),
                _ => {}
            }
        }
        check(&chars.into_iter().collect::<String>());
    }
}

/// Comments past every limit: very long, very many, inside brackets left
/// open, deeper than the reader reads, and between lines too deep to read.
#[test]
fn damaged_comments_never_panic() {
    check(&format!("//{}\n", "x".repeat(MANY)));
    check(&"// c\n".repeat(MANY));
    check(&format!("component A\n  action a\n    go(\n{}", "      // c\n".repeat(MANY)));
    check(&format!("{}// deep\ncomponent A\n", " ".repeat(MANY)));
    let mut staircase = String::from("component A\n  action a\n");
    for depth in 2..400 {
        staircase.push_str(&"  ".repeat(depth));
        staircase.push_str(if depth % 2 == 0 { "// c\n" } else { "if x\n" });
    }
    check(&staircase);
    check(&format!("component A\n  state s = 1{}\n", " // c".repeat(MANY)));
    check(&format!("{}\n", "-- ".repeat(MANY)));
}

#[test]
fn deep_nesting_never_panics() {
    let mut staircase = String::from("component A\n  action a\n");
    for depth in 2..400 {
        staircase.push_str(&"  ".repeat(depth));
        staircase.push_str("if x\n");
    }
    check(&staircase);
    check(&format!("derive x = {}", "[".repeat(10_000)));
    check(&format!("derive x = {}", "not ".repeat(10_000)));
    check(&format!("derive x = {}1", "- ".repeat(10_000)));
    check(&format!("component A\n  props\n    a: {}", "map(".repeat(10_000)));
    check(&format!("derive x = a{}", "[0]".repeat(10_000)));
    check(&format!("derive x = a{}", ".b".repeat(10_000)));
    check(&format!("derive x = 1{}", " + 1".repeat(10_000)));
    check(&format!("derive x = a{}", " ?? b".repeat(10_000)));
}

/// How many times each kind of growth is repeated: far past any limit, and
/// deep enough that a tree this deep could not be built, walked or dropped
/// on the small stacks below.
const MANY: usize = 100_000;

/// Reads `source` on a thread with a small fixed stack, drops what was
/// read on that same thread, and requires a refusal of the kind `id`. A reader that recursed or built a tree as
/// deep as the text would overflow that stack, which aborts the run.
fn refused_on_a_small_stack(case: &str, stack: usize, source: String, id: &str) {
    let reading = std::thread::Builder::new()
        .name(case.to_string())
        .stack_size(stack)
        .spawn(move || read(&source).refusals)
        .expect("a thread");
    let refusals = reading.join().unwrap_or_else(|_| panic!("{case}: the reader panicked"));
    assert!(
        refusals.iter().any(|refused| refused.id == id),
        "{case}: expected a refusal of {id:?}, found {refusals:?}"
    );
}

const TWO_MIB: usize = 2 << 20;

/// Each kind of expression that can wrap another, repeated in one place.
#[test]
fn every_growing_expression_is_bounded_as_it_is_built() {
    let cases: &[(&str, String)] = &[
        // Left-deep spines built by a loop, one per operator level.
        ("otherwise chain", format!("a{}", " ?? a".repeat(MANY))),
        ("or chain", format!("a{}", " or a".repeat(MANY))),
        ("and chain", format!("a{}", " and a".repeat(MANY))),
        ("add chain", format!("a{}", " + a".repeat(MANY))),
        ("multiply chain", format!("a{}", " * a".repeat(MANY))),
        // Postfix chains, also built by a loop.
        ("field chain", format!("a{}", ".b".repeat(MANY))),
        ("optional field chain", format!("a{}", "?.b".repeat(MANY))),
        ("index chain", format!("a{}", "[0]".repeat(MANY))),
        // Repeated prefixes.
        ("not prefixes", format!("{}a", "not ".repeat(MANY))),
        // Spaced, as two dashes together are refused before any depth.
        ("minus prefixes", format!("{}1", "- ".repeat(MANY))),
        // Brackets of every kind, which recurse.
        ("brackets", format!("{}a{}", "(".repeat(MANY), ")".repeat(MANY))),
        ("lists", format!("{}a{}", "[".repeat(MANY), "]".repeat(MANY))),
        ("calls", format!("{}a{}", "f(".repeat(MANY), ")".repeat(MANY))),
        ("lambdas", format!("{}a{}", "f(x => ".repeat(MANY), ")".repeat(MANY))),
        ("choices", format!("{}1{}", "a ? ".repeat(MANY), " : 1".repeat(MANY))),
        ("indexes inside indexes", format!("{}0{}", "a[".repeat(MANY), "]".repeat(MANY))),
    ];
    for (case, value) in cases {
        refused_on_a_small_stack(case, TWO_MIB, format!("derive x = {value}"), LIMIT_DEPTH.id);
    }
}

/// Each kind of type that can wrap another.
#[test]
fn every_growing_type_is_bounded_as_it_is_built() {
    let cases: &[(&str, String)] = &[
        ("list suffixes", format!("number{}", "[]".repeat(MANY))),
        ("options", format!("{}number{}", "option<".repeat(MANY), ">".repeat(MANY))),
        ("options of lists", format!("{}number{}", "option<".repeat(MANY), "[]>".repeat(MANY))),
        ("maps", format!("{}number{}", "map(number, ".repeat(MANY), ")".repeat(MANY))),
        ("actions", format!("{}number{}", "action(".repeat(MANY), ")".repeat(MANY))),
    ];
    for (case, is) in cases {
        refused_on_a_small_stack(case, TWO_MIB, format!("component A\n  props\n    a: {is}\n"), LIMIT_DEPTH.id);
    }
}

/// Lines indented one under another: the line tree, and the blocks of
/// actions and views read from it. The stack is smaller still, since a
/// staircase this tall is long to write out.
#[test]
fn a_staircase_of_lines_is_bounded_as_it_is_built() {
    let stack = 256 << 10;
    let steps = 4_000;
    for (case, head, line) in [
        ("action staircase", "component A\n  action a\n", "if x\n"),
        ("view staircase", "component A\n  view\n", "column\n"),
        ("for staircase", "component A\n  view\n", "for x in xs key=x\n"),
        ("enum staircase", "component A\n  enum E a\n", "b\n"),
        ("top staircase", "", "component A\n"),
    ] {
        let mut staircase = String::from(head);
        let first = head.lines().count();
        for depth in first..first + steps {
            staircase.push_str(&"  ".repeat(depth));
            staircase.push_str(line);
        }
        refused_on_a_small_stack(case, stack, staircase, LIMIT_LEVELS.id);
    }
}

/// A flat chain of `else if` lines, in an action and in a view: each
/// `else if` reads as an `if` inside the `else` before it, so a chain
/// nests the tree as a staircase does, though no line is indented past
/// the next. The reader refuses the chain before the tree grows past its
/// bound, so reading, walking and dropping it cannot exhaust the stack.
#[test]
fn a_chain_of_else_ifs_is_bounded_as_it_is_built() {
    let stack = 256 << 10;
    let branches = 10_000;
    for (case, head, line, body) in [
        ("action chain", "component A\n  state x = 0\n  action a\n    if x == 0\n      x = 1\n", "    else if x == 1\n", "      x = 2\n"),
        ("view chain", "component A\n  state x = 0\n  view\n    if x == 0\n      column\n", "    else if x == 1\n", "      column\n"),
    ] {
        let mut chain = String::from(head);
        for _ in 0..branches {
            chain.push_str(line);
            chain.push_str(body);
        }
        refused_on_a_small_stack(case, stack, chain, LIMIT_ELSE_IFS.id);
    }
}

/// A template's `${ }` cannot hold another template, so templates never
/// nest: the inner backtick ends the outer template's value early.
#[test]
fn templates_cannot_nest() {
    let source = format!("derive x = {}a{}", "`${".repeat(MANY), "}`".repeat(MANY));
    refused_on_a_small_stack("templates", TWO_MIB, source, SYNTAX_UNCLOSED.id);
}

/// A file written in other languages: every line a form Nux does not
/// have, with blocks opened and closed by braces.
const FOREIGN: &str = include_str!("../fixtures/foreign/main.pr");

/// As [`check`], for a long text with many refusals: the length of each
/// line is counted once, so the check is linear too.
fn check_long(source: &str) {
    let parsed = read(source);
    let widths: Vec<usize> = source.split('\n').map(|line| line.chars().count()).collect();
    let place = |pos: Pos| {
        let line = usize::try_from(pos.line).unwrap_or(usize::MAX).wrapping_sub(1);
        pos.column >= 1 && widths.get(line).is_some_and(|width| pos.column as usize <= width + 1)
    };
    let covers = |at: Span| at.start < at.end && place(at.start) && place(at.end);
    for refusal in &parsed.refusals {
        assert!(refusals::reader_gives(refusal.id), "{refusal:?}");
        // A file of forms from another language is refused once, about
        // the whole file.
        let whole = refusals::ABOUT_A_WHOLE_FILE.iter().any(|kind| kind.id == refusal.id);
        assert!(covers(refusal.at) || (whole && refusal.at == Span::new(Pos::new(1, 1), Pos::new(1, 1))), "{refusal:?} does not cover text");
        assert!(refusal.write.as_ref().is_none_or(|edit| covers(edit.at)), "the edit of {refusal:?} does not cover text");
    }
}

/// Files made only of forms from other languages, long runs of the marks
/// the reader looks up, and quotes and comments left open: each is read
/// on a small stack, gives only refusals the reader gives, each at a place
/// in the text.
#[test]
fn foreign_forms_never_panic() {
    let cases: Vec<(&str, String)> = vec![
        ("a foreign file", FOREIGN.repeat(200)),
        ("a foreign file, indented", FOREIGN.lines().map(|line| format!("  {line}\n")).collect()),
        ("one line of semicolons", ";".repeat(MANY)),
        ("semicolons after a value", format!("derive x = 1{}", ";".repeat(MANY))),
        ("lines of semicolons", ";\n".repeat(MANY)),
        ("one line of braces", "{".repeat(MANY)),
        ("lines of opening braces", "{\n".repeat(MANY)),
        ("lines of closing braces", "}\n".repeat(MANY)),
        ("blocks opened and closed", "component A {\n}\n".repeat(MANY / 4)),
        ("else chains", format!("component A\n  action a\n    if x {{\n{}    }}\n", "    } else if y {\n".repeat(MANY / 4))),
        ("braces after a value", format!("derive x = {}", "{".repeat(MANY))),
        ("an unclosed block comment", format!("/*{}", " a".repeat(MANY))),
        ("an unclosed block comment over lines", format!("/*\n{}", "a\n".repeat(MANY))),
        ("an unclosed block comment after a value", format!("derive x = 1 /*{}", " a".repeat(MANY))),
        ("an unclosed markup comment", format!("<!--{}", " a".repeat(MANY))),
        ("an unclosed single quote", format!("derive x = '{}", "a".repeat(MANY))),
        ("lines of single quotes", "derive x = '\n".repeat(MANY / 4)),
        ("single quotes in a template", format!("derive x = `{}`", "${'a}".repeat(MANY / 8))),
        ("joins in brackets", format!("component A\n  action a\n    if {}a\n      exit\n", "(a || ".repeat(MANY))),
        ("joins in calls", format!("derive x = {}a && b", "not f(".repeat(MANY))),
        ("joins in conditions", format!("component A\n  action a\n    if {}a\n      exit\n", "not (a == b) || ".repeat(MANY / 4))),
        ("a run of marks", format!("derive x = a {}", "=== !== && || ~= ".repeat(MANY / 16))),
        ("counts", format!("component A\n  action a\n{}", "    n++\n    n += 1\n".repeat(MANY / 8))),
        ("try and catch", format!("component A\n  action a\n{}", "    try\n    catch\n".repeat(MANY / 8))),
        ("functions with bodies", "function f() {\n  return 1\n}\n".repeat(MANY / 8)),
        ("edits", "derive x = a === b\n".repeat(MANY / 4)),
        ("an edit over a long block", format!("component A {{\n{}", "  state s = 1\n".repeat(MANY / 4))),
        ("edits over many blocks", "export component A {\n  action a {\n    n++;\n  }\n}\n".repeat(MANY / 16)),
    ];
    for (case, source) in cases {
        let reading = std::thread::Builder::new()
            .name(case.to_string())
            .stack_size(TWO_MIB)
            .spawn(move || check_long(&source))
            .expect("a thread");
        assert!(reading.join().is_ok(), "{case}: the reader panicked");
    }
}

/// The places a short text is read in: a value, a line of an action, an
/// attribute's value on a view's line, a declaration's line and the value
/// in a template's `${ }`.
fn placed(text: &str) -> [String; 5] {
    [
        format!("derive x = {text}\n"),
        format!("component A\n  action a\n    {text}\n"),
        format!("component A\n  view\n    button press={text}\n"),
        format!("component A\n  {text}\n"),
        format!("derive x = `a ${{{text}}} b`\n"),
    ]
}

/// The rows of the table of forms from other languages that one of the
/// reader's places looks up. The checker's places compare a whole word,
/// so their rows add nothing a character's or a mark's lookup looks at.
fn read_rows() -> impl Iterator<Item = &'static primer_compile::foreign::Foreign> {
    primer_compile::foreign::TABLE.iter().filter(|row| row.found.iter().any(|place| place.reader()))
}

/// The characters of every form the reader looks up in the table of forms
/// from other languages, with a letter, a digit, a space, the quotes, `$`
/// and brackets: every character a lookup looks at, and those it looks
/// past.
fn alphabet() -> Vec<char> {
    let mut alphabet: Vec<char> = read_rows().flat_map(|row| row.form.chars()).collect();
    alphabet.extend(['a', '1', ' ', '"', '`', '$', '(', ')']);
    alphabet.sort_unstable();
    alphabet.dedup();
    alphabet
}

/// How long the sequences of [`every_short_sequence_is_read_once`] are.
/// Every sequence up to this length is read in each place; sequences of
/// four characters would be read some twenty million times, more than the
/// test's time allows, so the cut is by length.
const LONGEST_SEQUENCE: u32 = 3;

/// Every sequence of one to [`LONGEST_SEQUENCE`] characters over
/// [`alphabet`], read in each place [`placed`] names, on a small stack:
/// each reading ends, refused or not, with only refusals the reader gives,
/// at places in the text. A lookup that looked again at what it was
/// reading (`||` read inside `|||`) would recurse until the stack ran out.
#[test]
fn every_short_sequence_is_read_once() {
    let reading = std::thread::Builder::new()
        .name("short sequences".to_string())
        .stack_size(TWO_MIB)
        .spawn(|| {
            let alphabet = alphabet();
            let mut read_count = 0usize;
            for length in 1..=LONGEST_SEQUENCE {
                let total = alphabet.len().pow(length);
                for number in 0..total {
                    let mut left = number;
                    let text: String = (0..length)
                        .map(|_| {
                            let c = alphabet[left % alphabet.len()];
                            left /= alphabet.len();
                            c
                        })
                        .collect();
                    for source in placed(&text) {
                        check(&source);
                        read_count += 1;
                    }
                }
            }
            (alphabet.len(), read_count)
        })
        .expect("a thread");
    let (letters, read_count) = reading.join().unwrap_or_else(|_| panic!("a short sequence panicked the reader"));
    let expected: usize = (1..=LONGEST_SEQUENCE).map(|length| letters.pow(length)).sum::<usize>() * 5;
    assert_eq!(read_count, expected, "every sequence of {letters} characters, in five places");
}

/// Each form the reader looks up in the table written twice and three
/// times over, and each pair of such forms side by side, with and without a space between: each
/// read in each place [`placed`] names, on a small stack.
#[test]
fn forms_side_by_side_are_read_once() {
    let reading = std::thread::Builder::new()
        .name("forms side by side".to_string())
        .stack_size(TWO_MIB)
        .spawn(|| {
            let forms: Vec<&str> = read_rows().map(|row| row.form).collect();
            let mut texts: Vec<String> = forms.iter().flat_map(|form| [form.repeat(2), form.repeat(3)]).collect();
            for first in &forms {
                for second in &forms {
                    texts.push(format!("{first}{second}"));
                    texts.push(format!("{first} {second}"));
                }
            }
            for text in &texts {
                for source in placed(text) {
                    check(&source);
                }
            }
            texts.len()
        })
        .expect("a thread");
    assert!(reading.join().is_ok_and(|texts| texts > 0), "forms side by side panicked the reader");
}

/// Long runs of the marks a join is spelled with, alone, alternating and
/// in brackets, each read on a small stack in each place.
#[test]
fn long_runs_of_join_marks_are_read_once() {
    let runs = [
        "|".repeat(10_000),
        "&".repeat(10_000),
        "|&".repeat(5_000),
        format!("{}a{}", "(a ||| ".repeat(2_000), ")".repeat(2_000)),
        format!("{}a{}", "[a &&& ".repeat(2_000), "]".repeat(2_000)),
        format!("a{}", " ||| a".repeat(5_000)),
    ];
    for run in runs {
        let reading = std::thread::Builder::new()
            .name("join marks".to_string())
            .stack_size(TWO_MIB)
            .spawn(move || {
                for source in placed(&run) {
                    check_long(&source);
                }
            })
            .expect("a thread");
        assert!(reading.join().is_ok(), "a long run of join marks panicked the reader");
    }
}
