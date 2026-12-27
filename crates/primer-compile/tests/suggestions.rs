//! A name not found where it is written, and the names that place takes.
//!
//! Each place here is a small program with one word left open. Written
//! with the right name it compiles. Written with a misspelling of each
//! kind (another case, the same words joined another way, one character
//! added, removed or changed, two neighbors swapped) it is refused once,
//! at the word, with an edit of the word alone back to the right name,
//! and the edited program compiles to the plan of the right one. With two
//! names spelled near the word, it is refused at the word with no edit.
//! With nothing near it, it is refused at the word with no edit, and
//! where the place takes a set the author declared, the refusal points
//! at the line that declares it.
//!
//! What counts as near is this file's own relation ([`near`]), written
//! from the rule and not from the checker.

mod support;

use primer_compile::refusals::{Refusal, Refused, Written};
use primer_compile::syntax::{Pos, Span};
use primer_compile::{Header, compile_with_tests};

const HEADER: Header<'static> = Header { app: "app", experience: "near", version: 1 };

/// One place a name is written: the program's files, the root first, with
/// `{}` where the word goes; the name the place takes there; a name near
/// it that the place also takes, declared by putting it where `{2}` is;
/// and the id of the refusal a word the place does not take is given.
struct Place {
    what: &'static str,
    files: &'static [(&'static str, &'static str)],
    meant: &'static str,
    id: &'static str,
    /// Whether the place takes a set the author declared, which a refusal
    /// with no near name points at.
    owned: bool,
}

const PLACES: &[Place] = &[
    Place {
        what: "a state read",
        files: &[("main.pr", "component App\n  state offer_due = false\n  state other{2} = false\n  derive shown = {}\n")],
        meant: "offer_due",
        id: "name.unknown",
        owned: false,
    },
    Place {
        what: "a derive read",
        files: &[("main.pr", "component App\n  derive offer_due = 1\n  derive other{2} = 2\n  derive shown = {} + 1\n")],
        meant: "offer_due",
        id: "name.unknown",
        owned: false,
    },
    Place {
        what: "a prop read",
        files: &[(
            "main.pr",
            "routes nav\n  shown \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Card(price_text=\"1\", other{2}=\"2\")\n\ncomponent Card\n  props\n    price_text: string\n    other{2}: string\n  view\n    text {}\n",
        )],
        meant: "price_text",
        id: "name.unknown",
        owned: false,
    },
    Place {
        what: "a state written",
        files: &[("main.pr", "component App\n  state offer_due = false\n  state other{2} = false\n  action start\n    {} = true\n")],
        meant: "offer_due",
        id: "name.unknown",
        owned: false,
    },
    Place {
        what: "an action run as a line",
        files: &[("main.pr", "component App\n  action start\n    {}\n  action buy_offer\n    exit\n  action other{2}\n    exit\n")],
        meant: "buy_offer",
        id: "name.unknown",
        owned: false,
    },
    Place {
        what: "a function called",
        files: &[(
            "main.pr",
            "fn half_of(x: number): number = x / 2\nfn other{2}(x: number): number = x\ncomponent App\n  derive half = {}(4)\n",
        )],
        meant: "half_of",
        id: "name.unknown",
        owned: false,
    },
    Place {
        what: "a component a row of the stack shows",
        files: &[("main.pr", "routes nav\n  done \"/done\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      {}\n\ncomponent ThanksPage\n\ncomponent Other{2}\n")],
        meant: "ThanksPage",
        id: "view.unknown_tag",
        owned: false,
    },
    Place {
        what: "a type",
        files: &[("main.pr", "shape PlanKind\n  amount: number\nshape Other{2}\n  amount: number\ncomponent App\n  state plan: option<{}> = none\n")],
        meant: "PlanKind",
        id: "type.unknown",
        owned: false,
    },
    Place {
        what: "a parameter of a send with an answer type",
        files: &[(
            "main.pr",
            "shape Got\n  ok: boolean\nsend purchase_it(product_id: string, other{2}: option<string>): Got  needs client\ncomponent App\n  mutation got: Got\n  action start\n    send got = purchase_it({}=\"x\")\n",
        )],
        meant: "product_id",
        id: "call.arguments",
        owned: true,
    },
    Place {
        what: "a mutation sent into",
        files: &[(
            "main.pr",
            "shape Got\n  ok: boolean\nsend purchase_it(): Got  needs client\ncomponent App\n  mutation bought_it: Got\n  mutation other{2}: Got\n  action start\n    send {} = purchase_it()\n",
        )],
        meant: "bought_it",
        id: "name.unknown",
        // Each mutation is a line of its own, as a state is: no one line
        // declares them all.
        owned: false,
    },
    Place {
        what: "a function's parameter",
        files: &[(
            "main.pr",
            "fn half_of(whole_number: number, other{2}: option<number>): number = whole_number / 2\ncomponent App\n  derive half = half_of({}=4)\n",
        )],
        meant: "whole_number",
        id: "call.arguments",
        owned: true,
    },
    Place {
        what: "a component's prop in a route",
        files: &[(
            "main.pr",
            "routes nav\n  paywall \"/\"\n\ncomponent App\n  action finish\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Paywall({}=finish, other{2}=finish)\n\ncomponent Paywall\n  props\n    close_it: action\n    other{2}: action\n",
        )],
        meant: "close_it",
        id: "props.unknown",
        owned: true,
    },
    Place {
        what: "a shape's field in a literal",
        files: &[(
            "main.pr",
            "shape Price\n  amount_due: number\n  other{2}: option<number>\ncomponent App\n  derive price = Price({}=4)\n",
        )],
        meant: "amount_due",
        id: "shape.unknown_field",
        owned: true,
    },
    Place {
        what: "a shape's field read",
        files: &[(
            "main.pr",
            "shape Price\n  amount_due: number\n  other{2}: number\ncomponent App\n  derive price = Price(amount_due=4, other{2}=5)\n  derive due = price.{}\n",
        )],
        meant: "amount_due",
        id: "shape.unknown_field",
        owned: true,
    },
];

/// Whether `word` is near `name`, by the rule: not the same, and the same
/// letters in another case, the same words joined another way, or one
/// character added, removed or changed, or two neighbors swapped.
fn near(word: &str, name: &str) -> bool {
    word != name && (small(word) == small(name) || words(word) == words(name) || one_edit(word, name))
}

/// A name in small letters: each character as its whole small form, on its
/// own (`İ` is two characters, `Σ` is always `σ`).
fn small(name: &str) -> String {
    name.chars().flat_map(char::to_lowercase).collect()
}

/// Whether `c` is a capital: a letter whose small form is another (the
/// title capital `ǅ` too), or a capital with no small form.
fn capital(c: char) -> bool {
    c.is_uppercase() || small(&c.to_string()) != c.to_string()
}

/// A name's words, lowercased: split at each separator (`_` and `-`), and
/// before a capital that follows a character that is neither a capital nor
/// a separator. Nothing else is asked of a character.
fn words(name: &str) -> Vec<String> {
    let separator = |c: char| c == '_' || c == '-';
    let mut words = vec![String::new()];
    let mut previous: Option<char> = None;
    for c in name.chars() {
        if separator(c) {
            words.push(String::new());
        } else {
            if capital(c) && previous.is_some_and(|p| !capital(p) && !separator(p)) {
                words.push(String::new());
            }
            words.last_mut().expect("a word").extend(c.to_lowercase());
        }
        previous = Some(c);
    }
    words
}

fn one_edit(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let differ = |x: &[char], y: &[char]| x.iter().zip(y).filter(|(p, q)| p != q).count();
    match a.len() as isize - b.len() as isize {
        0 => {
            let changed = differ(&a, &b) == 1;
            let swapped = (0..a.len().saturating_sub(1)).any(|i| {
                let mut s = a.clone();
                s.swap(i, i + 1);
                s == b
            });
            changed || swapped
        }
        1 => (0..a.len()).any(|i| a[..i] == b[..i] && a[i + 1..] == b[i..]),
        -1 => (0..b.len()).any(|i| b[..i] == a[..i] && b[i + 1..] == a[i..]),
        _ => false,
    }
}

/// The misspellings of `name`, one of each kind, each near it by [`near`].
fn misspellings(name: &str) -> Vec<(&'static str, String)> {
    let chars: Vec<char> = name.chars().collect();
    let middle = chars.len() / 2;
    let other_case: String =
        chars.iter().map(|c| if c.is_uppercase() { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() }).collect();
    let joined = if name.contains('_') {
        // snake_case written as camelCase.
        let mut out = String::new();
        let mut up = false;
        for c in name.chars() {
            if c == '_' {
                up = true;
            } else if up {
                out.extend(c.to_uppercase());
                up = false;
            } else {
                out.push(c);
            }
        }
        out
    } else {
        // CamelCase written as Snake_case.
        let mut out = String::new();
        for (i, c) in name.chars().enumerate() {
            if i > 0 && c.is_uppercase() {
                out.push('_');
            }
            out.push(c);
        }
        out
    };
    let mut added = chars.clone();
    added.insert(middle, chars[middle]);
    let mut removed = chars.clone();
    removed.remove(middle);
    let mut changed = chars.clone();
    changed[middle] = if chars[middle] == 'q' { 'z' } else { 'q' };
    let mut swapped = chars.clone();
    let at = (1..chars.len() - 1).find(|&i| chars[i] != chars[i + 1]).expect("two different neighbors");
    swapped.swap(at, at + 1);
    let out = vec![
        ("another case", other_case),
        ("joined another way", joined),
        ("a character added", added.into_iter().collect()),
        ("a character removed", removed.into_iter().collect()),
        ("a character changed", changed.into_iter().collect()),
        ("two neighbors swapped", swapped.into_iter().collect()),
    ];
    for (kind, word) in &out {
        assert!(near(word, name), "{word} ({kind}) is near {name}");
    }
    out
}

/// `text` with `word` in its open place, and the other name of the
/// place spelled `other` (or `Other` for a component or a shape), or
/// `second` when one is given.
fn fill(text: &str, word: &str, second: Option<&str>) -> String {
    let (lower, upper) = second.map_or(("other", "Other"), |second| (second, second));
    text.replace("other{2}", lower).replace("Other{2}", upper).replace("{}", word)
}

/// The files of `place` with `word` written in it.
fn written(place: &Place, word: &str, second: Option<&str>) -> Vec<(String, String)> {
    place.files.iter().map(|(path, text)| (path.to_string(), fill(text, word, second))).collect()
}

fn handed(files: &[(String, String)]) -> Vec<(&str, &str)> {
    files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect()
}

/// The file the open word is in, and its place there.
fn place_of(place: &Place, word: &str, second: Option<&str>) -> (String, Span) {
    let (path, template) = place.files.iter().find(|(_, text)| text.contains("{}")).expect("a file with the word");
    let before = fill(template.split("{}").next().unwrap_or_default(), "", second);
    let line = before.matches('\n').count() as u32 + 1;
    let column = before.rsplit('\n').next().unwrap_or_default().chars().count() as u32 + 1;
    let end = Pos::new(line, column + word.chars().count() as u32);
    (path.strip_suffix(".pr").unwrap_or(path).to_string(), Span::new(Pos::new(line, column), end))
}

fn compile(files: &[(&str, &str)]) -> Result<(primer_plan::Plan, Vec<primer_compile::CompiledTest>), Refused> {
    compile_with_tests(files, "main", &HEADER)
}

/// The refusals of the program `place` holds with `word` written, and
/// which of them starts at the word: one of the place's id.
fn refused_at_word(place: &Place, word: &str, second: Option<&str>) -> (Vec<Refusal>, usize) {
    let files = written(place, word, second);
    let refused = match compile(&handed(&files)) {
        Ok(_) => panic!("{}: `{word}` compiles", place.what),
        Err(refused) => refused,
    };
    support::assert_places(&refused, &handed(&files), "main");
    let (file, at) = place_of(place, word, second);
    let at_word = refused.refusals.iter().position(|refusal| refusal.file == file && refusal.at.start == at.start);
    let at_word = at_word.unwrap_or_else(|| panic!("{}: `{word}`: none at {at:?}: {refused:#?}", place.what));
    assert_eq!(refused.refusals[at_word].id, place.id, "{}: `{word}`: {refused:#?}", place.what);
    (refused.refusals, at_word)
}

/// Each place compiles with the right name, and each misspelling of it is
/// refused once at the word, with the edit back to the right name, which
/// compiles to the plan of the right program.
#[test]
fn each_misspelling_gets_the_edit_back() {
    for place in PLACES {
        let right = written(place, place.meant, None);
        let plan = compile(&handed(&right)).unwrap_or_else(|refused| panic!("{}: the right program is refused: {refused:#?}", place.what)).0;
        for (kind, word) in misspellings(place.meant) {
            let wrong = written(place, &word, None);
            let (refusals, _) = refused_at_word(place, &word, None);
            assert_eq!(refusals.len(), 1, "{}: `{word}` ({kind}) is refused once: {refusals:#?}", place.what);
            let refusal = &refusals[0];
            let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("{}: `{word}` ({kind}) has no edit: {refusal:#?}", place.what));
            assert_eq!((edit.at, edit.text.as_str()), (place_of(place, &word, None).1, place.meant), "{}: `{word}` ({kind})", place.what);
            let (edited, answer) = support::run_edit(&handed(&wrong), refusal, compile).expect("an edit");
            assert_eq!(edited, right, "{}: `{word}` ({kind})", place.what);
            assert_eq!(answer.expect("the edited program compiles").0, plan, "{}: `{word}` ({kind})", place.what);
        }
    }
}

/// Places where a name the place takes is hidden, where the word is
/// written, by a nearer name of the same spelling that the place does not
/// take: the program, with `{}` where the word goes, and the hidden name.
const HIDDEN: &[(&str, &str, &str)] = &[
    (
        "a state written, hidden by what the action receives",
        "component App\n  state offer_due = false\n  action start(offer_due: boolean)\n    {} = true\n",
        "offer_due",
    ),
    (
        "an action run as a line, hidden by what the action receives",
        "component App\n  action buy_offer\n    exit\n  action start(buy_offer: boolean)\n    {}\n",
        "buy_offer",
    ),
    (
        "a function called, hidden by a derive",
        "fn half_of(x: number): number = x / 2\ncomponent App\n  derive half_of = 2\n  derive half = {}(4)\n",
        "half_of",
    ),
    (
        "a send into a mutation, hidden by a state",
        "shape Got\n  ok: boolean\nsend purchase_it(): Got  needs client\ncomponent App\n  state purchase_it = 1\n  mutation got: Got\n  action start\n    send got = {}()\n",
        "purchase_it",
    ),
    (
        "a mutation in `pending`, hidden by a received value",
        "shape Got\n  ok: boolean\ncomponent App\n  mutation bought_it: Got\n  action start(bought_it: number)\n    if pending({})\n      exit\n",
        "bought_it",
    ),
    (
        "a component a row of the stack shows, hidden by a state",
        "routes nav\n  done \"/done\"\n\ncomponent App\n  state ThanksPage = 1\n  view\n    for e in stack(nav) key=e.id\n      {}\n\ncomponent ThanksPage\n",
        "ThanksPage",
    ),
];

/// Where a name is hidden, the edit the refusal at the word gives, put in
/// place, leaves no refusal at the word: a name is offered only where,
/// written there, the place would take it.
#[test]
fn a_hidden_name_is_never_the_edit() {
    for (what, text, meant) in HIDDEN {
        let (path, template) = ("main.pr", *text);
        let before = template.split("{}").next().unwrap_or_default();
        let start = Pos::new(before.matches('\n').count() as u32 + 1, before.rsplit('\n').next().unwrap_or_default().chars().count() as u32 + 1);
        for (kind, word) in misspellings(meant) {
            let wrong = template.replace("{}", &word);
            let files = [(path, wrong.as_str())];
            let refused = match compile(&files) {
                Ok(_) => panic!("{what}: `{word}` ({kind}) compiles"),
                Err(refused) => refused,
            };
            support::assert_places(&refused, &files, "main");
            let Some(refusal) = refused.refusals.iter().find(|refusal| refusal.at.start == start) else {
                panic!("{what}: `{word}` ({kind}): none at the word: {refused:#?}");
            };
            let Some((_, answer)) = support::run_edit(&files, refusal, compile) else { continue };
            if let Err(again) = answer {
                let at_word = again.refusals.iter().find(|other| other.file == "main" && other.at.start == start);
                assert!(at_word.is_none(), "{what}: `{word}` ({kind}) edited to {:?}: {at_word:#?}", refusal.write);
            }
        }
    }
}

/// With two names spelled near the word, there is no edit.
#[test]
fn two_near_names_give_no_edit() {
    for place in PLACES {
        // The word is the right name without its last character: one
        // character from it, and one from `{meant without its last}` plus
        // another last character.
        let mut chars: Vec<char> = place.meant.chars().collect();
        let last = chars.pop().expect("a character");
        let word: String = chars.iter().collect();
        let second_last = if last == 'q' { 'z' } else { 'q' };
        let second = format!("{word}{second_last}");
        assert!(near(&word, place.meant) && near(&word, &second));
        let (refusals, at_word) = refused_at_word(place, &word, Some(&second));
        let refusal = &refusals[at_word];
        assert!(refusal.write.is_none(), "{}: `{word}` near `{}` and `{second}`: {refusal:#?}", place.what, place.meant);
    }
}

/// With nothing near the word, there is no edit; where the place takes a
/// set the author declared, the refusal points at it.
#[test]
fn a_word_near_nothing_gets_no_edit() {
    for place in PLACES {
        let word = "zzzzzzzz";
        let (refusals, at_word) = refused_at_word(place, word, None);
        let refusal = &refusals[at_word];
        assert!(refusal.write.is_none(), "{}: {refusal:#?}", place.what);
        assert_eq!(!refusal.also.is_empty(), place.owned, "{}: {refusal:#?}", place.what);
    }
}

/// A value of an `enum<…>` is quoted text. Where the enum is wanted, a
/// member written bare is told to be quoted (`value.unquoted`), and a bare
/// word spelled near one member is given that member, quoted
/// (`enum.not_member`). Either edit compiles to the plan of the program
/// written with the member quoted.
#[test]
fn a_bare_word_where_an_enum_is_wanted_gets_the_member_quoted() {
    let program = |value: &str| format!("component App\n  state plan: enum<\"annual_plan\", \"monthly\"> = {value}\n");
    let right = program("\"annual_plan\"");
    let plan = compile(&[("main.pr", right.as_str())]).unwrap_or_else(|refused| panic!("the right program is refused: {refused:#?}")).0;
    for (word, id, by) in [("annual_plan", "value.unquoted", Written::ValueUnquoted), ("anual_plan", "enum.not_member", Written::ValueNotMember)] {
        let wrong = program(word);
        let files = [("main.pr", wrong.as_str())];
        let refused = compile(&files).expect_err("a bare word");
        support::assert_places(&refused, &files, "main");
        let start = line_column(&wrong, wrong.rfind(word).expect("the word is written"));
        let [refusal] = refused.refusals.as_slice() else { panic!("`{word}`: one refusal: {refused:#?}") };
        assert_eq!((refusal.id, refusal.at.start, refusal.written), (id, start, Some(by)), "`{word}`: {refusal:#?}");
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("`{word}` has no edit: {refusal:#?}"));
        assert_eq!(edit.text, "\"annual_plan\"", "`{word}`");
        let (edited, answer) = support::run_edit(&files, refusal, compile).expect("an edit");
        assert_eq!(edited, vec![("main.pr".to_string(), right.clone())], "`{word}`");
        assert_eq!(answer.expect("the edited program compiles").0, plan, "`{word}`");
    }
}

/// A word too short to judge gets no edit.
#[test]
fn a_short_word_gets_no_edit() {
    let files = vec![("main.pr".to_string(), "component App\n  state ab = 1\n  derive shown = a\n".to_string())];
    let refused = compile(&handed(&files)).expect_err("refused");
    assert!(refused.refusals.iter().all(|refusal| refusal.write.is_none()), "{refused:#?}");
}

/// Words written for a name with letters whose small form is more than one
/// character (`İ`), or another letter (`ẞ`, `Σ`), or that are a capital
/// and a small letter in one (`ǅ`): the word, the name, and whether it is
/// near by the rule.
const LETTERS: &[(&str, &str, bool)] = &[
    ("İİİ", "iii", false),
    ("İii", "iii", true),
    ("offerİtem", "offer_item", false),
    ("STRAẞE", "straße", true),
    ("STRAẞE", "strasse", false),
    ("straße", "strasse", false),
    ("ΣΟΦΟΣ", "σοφοσ", true),
    ("ΣΟΦΟΣ", "σοφος", false),
    ("λόγοσ", "λόγος", true),
    ("Ǆungla", "ǆungla", true),
    ("ǅungla", "ǆungla", true),
    ("kniǆaǅep", "kniǆa_ǆep", true),
    ("kniǆaǅepǅa", "kniǆa_ǆep_ǆa", true),
    ("fooϒbarϒ", "foo_ϒbar_ϒ", true),
    // A capital starts a word after any character of a name that is
    // neither a capital nor a separator: a digit of another script, a
    // number that is no digit, a mark, a letter with no case.
    ("foo\u{661}Bar", "foo\u{661}_bar", true),
    ("foo\u{661}Bar", "foo\u{661}barx", false),
    ("x\u{b2}Total", "x\u{b2}_total", true),
    ("foo\u{345}Bar", "foo\u{345}_bar", true),
    ("名前Bar", "名前_bar", true),
    ("fooⅫbar", "foo_ⅻbar", true),
    ("ⅫBar", "ⅻ_bar", false),
    ("HTTPServer", "http_server", false),
];

/// With two names declared that a word is each near, one by its words and
/// one by an edit, the word is given no edit, whatever characters stand
/// before its capital.
#[test]
fn a_word_near_two_names_by_its_words_and_an_edit_gets_no_edit() {
    for (word, by_words, by_edit) in [
        ("foo\u{661}Bar", "foo\u{661}_bar", "foo\u{661}Barx"),
        ("x\u{b2}Total", "x\u{b2}_total", "x\u{b2}Totals"),
        ("名前Bar", "名前_bar", "名前Barx"),
    ] {
        assert!(near(word, by_words) && near(word, by_edit), "`{word}` is near both by the rule");
        let source = format!("component App\n  state {by_words} = 1\n  state {by_edit} = 2\n  derive shown = {word}\n");
        let files = [("main.pr", source.as_str())];
        let refused = compile(&files).expect_err("an unknown name");
        support::assert_places(&refused, &files, "main");
        let start = Pos::new(4, "  derive shown = ".chars().count() as u32 + 1);
        let at_word: Vec<&Refusal> = refused.refusals.iter().filter(|refusal| refusal.at.start == start).collect();
        let [refusal] = at_word.as_slice() else { panic!("`{word}`: one refusal at the word: {refused:#?}") };
        assert!(refusal.write.is_none(), "`{word}` is near two names: {refusal:#?}");
    }
}

/// With a name of such letters declared, a word is given the edit to it
/// only where the rule finds it near, and the edit put in place compiles
/// to the plan of the program written with the name.
#[test]
fn letters_with_long_or_odd_small_forms_get_an_edit_only_when_near() {
    let program = |state: &str, read: &str| format!("component App\n  state {state} = 1\n  derive shown = {read}\n");
    for &(word, name, meant) in LETTERS {
        assert_eq!(near(word, name), meant, "`{word}` for `{name}` by the rule");
        let right = program(name, name);
        let plan = compile(&[("main.pr", right.as_str())]).unwrap_or_else(|refused| panic!("`{name}` is refused: {refused:#?}")).0;
        let wrong = program(name, word);
        let files = [("main.pr", wrong.as_str())];
        let refused = compile(&files).expect_err("an unknown name");
        support::assert_places(&refused, &files, "main");
        let start = Pos::new(3, "  derive shown = ".chars().count() as u32 + 1);
        let at_word: Vec<&Refusal> = refused.refusals.iter().filter(|refusal| refusal.at.start == start).collect();
        let [refusal] = at_word.as_slice() else { panic!("`{word}` for `{name}`: one refusal at the word: {refused:#?}") };
        if !meant {
            assert!(refusal.write.is_none(), "`{word}` is not near `{name}`: {refusal:#?}");
            continue;
        }
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("`{word}` for `{name}` has no edit: {refusal:#?}"));
        assert_eq!(edit.text, name, "`{word}`");
        let (edited, answer) = support::run_edit(&files, refusal, compile).expect("an edit");
        assert_eq!(edited, vec![("main.pr".to_string(), right.clone())], "`{word}` for `{name}`");
        assert_eq!(answer.expect("the edited program compiles").0, plan, "`{word}` for `{name}`");
    }
}

// ---- Places that take more than one kind of name ---------------------------

/// One kind of name a place takes, or does not: what it is, and the text
/// that declares it, by marker of the program, with `@` for its name; and
/// what is written after the word where it is the name meant.
struct Kind {
    what: &'static str,
    parts: &'static [(&'static str, &'static str)],
    value: &'static str,
}

const fn kind(what: &'static str, parts: &'static [(&'static str, &'static str)]) -> Kind {
    Kind { what, parts, value: "" }
}

/// A place that takes names of more than one kind: the program, with `{}`
/// where the word is written and markers where declarations go; how a
/// declared name is written there (`%` for it); the kinds it takes, the
/// first the one each other is set beside; kinds near the word that it
/// does not take; the words of the language it takes, each with how it is
/// written; and words it does not take.
struct Mixed {
    what: &'static str,
    program: &'static str,
    form: &'static str,
    kinds: &'static [Kind],
    out: &'static [Kind],
    words: &'static [(&'static str, &'static str)],
    out_words: &'static [&'static str],
}

const MARKERS: [&str; 6] = ["<top>", "<member>", "<props>", "<give>", "<receives>", "<params>"];

/// The word written, and the two names near it each kind is given.
const WORD: &str = "offer_dux";
const FIRST: &str = "offer_dua";
const SECOND: &str = "offer_dub";

const STATE: Kind = kind("a state", &[("<member>", "  state @ = 1\n")]);
const ACTION_EXITS: Kind = kind("an action", &[("<member>", "  action @\n    exit\n")]);
const ACTION_RUNS_PROP: Kind = kind("an action", &[("<member>", "  action @\n    done_it\n")]);
const ACTION_PROP: Kind = kind("an action prop", &[("<props>", "    @: action\n"), ("<give>", ", @=finish")]);
const NUMBER_PROP: Kind = kind("a prop that is not an action", &[("<props>", "    @: number\n"), ("<give>", ", @=1")]);
const SHAPE: Kind = kind("a shape", &[("<top>", "shape @\n  y: number\n")]);
const ANSWERED: Kind = kind("a send with an answer type", &[("<top>", "shape @_answer\n  ok: boolean\nsend client @(): @_answer\n")]);
const REQUESTS: &[(&str, &str)] = &[("exit", "%")];
const TYPE_WORDS: &[(&str, &str)] = &[("number", "%"), ("boolean", "%"), ("string", "%"), ("duration", "%"), ("moment", "%")];

const MIXED: &[Mixed] = &[
    Mixed {
        what: "a value read in a component",
        program: "<top>routes nav\n  shown \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Card(title=\"t\"<give>)\n\ncomponent Card\n  props\n    title: string\n<props><member>  derive shown = {}\n",
        form: "%",
        kinds: &[
            STATE,
            kind("a prop", &[("<props>", "    @: number\n"), ("<give>", ", @=1")]),
            kind("a derive", &[("<member>", "  derive @ = 1\n")]),
            kind("a fact", &[("<top>", "derive @ = 1\n")]),
            kind("a resource", &[("<top>", "resource client @: number\n")]),
        ],
        out: &[SHAPE, kind("a function", &[("<top>", "fn @(x: number): number = x\n")])],
        words: &[],
        out_words: &["pending"],
    },
    Mixed {
        what: "a value read in an action",
        program: "<top>component App\n  state seen = 1\n<member>  action start<receives>\n    seen = {}\n",
        form: "%",
        kinds: &[kind("a value the action receives", &[("<receives>", "(@: number)")]), kind("a state", &[("<member>", "  state @ = 2\n")])],
        out: &[],
        words: &[],
        out_words: &[],
    },
    Mixed {
        what: "a value read in a function's body",
        program: "<top>fn pick(n: number<params>): number = {}\ncomponent App\n",
        form: "%",
        kinds: &[kind("a parameter", &[("<params>", ", @: number")])],
        out: &[kind("a fact", &[("<top>", "derive @ = 1\n")])],
        words: &[],
        out_words: &[],
    },
    Mixed {
        what: "a call for a value",
        program: "<top>resource started_at: moment  needs client\ncomponent App\n  derive shown = {}\n",
        form: "%(x=4)",
        kinds: &[kind("a function", &[("<top>", "fn @(x: number): number = x\n")]), kind("a shape", &[("<top>", "shape @\n  x: number\n")])],
        out: &[],
        words: &[("since", "%(started_at)")],
        out_words: &[],
    },
    Mixed {
        what: "a line of the root",
        program: "<top>component App\n<member>  action start\n    {}\n",
        form: "%",
        kinds: &[ACTION_EXITS, kind("a send", &[("<top>", "send server @()\n")])],
        out: &[ANSWERED],
        words: REQUESTS,
        out_words: &[],
    },
    Mixed {
        what: "a line of a screen",
        program: "routes nav\n  shown \"/\"\n\ncomponent App\n  action finish\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Card(done_it=finish<give>)\n<top>\ncomponent Card\n  props\n    done_it: action\n<props><member>  action start\n    {}\n",
        form: "%",
        kinds: &[ACTION_RUNS_PROP, ACTION_PROP],
        out: &[NUMBER_PROP, ANSWERED],
        words: &[],
        out_words: &["exit"],
    },
    Mixed {
        what: "what a tap runs",
        program: "routes nav\n  shown \"/\"\n\ncomponent App\n  action finish\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Card(done_it=finish<give>)\n\ncomponent Card\n  props\n    done_it: action\n<props><member>  view\n    column\n      button id=\"b\" press={} label=\"B\"\n",
        form: "%",
        kinds: &[ACTION_RUNS_PROP, ACTION_PROP],
        out: &[NUMBER_PROP],
        words: &[],
        out_words: &["exit"],
    },
    Mixed {
        what: "a parameter's type",
        program: "<top>fn pick(x: {}): number = 1\ncomponent App\n",
        form: "%",
        kinds: &[SHAPE],
        out: &[],
        words: TYPE_WORDS,
        out_words: &["variant", "open"],
    },
    Mixed {
        what: "a state's type",
        program: "<top>component App\n<member>  state plans: {}[] = []\n",
        form: "%",
        kinds: &[SHAPE],
        out: &[],
        words: &[],
        out_words: &[],
    },
    Mixed {
        what: "a resource's type",
        program: "<top>resource r: {}  needs client\ncomponent App\n",
        form: "%",
        kinds: &[SHAPE],
        out: &[],
        words: &[],
        out_words: &["variant", "open"],
    },
    Mixed {
        what: "a name given to a send with an answer type",
        program: "<top>shape Got\n  ok: boolean\nsend purchase_it(<params>): Got  needs client\ncomponent App\n  mutation got: Got\n  action start\n    send got = purchase_it({})\n",
        form: "%",
        kinds: &[Kind { what: "a parameter", parts: &[("<params>", "@: option<string>")], value: "=some(\"x\")" }],
        out: &[],
        words: &[],
        out_words: &[],
    },
];

/// `place` with each kind of `declared` given its name, and `word` written
/// where the word goes, as the place writes a name, followed by `value`.
fn mixed(place: &Mixed, declared: &[(&Kind, &str)], form: &str, word: &str, value: &str) -> String {
    let mut text = place.program.replace("{}", &format!("{}{value}", form.replace('%', word)));
    for marker in MARKERS {
        let fill: String = declared
            .iter()
            .flat_map(|(kind, name)| kind.parts.iter().filter(|(at, _)| *at == marker).map(move |(_, part)| part.replace('@', name)))
            .collect();
        text = text.replace(marker, &fill);
    }
    text
}

/// The one refusal of `text` at `word`, which the program does not
/// compile with.
fn refused_at(what: &str, text: &str, word: &str) -> Refusal {
    let files = [("main.pr", text)];
    let refused = compile(&files).expect_err(what);
    support::assert_places(&refused, &files, "main");
    let start = line_column(text, text.find(word).expect("the word is written"));
    let at_word: Vec<&Refusal> = refused.refusals.iter().filter(|refusal| refusal.file == "main" && refusal.at.start == start).collect();
    let [refusal] = at_word.as_slice() else { panic!("{what}: one refusal at `{word}`:\n{text}\n{refused:#?}") };
    (*refusal).clone()
}

/// `text`, with `word` written, is refused there with no edit.
fn gives_no_edit(what: &str, text: &str, word: &str) {
    let refusal = refused_at(what, text, word);
    assert!(refusal.write.is_none(), "{what}: `{word}`:\n{text}\n{refusal:#?}");
}

/// `text`, with `word` written, is refused there with the edit to
/// `meant`, and edited it compiles.
fn gives_edit(what: &str, text: &str, word: &str, meant: &str) {
    let refusal = refused_at(what, text, word);
    let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("{what}: `{word}` has no edit:\n{text}\n{refusal:#?}"));
    assert_eq!(edit.text, meant, "{what}:\n{text}");
    let files = [("main.pr", text)];
    let (edited, answer) = support::run_edit(&files, &refusal, compile).expect("an edit");
    assert_eq!(edited, vec![("main.pr".to_string(), text.replacen(word, meant, 1))], "{what}");
    if let Err(refused) = answer {
        panic!("{what}: edited to `{meant}`, it is refused:\n{}\n{refused:#?}", edited[0].1);
    }
}

/// Where a place takes names of more than one kind, a name of each kind
/// is in the set it suggests from, and nothing else is: set beside a name
/// of the first kind, both equally near the word, there is no edit; with
/// either alone, the edit is to it, and the edited program compiles. A
/// word of the language the place takes is the same: beside a declared
/// name as near, no edit; alone, the edit to it. A kind or a word the
/// place does not take, beside a name it does, leaves the edit to that
/// name.
#[test]
fn a_place_suggests_from_every_kind_of_name_it_takes_and_no_other() {
    for place in MIXED {
        let first = &place.kinds[0];
        for other in &place.kinds[1..] {
            let what = format!("{}: {} beside {}", place.what, other.what, first.what);
            let both = mixed(place, &[(first, FIRST), (other, SECOND)], place.form, WORD, first.value);
            gives_no_edit(&what, &both, WORD);
            gives_edit(&what, &mixed(place, &[(other, SECOND)], place.form, WORD, other.value), WORD, SECOND);
        }
        let what = format!("{}: {} alone", place.what, first.what);
        gives_edit(&what, &mixed(place, &[(first, FIRST)], place.form, WORD, first.value), WORD, FIRST);
        for out in place.out {
            let what = format!("{}: {} beside {}, which it does not take", place.what, first.what, out.what);
            gives_edit(&what, &mixed(place, &[(first, FIRST), (out, SECOND)], place.form, WORD, first.value), WORD, FIRST);
        }
        for (word, form) in place.words {
            // `{word}x`, near the word and near `{word}y`.
            let (written, declared) = (format!("{word}x"), format!("{word}y"));
            let what = format!("{}: the word `{word}` beside {}", place.what, first.what);
            gives_no_edit(&what, &mixed(place, &[(first, &declared)], form, &written, first.value), &written);
            gives_edit(&what, &mixed(place, &[], form, &written, ""), &written, word);
        }
        for word in place.out_words {
            let (written, declared) = (format!("{word}x"), format!("{word}y"));
            let what = format!("{}: the word `{word}`, which it does not take, beside {}", place.what, first.what);
            gives_edit(&what, &mixed(place, &[(first, &declared)], place.form, &written, first.value), &written, &declared);
        }
    }
}

/// A word in reach of nothing the place takes is looked for in three sets,
/// in order, and only the first gives an edit: a name the place takes in
/// reach, then a name the place takes that another file or a library
/// declares at its top, which the refusal names with the `use` line that
/// brings it in, then a name in reach of another kind, which the refusal
/// names with that kind's own remedy.
#[test]
fn the_sets_of_near_names_are_tried_in_order() {
    let library = "component App\n  resource free = produc(ios=\"a\", android=\"b\")\n";
    let refusal = refused_at("a library's source, brought in by nothing", library, "produc");
    assert!(refusal.write.is_none(), "{refusal:#?}");
    assert_eq!(refusal.written, Some(Written::NearNotBrought), "{refusal:#?}");
    let other_kind = "component App\n  derive d = twic\n\nfn twice(x: number): number = x * 2\n";
    let refusal = refused_at("a function, read as a value", other_kind, "twic");
    assert!(refusal.write.is_none(), "{refusal:#?}");
    assert_eq!((refusal.id, refusal.written), ("name.unknown", Some(Written::CallableRead)), "{refusal:#?}");
    // A name the place takes in reach comes before a library's.
    let taken = "component App\n  resource free = produc(ios=\"a\", android=\"b\")\n\nsource produce(ios: string, android: string): number  needs client\n";
    gives_edit("a source in reach beside a library's", taken, "produc", "produce");
    // A library's name the place takes comes before a name of another
    // kind in reach.
    let beside = "component App\n  resource free = produc(ios=\"a\", android=\"b\")\n  state producx = 1\n";
    let refusal = refused_at("a library's source beside a state", beside, "produc");
    assert!(refusal.write.is_none(), "{refusal:#?}");
    assert_eq!(refusal.written, Some(Written::NearNotBrought), "{refusal:#?}");
}

/// A name another file declares, whose spelling already names something
/// in reach here, is offered by nothing: written here, it would still be
/// what is in reach. `redd` with `fn red` in reach and `derive red = 1`
/// in another file is answered as `red` written there, a function read as
/// a value; with no `fn red`, the fact is offered with its `use`.
#[test]
fn a_name_of_another_file_spelled_as_one_in_reach_is_not_offered() {
    let colors = "derive red = 1\n";
    let main = "component App\n  derive d = redd\n\nfn red(): number = 1\n";
    let files = [("main.pr", main), ("colors.pr", colors)];
    let refused = compile(&files).expect_err("`redd` is refused");
    let start = line_column(main, main.find("redd").expect("the word is written"));
    let at_word: Vec<&Refusal> = refused.refusals.iter().filter(|refusal| refusal.file == "main" && refusal.at.start == start).collect();
    let [refusal] = at_word.as_slice() else { panic!("{refused:#?}") };
    assert!(refusal.write.is_none(), "{refusal:#?}");
    assert_eq!((refusal.id, refusal.written), ("name.unknown", Some(Written::CallableRead)), "{refusal:#?}");
    assert!(refusal.message.contains("`red`, spelled near it, is a function"), "{refusal:#?}");
    let main = "component App\n  derive d = redd\n";
    let files = [("main.pr", main), ("colors.pr", colors)];
    let refused = compile(&files).expect_err("`redd` is refused");
    let [refusal] = refused.refusals.as_slice() else { panic!("{refused:#?}") };
    assert_eq!(refusal.written, Some(Written::NearNotBrought), "{refusal:#?}");
}

/// What another file of a program declares, by kind: the kind, the name it
/// declares, and the file.
const OTHER_KINDS: [(&str, &str, &str); 10] = [
    ("function", "total", "fn total(): number = 1\n"),
    ("shape", "Total", "shape Total\n  n: option<number>\n"),
    ("derive", "total", "derive total = 3\n"),
    ("source of the server", "total", "source total(): number  needs server\n"),
    ("source of the app", "total", "source total(): number  needs client\n"),
    ("send with an answer type", "total", "send total(): number  needs server\n"),
    ("send with no answer type", "total", "send total()  needs server\n"),
    ("event", "total", "event client total()\n"),
    ("resource a host hands in", "total", "resource total: number  needs server\n"),
    ("component", "Total", "component Total\n  view\n    text \"x\"\n"),
];

/// The root of each place, `App`, which `on started` leaves.
const APP: &str = "event client started()\n\ncomponent App\n<member>  on started\n    leave\n  action leave\n<line>    exit\n";

/// Where a name is written, `{w}`, one place for each that answers a name
/// nothing in reach names through the owner: what is written at the top
/// of `main.pr`, in its root (`<member>`), in the root's action
/// (`<line>`), and the steps of a test of `main.test.pr`, where it has
/// one.
const OTHER_PLACES: [OtherPlace; 34] = [
    OtherPlace::root("a value read", "  derive d = {w}\n"),
    OtherPlace::root("a field read", "  derive d = {w}.n\n"),
    OtherPlace::root("a call for a value", "  derive d = {w}()\n"),
    OtherPlace::root("`pending` of a value", "  derive d = pending({w})\n"),
    OtherPlace::root("a type", "  state s: {w}? = none\n"),
    OtherPlace::top("a function's body", "fn f(x: number): number = {w}\n\n"),
    OtherPlace::top("a call in a function's body", "fn f(x: number): number = {w}()\n\n"),
    OtherPlace::top("a parameter's type", "fn f(x: {w}): number = 1\n\n"),
    OtherPlace::line("a line of an action", "    {w}()\n"),
    OtherPlace::line("a line of an action, its name alone", "    {w}\n"),
    OtherPlace::line("a state written", "    {w} = 1\n"),
    OtherPlace::line("a resource refreshed", "    refresh {w}\n"),
    OtherPlace { what: "a send sent into a mutation", top: "", member: "  mutation m: number\n", line: "    send m = {w}()\n", after: "", pane: "", test: "" },
    OtherPlace { what: "a mutation sent into", top: "send ask(): number  needs server\n\n", member: "", line: "    send {w} = ask()\n", after: "", pane: "", test: "" },
    OtherPlace::root("what an event hears", "  on started\n    {w}\n"),
    OtherPlace::root("what a mutation runs once it lands", "  mutation m: number  then {w}\n"),
    OtherPlace::root("what a task's schedule runs", "  state due = false\n  task w  when due\n    after(1h, {w})\n"),
    OtherPlace::viewed("an action prop a row fills", "  view\n    for e in stack(nav) key=e.id\n      Card(go={w})\n\ncomponent Card\n  props\n    go: action\n  view\n    text \"x\"\n"),
    OtherPlace::pane("what a tap runs", "  view\n    button id=\"b\" press={w}\n      text \"x\"\n"),
    OtherPlace::pane("what a change runs", "  state s = \"\"\n  view\n    input id=\"i\" value=s change={w} label=\"L\" type=\"email\"\n"),
    OtherPlace::pane("an action prop a use fills", "  view\n    Card(go={w})\n\ncomponent Card\n  props\n    go: action\n  view\n    text \"x\"\n"),
    OtherPlace::root("the source a resource asks", "  resource r: number = {w}()\n"),
    OtherPlace::top("a `let` of steps, a call", "send probe()  needs server\n  let v = {w}()\n\n"),
    OtherPlace::top("a `let` of steps, a value", "send probe()  needs server\n  let v = {w}\n\n"),
    OtherPlace::test("a test's answer", "  {w} answers 1\n"),
    OtherPlace::test("a test's failure", "  {w} fails\n"),
    OtherPlace::called("a called test's answer", "  {w} answers 1\n"),
    OtherPlace::called("`expect sent` of a called test", "  expect sent {w}\n"),
    OtherPlace::test("`expect owed`", "  expect owed {w}\n"),
    OtherPlace::test("`expect sent`", "  expect sent {w}\n"),
    OtherPlace::test("`expect called`", "  expect called {w}\n"),
    OtherPlace::test("`expect state`", "  expect state {w} == 1\n"),
    OtherPlace::test("`expect state` of what is pending", "  expect state not pending({w})\n"),
    OtherPlace::test("`expect state` of a field", "  expect state {w}.n == 1\n"),
];

/// One place of [`OTHER_PLACES`]: what is written at the top of
/// `main.pr`, in its root before its first member, in its action, after
/// the root's last member (a view, then any other component), in `Pane`,
/// a component the root's view draws ([`PANE`]), and as the steps of a
/// test.
struct OtherPlace {
    what: &'static str,
    top: &'static str,
    member: &'static str,
    line: &'static str,
    after: &'static str,
    pane: &'static str,
    test: &'static str,
}

/// The root's view, which draws `Pane` on each row of its stack, and the
/// header of `Pane`, for a place written in a component that is not the
/// root ([`OtherPlace::pane`]).
const PANE: &str = "  view\n    for e in stack(nav) key=e.id\n      Pane()\n\ncomponent Pane\n";

/// The routes of a root whose view draws its stack ([`OtherPlace::viewed`]).
const ROUTES: &str = "routes nav\n  home \"/home\"\n\n";

/// What a test that starts with `call` calls: a send whose steps send
/// `tell` and wait for nothing, which the root sends.
const PROBE: &str = "send tell(text: string)  needs server\n\nsend probe()  needs server\n  tell(text=\"a\")\n\n";

impl OtherPlace {
    const fn top(what: &'static str, top: &'static str) -> Self {
        OtherPlace { what, top, member: "", line: "", after: "", pane: "", test: "" }
    }

    const fn root(what: &'static str, member: &'static str) -> Self {
        OtherPlace { what, top: "", member, line: "", after: "", pane: "", test: "" }
    }

    const fn line(what: &'static str, line: &'static str) -> Self {
        OtherPlace { what, top: "", member: "", line, after: "", pane: "", test: "" }
    }

    const fn test(what: &'static str, step: &'static str) -> Self {
        OtherPlace { what, top: "", member: "", line: "", after: "", pane: "", test: step }
    }

    /// What the root's view writes, `view` first: a root with a view has
    /// routes ([`ROUTES`]).
    const fn viewed(what: &'static str, view: &'static str) -> Self {
        OtherPlace { what, top: ROUTES, member: "", line: "", after: view, pane: "", test: "" }
    }

    /// What `Pane`, a component of the root's stack, writes after its
    /// header, a view of its own among it.
    const fn pane(what: &'static str, pane: &'static str) -> Self {
        OtherPlace { what, top: ROUTES, member: "", line: "", after: "", pane, test: "" }
    }

    /// A step of a test that starts with `call probe` ([`PROBE`]).
    const fn called(what: &'static str, step: &'static str) -> Self {
        OtherPlace { what, top: PROBE, member: "", line: "    probe()\n", after: "", pane: "", test: step }
    }

    /// `main.pr` and `main.test.pr` with `word` written, the second
    /// empty where the place has no test, and the file the word is written
    /// in.
    fn written(&self, word: &str) -> (String, String, &'static str) {
        let pane = if self.pane.is_empty() { String::new() } else { format!("{PANE}{}", self.pane) };
        let main = format!("{}{}{}{pane}", self.top, APP.replace("<member>", self.member).replace("<line>", self.line), self.after).replace("{w}", word);
        let first = if self.top == PROBE { "  call probe\n" } else { "  event started\n" };
        let test = if self.test.is_empty() { String::new() } else { format!("test \"t\"\n{first}{}", self.test.replace("{w}", word)) };
        (main, test, if self.test.is_empty() { "main" } else { "main.test" })
    }
}

/// The refusal of the place written with `word`, `other.pr` holding
/// `other`, at the first `word` of the file it is written in, if any.
fn refused_at_place(place: &OtherPlace, other: &str, word: &str) -> Option<Refusal> {
    let (main, test, file) = place.written(word);
    let mut files = vec![("main.pr", main.as_str()), ("other.pr", other)];
    if !test.is_empty() {
        files.push(("main.test.pr", test.as_str()));
    }
    let refused = compile(&files).err()?;
    let text = if test.is_empty() { &main } else { &test };
    let start = line_column(text, text.find(word).expect("the word is written"));
    refused.refusals.into_iter().find(|refusal| refusal.file == file && refusal.at.start == start)
}

/// The refusal of `main` beside `other` at the first `word` in `main`, if
/// any.
fn refused_at_word_of(main: &str, other: &str, word: &str) -> Option<Refusal> {
    let files = [("main.pr", main), ("other.pr", other)];
    let refused = compile(&files).err()?;
    let start = line_column(main, main.find(word).expect("the word is written"));
    refused.refusals.into_iter().find(|refusal| refusal.file == "main" && refusal.at.start == start)
}

/// The `use` line a `use.missing` answer gives: its edit, or, in a test
/// file, which takes none, the line its fix names.
fn use_line_of(refusal: &Refusal) -> Option<String> {
    if refusal.id != "use.missing" {
        return None;
    }
    if let Some(edit) = &refusal.write {
        return Some(edit.text.trim().to_string());
    }
    refusal.fix.split('`').find(|part| part.starts_with("use ")).map(str::to_string)
}

/// The files a fix names, written `name.pr`.
fn files_named(fix: &str) -> Vec<&str> {
    fix.split('`').filter(|part| part.ends_with(".pr") && !part.contains(' ')).collect()
}

/// The second set of near names is the candidates `use.missing` answers
/// by: for each kind of declaration in another file and each place that
/// answers a name through the owner, a name spelled near it is offered
/// with its `use` line exactly where the name spelled right is answered
/// `use.missing` with that line, into the same file.
#[test]
fn a_name_of_another_file_is_offered_exactly_where_use_missing_brings_it_in() {
    let mut wrong = Vec::new();
    let mut offered = Vec::new();
    for (kind, name, other) in OTHER_KINDS {
        for place in &OTHER_PLACES {
            let what = format!("{kind} / {}", place.what);
            let exact = refused_at_place(place, other, name);
            let lacked = exact.as_ref().and_then(use_line_of);
            let word = format!("{name}q");
            let Some(refusal) = refused_at_place(place, other, &word) else {
                wrong.push(format!("{what}: `{word}` is not refused where it is written"));
                continue;
            };
            let brought = (refusal.written == Some(Written::NearNotBrought)).then_some(&refusal.fix);
            match (&lacked, brought) {
                (Some(line), Some(fix)) if fix.contains(&format!("`{line}`")) => {
                    let into = exact.as_ref().map(|exact| files_named(&exact.fix)).unwrap_or_default();
                    if into.iter().all(|file| fix.contains(&format!("`{file}`"))) {
                        offered.push(what);
                    } else {
                        wrong.push(format!("{what}: `use.missing` brings it into {into:?}; spelled near, {fix}"));
                    }
                }
                (None, None) => {}
                _ => wrong.push(format!("{what}: written exactly, the `use` line {lacked:?}; spelled near, {}: {}", refusal.fix, refusal.message)),
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(offered.iter().any(|what| what.contains("expect")) && offered.len() >= 10, "offered at {offered:?}");
}

/// What a program declares in reach, by kind: the kind, the name, and
/// what is written at the top of `main.pr`, in its root, and after the
/// root. The libraries' names carry rules of their own (a count, a value
/// that may be `none`, a send with no answer).
const IN_REACH: [(&str, &str, &str, &str, &str); 39] = [
    ("a function", "total", "fn total(): number = 1\n\n", "", ""),
    ("a shape", "Total", "shape Total\n  n: option<number>\n\n", "", ""),
    ("a fact", "total", "derive total = 3\n\n", "", ""),
    ("a state of a list", "total", "", "  state total: number[] = []\n", ""),
    ("a source of the server", "total", "source total(): number  needs server\n\n", "", ""),
    ("a source of the app", "total", "source total(): number  needs client\n\n", "", ""),
    ("a send with an answer type", "total", "send total(): number  needs server\n\n", "", ""),
    ("a send with no answer type", "total", "send total()  needs server\n\n", "", ""),
    ("an event", "total", "event client total()\n\n", "", ""),
    ("a resource a host hands in", "total", "resource total: number  needs server\n\n", "", ""),
    ("a resource that may be none", "total", "resource total: option<number>  needs server\n\n", "", ""),
    ("a component", "Total", "", "", "\ncomponent Total\n  view\n    text \"x\"\n"),
    ("a state", "total", "", "  state total = 1\n", ""),
    ("a state that may be none", "total", "", "  state total: option<number> = none\n", ""),
    ("a derive", "total", "", "  derive total = 1\n", ""),
    ("a mutation", "total", "", "  mutation total: number\n", ""),
    ("an action", "total", "", "  action total\n    exit\n", ""),
    ("an action that takes a value", "total", "", "  action total(n: number)\n    exit\n", ""),
    ("a resource asking a source", "total", "source fetch(): number  needs server\n\n", "  resource total: number = fetch()\n", ""),
    ("a count", "count", "use count from \"nuxie/person\"\n\n", "", ""),
    ("a resource asking a count", "total", "use count from \"nuxie/person\"\n\n", "  resource total: number = count(\"x\")\n", ""),
    ("the person", "customer", "use customer from \"nuxie/person\"\n\n", "", ""),
    ("a check of access", "access", "use access from \"nuxie/person\"\n\n", "", ""),
    ("when the person was last seen", "last_seen", "use last_seen from \"nuxie/person\"\n\n", "", ""),
    ("how long the person was away", "away", "use away from \"nuxie/person\"\n\n", "", ""),
    ("a tracked event", "track", "use track from \"nuxie/person\"\n\n", "", ""),
    ("an assigned variant", "assigned", "use assigned from \"nuxie/experiments\"\n\n", "", ""),
    ("an exposure", "exposed", "use exposed from \"nuxie/experiments\"\n\n", "", ""),
    ("answers submitted", "submit", "use submit from \"nuxie/responses\"\n\n", "", ""),
    ("a response", "response", "use response from \"nuxie/responses\"\n\n", "", ""),
    ("a segment", "in_segment", "use in_segment from \"nuxie/segments\"\n\n", "", ""),
    ("a product", "product", "use product from \"nux/store\"\n\n", "", ""),
    ("a purchase", "purchase", "use purchase from \"nux/store\"\n\n", "", ""),
    ("a purchase restored", "restore", "use restore from \"nux/store\"\n\n", "", ""),
    ("the device", "device", "use device from \"nux/app\"\n\n", "", ""),
    ("an event of the app", "app_opened", "use app_opened from \"nux/app\"\n\n", "", ""),
    ("a location shown", "navigate", "use navigate from \"nux/app\"\n\n", "", ""),
    ("the request `exit`", "exit", "", "", ""),
    ("the word `since`", "since", "", "", ""),
];

/// What a check of the program says once it is written in full, which no
/// check of a name can know (`emit::test` makes a test's rows from the
/// lines of the program): the id, and what its message starts with.
const SAID_OF_THE_PROGRAM: [(&str, &str); 3] = [
    ("test.not_answered", "no line of the program sends"),
    ("test.sent", "no line of the program sends"),
    ("test.called", "no line of the program"),
];

/// What a refusal says of the rest of the line rather than of the name:
/// the type of a value written, how many values are handed, and what a
/// library's send is handed. The id, and a part of its message.
const SAID_OF_THE_LINE: [(&str, &str); 5] = [
    ("type.mismatch", ""),
    ("call.arguments", "and this gives"),
    ("call.arguments", "needs `"),
    ("since.argument", ""),
    ("submit.value", ""),
];

/// Each edit, by its kind and its place, that lands in what only the
/// whole program says ([`SAID_OF_THE_PROGRAM`]): no line of the program
/// sends the name, which a check of the name cannot know. Left for
/// UNIV-7596 (https://universe.basis.dev/issue/UNIV-7596).
const LANDS_IN_THE_PROGRAM: [(&str, &str); 31] = [
    ("a source of the server", "a test's answer"),
    ("a source of the server", "a test's failure"),
    ("a source of the server", "`expect called`"),
    ("a source of the app", "a test's answer"),
    ("a source of the app", "a test's failure"),
    ("a source of the app", "`expect called`"),
    ("a send with no answer type", "`expect sent`"),
    ("a count", "a test's failure"),
    ("a count", "`expect called`"),
    ("the person", "a test's answer"),
    ("the person", "a test's failure"),
    ("the person", "`expect called`"),
    ("a check of access", "a test's failure"),
    ("a check of access", "`expect called`"),
    ("a tracked event", "`expect sent`"),
    ("an assigned variant", "a test's answer"),
    ("an assigned variant", "a test's failure"),
    ("an assigned variant", "`expect called`"),
    ("an exposure", "`expect sent`"),
    ("answers submitted", "`expect sent`"),
    ("a response", "a test's answer"),
    ("a response", "a test's failure"),
    ("a response", "`expect called`"),
    ("a segment", "a test's failure"),
    ("a segment", "`expect called`"),
    ("a product", "a test's failure"),
    ("a product", "`expect called`"),
    ("a purchase", "a test's failure"),
    ("a purchase", "`expect called`"),
    ("a purchase restored", "a test's failure"),
    ("a purchase restored", "`expect called`"),
];

/// An edit a near answer offers is the whole fix: for each place that
/// answers a name through the owner and each kind of name in reach,
/// where the name spelled near is answered with an edit, the program
/// with the edit made is refused nowhere at the name about the name. A
/// refusal of the rest of the line ([`SAID_OF_THE_LINE`]) is another
/// mistake. One only the whole program can give ([`SAID_OF_THE_PROGRAM`])
/// is held to its list, exactly ([`LANDS_IN_THE_PROGRAM`]).
#[test]
fn an_edit_offered_for_a_name_in_reach_leaves_no_refusal_of_that_name() {
    let mut wrong = Vec::new();
    let mut in_the_program: Vec<(&str, &str)> = Vec::new();
    let mut edited = 0;
    for (kind, name, top, member, after) in IN_REACH {
        for place in &OTHER_PLACES {
            let what = format!("{kind} / {}", place.what);
            let word = format!("{name}q");
            let (main, test, file) = place.written(&word);
            // The kind's members go into the component the word is written
            // in, and into the root for a test's step.
            let main = format!("{top}{main}{after}");
            let written_in = if test.is_empty() { main.find(&word).and_then(|at| main[..at].rfind("\ncomponent ")) } else { None };
            let header = written_in.map_or_else(|| main.find("component App\n").expect("the root"), |at| at + 1);
            let body = header + main[header..].find('\n').expect("a header line") + 1;
            let main = format!("{}{member}{}", &main[..body], &main[body..]);
            let refusals_of = |main: &str, test: &str| {
                let mut files = vec![("main.pr", main)];
                if !test.is_empty() {
                    files.push(("main.test.pr", test));
                }
                compile(&files).err().map(|refused| refused.refusals).unwrap_or_default()
            };
            let text = if test.is_empty() { &main } else { &test };
            let offset = text.find(&word).expect("the word is written");
            let start = line_column(text, offset);
            let refusals = refusals_of(&main, &test);
            let Some(refusal) = refusals.iter().find(|refusal| refusal.file == file && refusal.at.start == start) else {
                let said: Vec<String> = refusals.iter().map(|refusal| format!("[{}] {}", refusal.id, refusal.message)).collect();
                wrong.push(format!("{what}: `{word}` is not refused where it is written: {}", said.join(" | ")));
                continue;
            };
            let Some(edit) = &refusal.write else { continue };
            if edit.at.start != start {
                continue;
            }
            edited += 1;
            let fixed = format!("{}{}{}", &text[..offset], edit.text, &text[offset + word.len()..]);
            let (main, test) = if test.is_empty() { (fixed, test) } else { (main.clone(), fixed) };
            let named = format!("`{}`", edit.text);
            let of_line = |later: &Refusal| SAID_OF_THE_LINE.iter().any(|(id, part)| later.id == *id && later.message.contains(part));
            let of_program = |later: &Refusal| SAID_OF_THE_PROGRAM.iter().any(|(id, starts)| later.id == *id && later.message.starts_with(starts));
            for later in refusals_of(&main, &test) {
                // At the name, or on a span that holds it, and about it.
                let holds = later.at.start == start || (later.at.start <= start && start < later.at.end);
                if later.file != file || !holds || !later.message.contains(&named) || of_line(&later) {
                    continue;
                }
                let said = format!("{what}: `{word}` gets the edit to `{}`, which is then refused: [{}] {}", edit.text, later.id, later.message);
                let landed = (kind, place.what);
                if of_program(&later) {
                    if !LANDS_IN_THE_PROGRAM.contains(&landed) {
                        wrong.push(format!("{said} (not in `LANDS_IN_THE_PROGRAM`)"));
                    }
                    in_the_program.push(landed);
                } else {
                    wrong.push(said);
                }
            }
        }
    }
    // A listed edit that no longer lands there is trimmed from its list.
    for (kind, at) in LANDS_IN_THE_PROGRAM.iter().filter(|listed| !in_the_program.contains(*listed)) {
        wrong.push(format!("{kind} / {at} is in `LANDS_IN_THE_PROGRAM` and no longer lands there: trim it from the list"));
    }
    assert!(wrong.is_empty(), "{} wrong of {edited} edits:\n{}", wrong.len(), wrong.join("\n"));
    assert!(edited >= 40, "only {edited} edits were offered");
}

/// The places [`OTHER_PLACES`] writes are answered as the place itself
/// answers a name nothing in reach names: each, with nothing in
/// `other.pr`, refuses the word where it is written.
#[test]
fn each_place_of_the_table_refuses_a_name_nothing_declares() {
    let mut silent = Vec::new();
    for place in &OTHER_PLACES {
        if refused_at_place(place, "\n", "zzunknown").is_none() {
            silent.push(place.what);
        }
    }
    assert!(silent.is_empty(), "{silent:?}");
}

/// A name of another file is offered only where `use.missing` would bring
/// it in: a function is no type, so `totals` written as a type is not told
/// to bring in `fn total`; a function's body reads no `derive`, so
/// `limits` there is not told to bring in `derive limit`.
#[test]
fn a_name_of_another_file_the_place_would_still_refuse_is_not_offered() {
    let main = "event client started()\n\ncomponent App\n  state result: option<totals> = none\n  on started\n    leave\n  action leave\n    exit\n";
    let refusal = refused_at_word_of(main, "fn total(): number = 1\n", "totals").expect("`totals` is refused");
    assert_eq!(refusal.id, "type.unknown", "{refusal:#?}");
    assert_ne!(refusal.written, Some(Written::NearNotBrought), "{refusal:#?}");
    let main = "fn f(x: number): number = limits\n\nevent client started()\n\ncomponent App\n  on started\n    leave\n  action leave\n    exit\n";
    let refusal = refused_at_word_of(main, "derive limit = 3\n", "limits").expect("`limits` is refused");
    assert_eq!(refusal.id, "name.unknown", "{refusal:#?}");
    assert_ne!(refusal.written, Some(Written::NearNotBrought), "{refusal:#?}");
}

/// A test's answer spelled near a source of another file that the root's
/// file does not bring in is answered as `use.missing` answers the name
/// written exactly: the step reads the names of `main.pr`, and a test
/// file takes no `use` line, so both name the line and `main.pr`.
#[test]
fn a_test_s_answer_spelled_near_a_source_of_another_file_names_its_use_line() {
    let main = "event client started()\n\ncomponent App\n  on started\n    leave\n  action leave\n    exit\n";
    let other = "source lookup(): number  needs server\n";
    let refused_at = |word: &str| {
        let test = format!("test \"t\"\n  event started\n  {word} answers 1\n");
        let refused = compile(&[("main.pr", main), ("other.pr", other), ("main.test.pr", test.as_str())]).expect_err("the word is refused");
        let start = line_column(&test, test.find(word).expect("the word is written"));
        refused.refusals.into_iter().find(|refusal| refusal.file == "main.test" && refusal.at.start == start).expect("a refusal at the word")
    };
    let exact = refused_at("lookup");
    assert_eq!((exact.id, exact.write.is_none()), ("use.missing", true), "{exact:#?}");
    assert!(exact.fix.contains("`use lookup from \"other\"`") && exact.fix.contains("`main.pr`"), "{exact:#?}");
    let near = refused_at("lookupp");
    assert_eq!((near.id, near.written), ("name.unknown", Some(Written::NearNotBrought)), "{near:#?}");
    assert!(near.fix.starts_with("Write `lookup` here, and add `use lookup from \"other\"` at the top of `main.pr`"), "{near:#?}");
}

/// A source read bare is read through a resource of the root that asks it
/// only where that resource's shape has the field read: the first such in
/// the order written; with none, the fix says how to declare one.
#[test]
fn a_source_read_bare_names_a_resource_only_where_its_shape_has_the_field() {
    let program = |full: &str| {
        format!(
            "use customer from \"nuxie/person\"\n\nshape Customer\n  name: option<string>\n\nshape Full\n  plan: option<string>\n\nevent client started()\n\ncomponent App\n  resource who: Customer = customer()\n{full}  state flag = false\n  on started\n    open\n  action open\n    if customers.plan == \"free\"\n      flag = true\n"
        )
    };
    let fix_of = |text: &str| {
        let files = [("main.pr", text)];
        let refused = compile(&files).expect_err("`customers` is refused");
        let start = line_column(text, text.find("customers").expect("the word is written"));
        let at_word: Vec<&Refusal> = refused.refusals.iter().filter(|refusal| refusal.at.start == start).collect();
        let [refusal] = at_word.as_slice() else { panic!("{refused:#?}") };
        ((*refusal).written, (*refusal).fix.clone())
    };
    let (written, fix) = fix_of(&program(""));
    assert_eq!(written, Some(Written::SourceReadShape), "{fix}");
    let (written, fix) = fix_of(&program("  resource full: Full = customer()\n"));
    assert_eq!((written, fix.as_str()), (Some(Written::SourceReadHeld), "Read `full.plan` here: `full` asks `customer` in the root."));
}

// ---- Stillwater, misspelled ------------------------------------------------

fn crate_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")))
}

/// Stillwater's six files, the root first, then its test file.
fn stillwater() -> Vec<(String, String)> {
    ["main", "main.test", "paywall", "plan-card", "screens", "done"]
        .iter()
        .map(|file| {
            let path = crate_dir().join(format!("fixtures/stillwater/{file}.pr"));
            (format!("{file}.pr"), std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())))
        })
        .collect()
}

/// The libraries Stillwater brings names in from.
const LIBRARIES: [&str; 3] = ["nux/store", "nuxie/person", "nuxie/experiments"];

/// The members of the libraries that Stillwater names past its `use`
/// lines: `Product`'s and `Purchase`'s fields, and `store`'s parameters.
const LIBRARY_MEMBERS: [&str; 4] = ["price", "status", "ios", "android"];

/// Words of the language Stillwater writes, which a misspelling must not
/// turn a name into.
const WORDS: &[&str] = &[
    "component", "use", "from", "shape", "resource", "send", "mutation", "answers", "fails", "fn", "derive", "enum",
    "props", "state", "action", "view", "routes", "entry", "task", "on", "event", "if", "else", "then", "once", "goal", "within",
    "after", "shown", "do", "when", "every", "change", "next", "for", "match", "and", "or", "not", "none", "true", "false", "client",
    "server", "map", "open", "exit", "pending", "offline", "sheet", "test",
    "given", "clock", "to", "tap", "app", "opens", "closes", "expect", "route", "owed", "held", "ended", "string", "number",
    "boolean", "duration", "moment", "action", "column", "row", "text", "button", "image", "label", "id", "press", "class", "disabled",
];

/// Each identifier of `text` outside quoted text and comments, with its
/// byte offset.
fn identifiers(text: &str) -> Vec<(usize, &str)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let c = bytes[at];
        if c == b'"' || c == b'`' {
            at += 1;
            while at < bytes.len() && bytes[at] != c {
                at += if bytes[at] == b'\\' { 2 } else { 1 };
            }
            at += 1;
        } else if bytes[at..].starts_with(b"//") {
            at = bytes[at..].iter().position(|&b| b == b'\n').map_or(bytes.len(), |end| at + end);
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = at;
            while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                at += 1;
            }
            out.push((start, &text[start..at]));
        } else if c.is_ascii_digit() {
            while at < bytes.len() && bytes[at].is_ascii_alphanumeric() {
                at += 1;
            }
        } else {
            at += 1;
        }
    }
    out
}

/// What a line is part of, for telling where a name is declared.
#[derive(Clone, Copy, PartialEq)]
enum Block {
    Other,
    Props,
    Shape,
    Routes,
    View,
    Test,
}

/// The offsets in `text` where a name is declared, by Stillwater's own
/// forms: the name after a declaring word, a prop, a shape's field, a
/// route, and a value an action receives.
fn declared_at(text: &str) -> Vec<usize> {
    const DECLARING: [&str; 9] = ["component", "state", "derive", "action", "shape", "fn", "mutation", "task", "resource"];
    let mut out = Vec::new();
    let mut block = (Block::Other, 0);
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();
        if !trimmed.is_empty() && indent <= block.1 {
            block = (Block::Other, 0);
        }
        let names = identifiers(line);
        let first = names.first().map(|(_, word)| *word);
        match block.0 {
            Block::Props | Block::Shape if indent > block.1 => out.extend(names.first().map(|(at, _)| offset + at)),
            Block::Routes if indent == block.1 + 2 => out.extend(names.first().map(|(at, _)| offset + at)),
            _ => {}
        }
        if let Some(word) = first.filter(|word| DECLARING.contains(word)) {
            out.extend(names[1..2.min(names.len())].iter().map(|(at, _)| offset + at));
            if word == "action" {
                // A value an action receives: a name before `:`.
                for (at, name) in &names[1..] {
                    if line[at + name.len()..].starts_with(':') {
                        out.push(offset + at);
                    }
                }
            }
        }
        block = match trimmed {
            "props" => (Block::Props, indent),
            "routes" => (Block::Routes, indent),
            "view" => (Block::View, indent),
            _ if first == Some("test") => (Block::Test, indent),
            _ if first == Some("shape") => (Block::Shape, indent),
            _ => block,
        };
        offset += line.len();
    }
    out
}

/// The offsets in `text` where a declared name is used, and the name:
/// each identifier that names one of `names` and is no declaration, in no
/// `use` line, no attribute's name in a view, no word a test step or an
/// entry's `on` begins with, and no field read of `who`, whose `plan` is
/// a field of `Customer` and not the state of that name.
fn uses<'t>(text: &'t str, names: &[&str]) -> Vec<(usize, &'t str)> {
    let declared = declared_at(text);
    let mut out = Vec::new();
    let mut block = (Block::Other, 0);
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();
        if !trimmed.is_empty() && indent <= block.1 {
            block = (Block::Other, 0);
        }
        let found = identifiers(line);
        let skip_line = trimmed.starts_with("use ");
        for (index, (at, name)) in found.iter().enumerate() {
            let before = index.checked_sub(1).and_then(|i| found.get(i)).map(|(_, word)| *word);
            let after = line[at + name.len()..].trim_start();
            let attribute = block.0 == Block::View && after.starts_with('=') && !after.starts_with("==");
            let step = block.0 == Block::Test && indent > block.1 && index == 0;
            let field = before == Some("who") && line[..*at].ends_with('.');
            let on = before == Some("on");
            // A case's name, `case some(bought)`, names a value of its own:
            // spelled otherwise it names another, and the lines beneath
            // still read the value matched.
            let case_name = before == Some("some") && trimmed.starts_with("case ");
            if skip_line || attribute || step || field || on || case_name || declared.contains(&(offset + at)) || !names.contains(name) {
                continue;
            }
            out.push((offset + at, *name));
        }
        let first = found.first().map(|(_, word)| *word);
        block = match trimmed {
            "props" => (Block::Props, indent),
            "routes" => (Block::Routes, indent),
            "view" => (Block::View, indent),
            _ if first == Some("test") => (Block::Test, indent),
            _ => block,
        };
        offset += line.len();
    }
    out
}

/// The misspellings of `name` by [`misspellings`]' kinds that are near it.
fn misspelled(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() < 3 {
        return Vec::new();
    }
    let middle = chars.len() / 2;
    let mut out: Vec<String> = Vec::new();
    out.push(chars.iter().map(|c| if c.is_uppercase() { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() }).collect());
    if name.contains('_') {
        out.push(words(name).iter().enumerate().map(|(i, word)| if i == 0 { word.clone() } else { capitalized(word) }).collect());
    }
    let mut added = chars.clone();
    added.insert(middle, chars[middle]);
    out.push(added.into_iter().collect());
    let mut removed = chars.clone();
    removed.remove(middle);
    out.push(removed.into_iter().collect());
    let mut changed = chars.clone();
    changed[middle] = if chars[middle] == 'q' { 'z' } else { 'q' };
    out.push(changed.into_iter().collect());
    if let Some(at) = (1..chars.len() - 1).find(|&i| chars[i] != chars[i + 1] && chars[i] != '_' && chars[i + 1] != '_') {
        let mut swapped = chars.clone();
        swapped.swap(at, at + 1);
        out.push(swapped.into_iter().collect());
    }
    out.retain(|word| word.chars().count() >= 3 && near(word, name));
    out
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn line_column(text: &str, offset: usize) -> Pos {
    let line = text[..offset].matches('\n').count() as u32 + 1;
    let column = text[..offset].rsplit('\n').next().unwrap_or_default().chars().count() as u32 + 1;
    Pos::new(line, column)
}

/// Each use of a name Stillwater declares or brings in, misspelled in each
/// way, where by this file's relation ([`near`]) the misspelling is near
/// that name and no other word of Stillwater or its libraries: refused
/// once, at the word, with the edit back to the name, which gives
/// Stillwater again, compiling to its plan. The one exception: where the
/// root's entry reads the name, the tests are refused after it.
#[test]
fn stillwater_misspelled_gets_each_edit_back() {
    let stillwater = stillwater();
    let plan = compile(&handed(&stillwater)).expect("Stillwater compiles").0;
    let libraries: Vec<&str> = LIBRARIES.iter().map(|path| primer_compile::library(path).expect("a library")).collect();
    let texts: Vec<&str> = stillwater.iter().map(|(_, text)| text.as_str()).chain(libraries.iter().copied()).collect();
    // Every word of the program and its libraries, and the language's.
    let mut every: Vec<&str> = texts.iter().flat_map(|text| identifiers(text)).map(|(_, word)| word).chain(WORDS.iter().copied()).collect();
    every.sort_unstable();
    every.dedup();
    // The names Stillwater declares, brings in, or names in a library.
    let mut names: Vec<&str> = stillwater
        .iter()
        .flat_map(|(_, text)| {
            let declared = declared_at(text);
            identifiers(text).into_iter().filter(move |(at, _)| declared.contains(at)).map(|(_, word)| word)
        })
        .chain(stillwater.iter().flat_map(|(_, text)| {
            text.lines()
                .filter(|line| line.starts_with("use "))
                .flat_map(|line| identifiers(line.split(" from ").next().unwrap_or_default()).into_iter().skip(1).map(|(_, word)| word))
                .collect::<Vec<_>>()
        }))
        .chain(LIBRARY_MEMBERS)
        .collect();
    names.sort_unstable();
    names.dedup();
    let forms: Vec<&str> = primer_compile::foreign::TABLE.iter().map(|row| row.form).collect();
    let mut run = 0;
    let mut failures = Vec::new();
    for (file_index, (path, text)) in stillwater.iter().enumerate() {
        for (offset, name) in uses(text, &names) {
            for word in misspelled(name) {
                let unique = every.iter().filter(|other| near(&word, other)).count() == 1;
                if every.contains(&word.as_str()) || forms.contains(&word.as_str()) || !unique {
                    continue;
                }
                run += 1;
                let mut files = stillwater.clone();
                files[file_index].1 = format!("{}{word}{}", &text[..offset], &text[offset + name.len()..]);
                let start = line_column(text, offset);
                let at = Span::new(start, Pos::new(start.line, start.column + word.chars().count() as u32));
                let refusals = match compile(&handed(&files)) {
                    Ok(_) => {
                        failures.push(format!("{path} {}:{} `{name}` as `{word}`: compiles", start.line, start.column));
                        continue;
                    }
                    Err(refused) => {
                        support::assert_places(&refused, &handed(&files), "main");
                        refused.refusals
                    }
                };
                // A name the root's entry reads, refused, leaves the
                // tests with nothing to run: those refusals follow from
                // this one, and are the only others allowed.
                let (refusal, rest) = refusals.split_first().expect("a refusal");
                if !rest.iter().all(|other| other.id.starts_with("test.")) {
                    let ids: Vec<&str> = refusals.iter().map(|refusal| refusal.id).collect();
                    failures.push(format!("{path} {}:{} `{name}` as `{word}`: {} refusals {ids:?}", start.line, start.column, refusals.len()));
                    continue;
                }
                let edit_back = refusal.write.as_ref().is_some_and(|edit| edit.at == at && edit.text == name);
                if refusal.at.start != start || !edit_back {
                    failures.push(format!("{path} {}:{} `{name}` as `{word}`: {} {:?} {:?}", start.line, start.column, refusal.id, refusal.message, refusal.write));
                    continue;
                }
                let (edited, answer) = support::run_edit(&handed(&files), refusal, compile).expect("an edit");
                assert_eq!(edited, stillwater, "`{name}` as `{word}`");
                assert_eq!(answer.ok().map(|(edited, _)| edited).as_ref(), Some(&plan), "`{name}` as `{word}`");
            }
        }
    }
    assert!(failures.is_empty(), "{} of {run} misspellings:\n{}", failures.len(), failures.join("\n"));
    assert!(run >= 200, "only {run} misspellings were tried");
}
