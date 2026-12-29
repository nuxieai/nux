//! Refusal checks for the `core` family.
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
#[test]
fn the_base_program_checks_clean() {
    clean(&[("main.pr", BASE)]);
}

#[test]
fn syntax_expected() {
    // The reader refuses the line it cannot read, and the checker the rest:
    // `missing` is refused as well, and the refused line not again.
    let refusals = refusals_of(&[("main.pr", "component App\n  state a = (\n  derive d = missing\n")]);
    let found: Vec<(&str, u32)> = refusals.iter().map(|r| (r.id, r.at.start.line)).collect();
    assert_eq!(found, [("syntax.expected", 2), ("name.unknown", 3)], "{refusals:#?}");
}

/// A comment written with another mark on a line of its own, saying
/// something, nothing, or only spaces, at the top of the file and among a
/// component's lines: each is refused with the edit that writes it with
/// `//`, which the reader's judgement of an edit keeps (it writes the
/// comment again, its mark anew), and the edited program checks clean. So
/// is a file of comments indented with tabs.
#[test]
fn a_comment_written_with_another_mark_keeps_its_edit_whatever_it_says() {
    let marks = [
        ("comment.dashes", ["--", "--   ", "-- how many"]),
        ("foreign.hash_comment", ["#", "#   ", "# how many"]),
        ("foreign.angle_comment", ["<!---->", "<!--   -->", "<!-- how many -->"]),
        ("foreign.slash_star_comment", ["/**/", "/*   */", "/* how many */"]),
    ];
    for (id, lines) in marks {
        for line in lines {
            let sources = [format!("{line}\ncomponent App\n  state count = 1\n"), format!("component App\n  {line}\n  state count = 1\n")];
            for source in sources {
                let refusals = refusals_of(&[("main.pr", &source)]);
                let [refusal] = refusals.as_slice() else { panic!("{source:?}: one refusal, not {refusals:#?}") };
                assert_eq!(refusal.id, id, "{source:?}");
                let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("{source:?}: an edit, in {refusal:#?}"));
                clean(&[("main.pr", &applied(&source, &edit.at, &edit.text))]);
            }
        }
    }
    // The edit that indents with spaces writes every line it covers again,
    // comments among them, so it is kept too.
    let tabbed = "component App\n\t// how many\n\t//\n\tstate count = 1\n";
    let refusals = refusals_of(&[("main.pr", tabbed)]);
    let edit = refusals
        .iter()
        .find(|refusal| refusal.id == "syntax.bad_indent")
        .and_then(|refusal| refusal.write.as_ref())
        .unwrap_or_else(|| panic!("an indentation edit, in {refusals:#?}"));
    clean(&[("main.pr", &applied(tabbed, &edit.at, &edit.text))]);
}

/// Two dashes together after code, a note on the line that opens home, are
/// refused at the dashes, not read as two minus signs.
#[test]
fn comment_dashes_after_code() {
    refused(&BASE.replace("    nav = push(nav, path(\"home\"))\n", "    nav = push(nav, path(\"home\")) -- opens home\n"), "comment.dashes", "-- opens home");
}

/// Two dashes together in an expression are never a minus of a negative.
#[test]
fn comment_dashes_in_an_expression() {
    refused(&with_derive("a -- b"), "comment.dashes", "-- b");
    refused(&with_derive("a--b"), "comment.dashes", "--b");
    refused(&with_derive("a ---b"), "comment.dashes", "---b");
    refused(&with_derive("`${a -- b}`"), "comment.dashes", "-- b");
}

/// A minus of a negative written with something between the dashes, and
/// two dashes in quoted text or a template's fixed text, check clean.
#[test]
fn a_minus_of_a_negative_and_dashes_in_text_check_clean() {
    for value in ["a - -b", "a - (-b)", "-(-b)", "\"a -- b\"", "`a -- ${a - -b} --`"] {
        clean(&[("main.pr", with_derive(value).as_str())]);
    }
}

/// Comments on lines of their own change nothing the checker sees.
#[test]
fn comments_on_their_own_lines_check_clean() {
    let commented = BASE.replace("  action open\n", "  // opens home\n  action open\n    // first\n") + "// the end\n";
    clean(&[("main.pr", commented.as_str())]);
}

#[test]
fn root_missing() {
    let refusals = match check(&[("main.pr", "component App\n")], "other") {
        Ok(_) => panic!("a root that is not handed in"),
        Err(refused) => refused.refusals,
    };
    assert_eq!(refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["root.missing"]);
}

#[test]
fn name_unknown() {
    refused("use nothing from \"nux/store\"\ncomponent App\n", "name.unknown", "nothing");
    refused("component App\n  action a\n    missing\n", "name.unknown", "missing");
}

#[test]
fn name_declared_twice() {
    refused_nth("component App\ncomponent App\n", "name.declared_twice", "App", 1);
}

/// A value written twice in one `enum<…>` is refused at its second copy.
#[test]
fn enum_member_twice() {
    refused_nth("component App\n  state s: enum<\"x\", \"y\", \"x\"> = \"x\"\n", "enum.member_twice", "\"x\"", 1);
}

/// A name declared twice at the top of a file names, as another place,
/// where it was declared first.
#[test]
fn a_second_declaration_points_to_the_first() {
    let source = "component App\ncomponent App\n";
    let refusals = refusals_of(&[("main.pr", source)]);
    let second = place(source, "App", 1);
    let refusal = refusals.iter().find(|refusal| (refusal.at.start.line, refusal.at.start.column) == second).expect("the second `App`");
    let (line, column) = place(source, "App", 0);
    let first = Span::new(Pos::new(line, column), Pos::new(line, column + 3));
    let [also] = refusal.also.as_slice() else { panic!("one other place: {refusal:#?}") };
    assert_eq!((also.file.as_str(), also.at), ("main", first), "{refusal:#?}");
    assert!(!also.note.is_empty(), "{refusal:#?}");
    assert_eq!(refusal.write, None);
}

/// A value an action receives named like a state of its component hides
/// that state: written there, it is refused for what it hides, and the
/// refusal names, as its other places, the value the name reached and the
/// state behind it. A value with a name of its own, written, is still
/// refused as not a state.
#[test]
fn a_value_named_like_a_state_says_it_hides_the_state() {
    let source = BASE.replace("  action leave\n", "  state discount = 0\n  action apply(discount: number)\n    discount = discount\n  action leave\n");
    refused_nth(&source, "name.hides_state", "discount", 2);
    let refusals = refusals_of(&[("main.pr", &source)]);
    let [refusal] = refusals.as_slice() else { panic!("one refusal: {refusals:#?}") };
    let named = |nth: usize| {
        let (line, column) = place(&source, "discount", nth);
        ("main".to_string(), Span::new(Pos::new(line, column), Pos::new(line, column + 8)))
    };
    let also: Vec<(String, Span)> = refusal.also.iter().map(|also| (also.file.clone(), also.at)).collect();
    assert_eq!(also, [named(1), named(0)], "the value reached, then the state it hides: {refusal:#?}");
    assert!(refusal.also.iter().all(|also| !also.note.is_empty()), "{refusal:#?}");
    assert_eq!(refusal.write, None, "a rename reaches every read of the value, which no one edit covers");
    let own = BASE.replace("  action leave\n", "  state discount = 0\n  action apply(amount: number)\n    amount = 1\n  action leave\n");
    refused_nth(&own, "action.not_state", "amount", 1);
    clean(&[("main.pr", &BASE.replace("  action leave\n", "  state discount = 0\n  action apply(amount: number)\n    discount = amount\n  action leave\n"))]);
}

/// A comment written with `--` carries the edit that writes `//` in place
/// of the dashes, and the program with the edit applied checks clean.
#[test]
fn a_comment_written_with_dashes_carries_its_edit() {
    let source = BASE.replace("  action open\n", "  -- opens home\n  action open\n");
    let refusals = refusals_of(&[("main.pr", &source)]);
    let [refusal] = refusals.as_slice() else { panic!("one refusal: {refusals:#?}") };
    let edit = refusal.write.as_ref().expect("an edit");
    let (line, column) = place(&source, "--", 0);
    assert_eq!(edit.at, Span::new(Pos::new(line, column), Pos::new(line, column + 2)));
    assert!(refusal.also.is_empty());
    clean(&[("main.pr", &applied(&source, &edit.at, &edit.text))]);
}

/// A program for the sweep of the compiler's own edits: the root runs
/// `{action}` as its action `start`, which its `on` line runs, and `Home`
/// shows `{view}`. Right but for what those hold.
fn swept(action: &str, view: &str) -> String {
    format!(
        "event client started()
fn twice(x: number): number = x * 2

routes nav
  home \"/\"

component App
  state seen = false
  state flag = false
  state n = 0
  state note_text = \"a\"
  state delay = 1s
  derive one = 1s
  derive two = 2s
  state maybe: option<number> = none
  on started
    start
  action start
{action}
  action mark
    seen = true
  action note(a: number, b: number)
    n = a + b
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state open = false
  state mood: enum<\"calm\", \"busy\"> = \"calm\"
  state picked: option<enum<\"calm\", \"busy\">> = none
  view
{view}
"
    )
}

/// The parts of [`swept`] a shape leaves as they are.
const ACTION: &str = "    exit";

const VIEW: &str = "    text \"Home\"";

/// What a shape of a wrong form expects of the edit its refusal carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Given {
    /// An edit is given.
    Edit,
    /// No edit is given.
    None,
    /// Either: what is judged is only that an edit given compiles.
    Either,
}

/// Every edit the compiler gives for `if … then` on a line, for a case of
/// a `match` on an option written as it once was, and for a `match` on a value that is
/// never `none`, in many shapes of them: put in place alone, the program
/// checks clean but for the other mistakes its shape holds on purpose. The
/// compiler is the oracle. A case of a `match` in a view that gives a
/// value, in every shape, is given no edit; nor is a `match` on a value
/// that is never `none` whose cases leave a value out, give the value a
/// view shows, or show two elements.
#[test]
fn every_edit_given_checks_clean_in_every_shape() {
    let match_lines = |indent: &str| format!("{indent}match picked\n{indent}  case none => \"None\"\n{indent}  case some(p) => \"Some\"");
    let in_text = |head: &str| format!("    {head}\n{}", match_lines("      "));
    // (the id, what the shape is, the program, the other mistakes it holds, what is given)
    let mut shapes: Vec<(&str, String, String, Vec<&str>, Given)> = Vec::new();
    let mut action = |what: &str, lines: &str, others: Vec<&'static str>, given: Given| {
        shapes.push(("line.if_then", format!("in an action, {what}"), swept(lines, VIEW), others, given));
    };
    action("plain", "    if seen then exit else mark", vec![], Given::Edit);
    action("a condition in brackets", "    if (seen) then exit else mark", vec![], Given::Edit);
    action("a condition in two brackets", "    if ((seen)) then exit else mark", vec![], Given::Edit);
    action("`not`", "    if not seen then exit else mark", vec![], Given::Edit);
    action("`and` with `or` in brackets", "    if seen and (flag or n > 1) then exit else mark", vec![], Given::Edit);
    action("calls with values", "    if seen then note(1, 2) else note(n, 3)", vec![], Given::Edit);
    action("calls with values worked out", "    if seen then note(n + 1, (2)) else note(twice(n), 3)", vec![], Given::Edit);
    action("a state written", "    if seen then n = 1 else mark", vec![], Given::Edit);
    action("a change to the router", "    if seen then nav = push(nav, path(\"home\")) else mark", vec![], Given::Edit);
    action("no `else`", "    if seen then exit", vec![], Given::Edit);
    action("spaces after it", "    if seen then exit else mark   ", vec![], Given::Either);
    // A branch with an `if` anywhere in it is given no edit.
    action("an `if … then … else` after `else`", "    if seen then exit else if flag then mark else leave", vec![], Given::None);
    action("an `if … then … else` before `else`", "    if seen then if flag then mark else leave else exit", vec![], Given::None);
    action("an `if … then` with no `else` of its own", "    if seen then if flag then mark", vec![], Given::None);
    action("`if … then … else` three deep", "    if seen then exit else if flag then mark else if n > 1 then leave else exit", vec![], Given::None);
    action("an `if … then … else` value in a branch", "    if seen then n = if flag then 1 else 2 else mark", vec![], Given::None);
    action("an `if … then … else` value in brackets in a branch", "    if seen then n = (if flag then 1 else 2) else mark", vec![], Given::None);
    action("an `if … then … else` value a call receives", "    if seen then note(if flag then 1 else 2, 3) else mark", vec![], Given::None);
    action("a branch whose condition is an `if … then … else`", "    if seen then if if flag then true else false then exit else mark", vec![], Given::None);
    // A condition that is a choice of its own, with plain
    // branches: an edit given checks clean.
    action("a condition that is a choice", "    if flag ? true : false then exit else mark", vec![], Given::Either);
    action("a condition that is a choice in brackets", "    if (flag ? true : false) then exit else mark", vec![], Given::Either);
    action("beneath another `if`", "    if flag\n      if seen then exit else mark", vec![], Given::Edit);
    // A line with a comment after it is refused for the comment alone.
    action("a comment after it", "    if seen then exit else mark // done", vec!["comment.after_code"], Given::Either);
    let mut view = |id: &'static str, what: &str, lines: String, others: Vec<&'static str>, given: Given| {
        shapes.push((id, format!("in a view, {what}"), swept(ACTION, &lines), others, given));
    };
    view("line.if_then", "plain", "    if open then text \"Open\" else text \"Shut\"".to_string(), vec![], Given::Edit);
    view("line.if_then", "a condition in brackets, an element with an id", "    if (open) then text \"Open\" id=\"o\" else text \"Shut\"".to_string(), vec![], Given::Edit);
    view("line.if_then", "beneath an element", "    column\n      if open then text \"Open\" else text \"Shut\"".to_string(), vec![], Given::Edit);
    view("line.if_then", "an `if … then … else` after `else`", "    if open then text \"Open\" else if mood == \"calm\" then text \"Calm\" else text \"Busy\"".to_string(), vec![], Given::None);
    view("view.match", "beneath an element with an id", in_text("text id=\"feeling\""), vec![], Given::None);
    view("view.match", "beneath an element with no attribute", in_text("text"), vec![], Given::None);
    view("view.match", "beneath an element with an empty id", in_text("text id=\"\""), vec!["name.reserved"], Given::None);
    view("view.match", "beneath an element that shows text", in_text("text \"Hi\""), vec![], Given::None);
    view("view.match", "beneath an element with a `text` attribute", in_text("text text=\"Hi\""), vec![], Given::None);
    view("view.match", "beneath an element with a `text` attribute after its id", in_text("text id=\"feeling\" text=\"Hi\""), vec![], Given::None);
    view("view.match", "an id that names a state", in_text("text id=\"mood\""), vec![], Given::None);
    view("view.match", "an id that names another state", in_text("text id=\"open\""), vec![], Given::None);
    view("view.match", "an id that names the value the match reads", in_text("text id=\"picked\""), vec![], Given::None);
    view("view.match", "an id spelled like a tag", in_text("text id=\"column\""), vec![], Given::None);
    view("view.match", "beneath an element that holds others before it", format!("    column\n      text \"A\"\n{}", match_lines("      ")), vec![], Given::None);
    view("view.match", "deeper", format!("    column\n      column\n        text id=\"feeling\"\n{}", match_lines("          ")), vec![], Given::None);
    view("view.match", "beneath an `if`", format!("    if open\n      text id=\"feeling\"\n{}", match_lines("        ")), vec![], Given::None);
    view(
        "view.match",
        "with `case some(p)` alone",
        "    text id=\"feeling\"\n      match picked\n        case some(p) => \"Other\"".to_string(),
        vec![],
        Given::None,
    );
    view(
        "view.match",
        "a comment among its cases",
        "    text id=\"feeling\"\n      match picked\n        // the empty one first\n        case none => \"None\"\n        case some(p) => \"Some\"".to_string(),
        vec![],
        Given::None,
    );
    view(
        "view.match",
        "the value an element shows on an enum",
        "    text id=\"feeling\"\n      match mood\n        case \"calm\" => \"Calm\"\n        case \"busy\" => \"Busy\"".to_string(),
        vec![],
        Given::None,
    );
    // A case of a `match` on an option written as it once was, beside one
    // written as it is now: in an action, in a value and in a view, with
    // `:`, `->` or its lines beneath it, with `case` and without. A case
    // that names a value is given no edit.
    let mut case_form = |what: &str, action: &str, view: &str, given: Given| {
        shapes.push(("match.case_form", format!("a case written as it once was, {what}"), swept(action, view), vec![], given));
    };
    case_form("its lines beneath a `:`", "    match maybe\n      case none:\n        n = 1\n      case some(m) => n = m", VIEW, Given::Edit);
    case_form("`none`, its lines beneath it", "    match maybe\n      none\n        n = 1\n      case some(m) => n = m", VIEW, Given::Edit);
    case_form("a line after `:`", "    match maybe\n      case none: n = 1\n      case some(m) => n = m", VIEW, Given::Edit);
    case_form("a line after `->`", "    match maybe\n      case none -> n = 1\n      case some(m) => n = m", VIEW, Given::Edit);
    case_form("`none` and a line after `->`", "    match maybe\n      none -> n = 1\n      case some(m) => n = m", VIEW, Given::Edit);
    case_form("`else` and a line after `->`", "    match maybe\n      case none => n = 1\n      else -> n = 2", VIEW, Given::Edit);
    case_form("`else`, its lines beneath it", "    match maybe\n      case none => n = 1\n      else\n        n = 2", VIEW, Given::Edit);
    case_form("`case else:`", "    match maybe\n      case none => n = 1\n      case else: n = 2", VIEW, Given::Edit);
    case_form("in a value", "    let x =\n      match maybe\n        none -> 1\n        case some(m) => 2\n    n = x", VIEW, Given::Edit);
    case_form("in a view", ACTION, "    column\n      match picked\n        none -> text \"None\"\n        case some(p) => text \"Some\"", Given::Edit);
    case_form("in a view, its element beneath a `:`", ACTION, "    column\n      match picked\n        case none:\n          text \"None\"\n        case some(p) => text \"Some\"", Given::Edit);
    case_form("a case that names a value", "    match maybe\n      case none => n = 1\n      1 -> n = 2", VIEW, Given::None);
    case_form("an enum's elements", ACTION, "    column\n      match mood\n        \"calm\" -> text \"Calm\"\n        case \"busy\" => text \"Busy\"", Given::Edit);
    case_form("an enum's elements, one beneath each case", ACTION, "    column\n      match mood\n        \"calm\"\n          text \"Calm\"\n        case \"busy\"\n          text \"Busy\"", Given::Edit);
    case_form(
        "an enum's case of an element holding another",
        ACTION,
        "    column\n      match mood\n        \"calm\"\n          column\n            text \"Calm\"\n        case \"busy\" => text \"Busy\"",
        Given::Edit,
    );
    case_form(
        "a number's lines with `->`",
        "    match n\n      1 -> exit\n      case _ => leave",
        VIEW,
        Given::Edit,
    );
    case_form(
        "a string's value with `->`",
        "    let x =\n      match note_text\n        \"a\" -> 1\n        case _ => 2\n    n = x",
        VIEW,
        Given::Edit,
    );
    // A `match` on a value that is not an `option<T>`, closed `enum<…>`,
    // `string`, or `number`: in an action, in a value and in a view.
    let mut by_value = |what: &str, action: &str, view: &str, given: Given| {
        // A case that shows two elements is refused for that too.
        let others = if what.contains("two elements") { vec!["view.if_one_element"] } else { vec![] };
        shapes.push(("match.subject", format!("a `match` on a value that is never `none`, {what}"), swept(action, view), others, given));
    };
    by_value("a boolean's lines", "    match seen\n      true -> n = 1\n      false -> n = 2", VIEW, Given::None);
    by_value("a boolean's lines, `false` first", "    match seen\n      false -> n = 1\n      true -> n = 2", VIEW, Given::None);
    by_value("a boolean's lines with `else`", "    match seen\n      true -> n = 1\n      else -> n = 2", VIEW, Given::None);
    by_value("a boolean's lines beneath its cases", "    match seen\n      true\n        n = 1\n        mark\n      false\n        exit", VIEW, Given::None);
    by_value("a boolean's one case", "    match seen\n      true -> n = 1", VIEW, Given::None);
    by_value("a duration's lines with `else`", "    match delay\n      one -> exit\n      two -> mark\n      else -> leave", VIEW, Given::None);
    by_value("a duration's lines, one line beneath each case", "    match delay\n      one\n        exit\n      else\n        leave", VIEW, Given::None);
    by_value("a duration's lines with no `else`", "    match delay\n      one -> exit\n      two -> mark", VIEW, Given::None);
    by_value("a duration's lines, two lines beneath a case", "    match delay\n      one\n        n = 2\n        mark\n      else -> leave", VIEW, Given::None);
    by_value("a duration's lines, an `if` beneath a case", "    match delay\n      one\n        if seen\n          exit\n      else -> leave", VIEW, Given::None);
    by_value("a sum's lines with `else`", "    match delay + one\n      one -> exit\n      else -> leave", VIEW, Given::None);
    by_value("a comment among its cases", "    match delay\n      // the first\n      one -> exit\n      else -> leave", VIEW, Given::None);
    by_value("a case that starts with `case`", "    match delay\n      case one: exit\n      else -> mark", VIEW, Given::None);
    by_value("a case joined by `=>`", "    match delay\n      one => exit\n      else -> mark", VIEW, Given::None);
    by_value("a boolean's value", "    let x =\n      match seen\n        true -> 1\n        false -> 2\n    n = x", VIEW, Given::None);
    // A comparison with `none` matched, whose `true` case holds a `match`
    // of the value compared: a boolean is given no edit, in lines or as a
    // value.
    by_value(
        "a comparison with `none`, its `true` case holding a `match` of what it compares",
        "    match maybe != none\n      true\n        match maybe\n          case none => n = 1\n          case some(m) => n = m\n      false -> mark",
        VIEW,
        Given::None,
    );
    by_value(
        "a comparison with `none`, its `true` case holding a `match` of what it compares, then `else`",
        "    match maybe != none\n      true\n        match maybe\n          case none => n = 1\n          case some(m) => n = m\n      else -> mark",
        VIEW,
        Given::None,
    );
    by_value(
        "a comparison with `none`'s value",
        "    let x =\n      match maybe != none\n        true -> match maybe { case some(m) => m, case none => 1 }\n        false -> 0\n    n = x",
        VIEW,
        Given::None,
    );
    by_value("a duration's value with `else`", "    let x =\n      match delay\n        one -> 10\n        two -> 20\n        else -> 0\n    n = x", VIEW, Given::None);
    by_value("a duration's value with no `else`", "    let x =\n      match delay\n        one -> 10\n        two -> 20\n    n = x", VIEW, Given::None);
    let mut failures = Vec::new();
    for (id, what, source, others, given) in &shapes {
        let refusals = match support::checked(&[("main.pr", source.as_str())], "main") {
            Ok(_) => {
                failures.push(format!("{what}: it compiles:\n{source}"));
                continue;
            }
            Err(refused) => refused.refusals,
        };
        let mut ids: Vec<&str> = refusals.iter().map(|refusal| refusal.id).collect();
        ids.sort_unstable();
        // A line with a comment after it is refused for the comment, and
        // for nothing else on it.
        let commented = others.contains(&"comment.after_code");
        let mut wanted: Vec<&str> = others.iter().copied().chain((!commented).then_some(*id)).collect();
        wanted.sort_unstable();
        if ids != wanted {
            failures.push(format!("{what}: refused with {ids:?}, not {wanted:?}:\n{source}"));
            continue;
        }
        let Some(refusal) = refusals.iter().find(|refusal| refusal.id == *id) else { continue };
        match (&refusal.write, given) {
            (None, Given::Edit) => failures.push(format!("{what}: no edit:\n{source}")),
            (Some(edit), Given::None) => failures.push(format!("{what}: an edit is given, {edit:?}:\n{source}")),
            (None, _) => {}
            (Some(edit), _) => {
                let fixed = applied(source, &edit.at, &edit.text);
                let left: Vec<&str> = match support::checked(&[("main.pr", fixed.as_str())], "main") {
                    Ok(_) => Vec::new(),
                    Err(refused) => refused.refusals.iter().map(|refusal| refusal.id).collect(),
                };
                let mut left = left;
                left.sort_unstable();
                let mut others = others.clone();
                others.sort_unstable();
                if left != others {
                    failures.push(format!("{what}: the edit gives a program refused with {left:?}:\n{fixed}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} of {} shapes:\n\n{}", failures.len(), shapes.len(), failures.join("\n\n"));
}

/// `Home`'s members after [`BASE`], with a state holding one of two
/// statuses.
fn with_status(members: &str) -> String {
    format!("{BASE}  state wanted: enum<\"completed\", \"failed\"> = \"completed\"\n{members}")
}

/// A `match` on an enum value with bare member names is refused with
/// `match.case_form` and given an edit that writes `case "…"` (quoted),
/// even when a state shares a case's name (`failed`), and applying every
/// offered edit checks clean.
#[test]
fn a_case_word_a_state_names_is_compared_quoted() {
    let forms = [
        ("a value", "  derive d =\n    match wanted\n      failed -> 1\n      completed -> 2\n"),
        ("lines", "  state n = 0\n  action pick\n    match wanted\n      failed -> n = 1\n      completed -> n = 2\n"),
        ("elements", "  view\n    column\n      match wanted\n        failed -> text \"Failed\"\n        completed -> text \"Done\"\n"),
    ];
    for (what, members) in forms {
        for state in ["failed", "went_wrong"] {
            let source = with_status(&format!("  state {state} = false\n{members}"));
            let refusals = refusals_of(&[("main.pr", &source)]);
            assert_eq!(refusals.len(), 2, "{what}, {state}: two case_form refusals, not {refusals:#?}");
            assert!(refusals.iter().all(|r| r.id == "match.case_form"), "{what}, {state}: {refusals:#?}");
            assert!(refusals[0].fix.contains("case \"failed\" =>"), "{what}, {state}: {refusals:#?}");
            let mut edits: Vec<_> = refusals.iter().filter_map(|r| r.write.clone()).collect();
            assert_eq!(edits.len(), 2, "{what}, {state}: expected edits for both cases");
            edits.sort_by_key(|e| (e.at.start.line, e.at.start.column));
            let fixed = edits.iter().rev().fold(source, |text, edit| applied(&text, &edit.at, &edit.text));
            clean(&[("main.pr", &fixed)]);
        }
    }
}

/// A `match` of four cases on `string` with `case … =>` and trailing `case _`
/// checks clean as both a value and lines, while a `match` on `boolean` is
/// refused with `match.subject` and its `?`/`:` or `if`/`else` fix.
#[test]
fn a_match_of_four_cases_is_written_whole() {
    let size = "  state size: string = \"tiny\"\n";
    let value = format!("{BASE}{size}  derive d =\n    match size\n      case \"tiny\" => 1\n      case \"small\" => 2\n      case \"medium\" => 3\n      case _ => 4\n");
    let lines = format!("{BASE}{size}  state n = 0\n  action pick\n    match size\n      case \"tiny\" => n = 1\n      case \"small\" => n = 2\n      case \"medium\" => n = 3\n      case _ => n = 4\n");
    clean(&[("main.pr", &value)]);
    clean(&[("main.pr", &lines)]);

    let bool_val = format!("{BASE}  state active = true\n  derive d =\n    match active\n      true -> 1\n      false -> 2\n");
    let bool_lines = format!("{BASE}  state active = true\n  state n = 0\n  action pick\n    match active\n      true -> n = 1\n      false -> n = 2\n");
    let fixes = [
        (bool_val, "Choose with `?` and `:`: `active ? 1 : 2`."),
        (bool_lines, "Write `if active` in place of `match active` with the `true` case's lines beneath it, and `else` with the `false` case's."),
    ];
    for (source, fix) in fixes {
        let refusals = refusals_of(&[("main.pr", &source)]);
        let [refusal] = refusals.as_slice() else { panic!("one refusal, not {refusals:#?}") };
        assert_eq!((refusal.id, refusal.fix.as_str()), ("match.subject", fix));
    }
}

/// A `match` whose subject or case is written in brackets over two lines:
/// on a `boolean` it is refused with `match.subject` and no edit; on a
/// `string` with `case … =>` and trailing `case _` it checks clean.
#[test]
fn a_match_in_brackets_over_two_lines_is_read_where_it_stands() {
    let value_fix = "Choose with `?` and `:`: `active ? 1 : 2`.";
    let lines_fix = "Write `if active` in place of `match active` with the `true` case's lines beneath it, and `else` with the `false` case's.";
    let forms = [
        ("a value, its value matched", "  derive d =\n    match (\n      active)\n      true -> 1\n      false -> 2\n", value_fix),
        ("a value, a case's value", "  derive d =\n    match active\n      true -> (\n        1)\n      false -> 2\n", value_fix),
        ("lines, their value matched", "  state n = 0\n  action pick\n    match (\n      active)\n      true -> n = 1\n      false -> n = 2\n", lines_fix),
        ("lines, a case's line", "  state n = 0\n  action pick\n    match active\n      true -> n = (\n        1)\n      false -> n = 2\n", lines_fix),
        ("a value, a comment by its value matched", "  derive d =\n    match (\n      // the flag chosen\n      active)\n      true -> 1\n      false -> 2\n", value_fix),
        ("lines, a comment by their value matched", "  state n = 0\n  action pick\n    match (\n      // the flag chosen\n      active)\n      true -> n = 1\n      false -> n = 2\n", lines_fix),
    ];
    for (what, members, fix) in forms {
        let source = format!("{BASE}  state active = true\n{members}");
        let refusals = refusals_of(&[("main.pr", &source)]);
        let [refusal] = refusals.as_slice() else { panic!("{what}: one refusal, not {refusals:#?}") };
        assert_eq!(
            (refusal.id, refusal.message.as_str(), refusal.fix.as_str()),
            ("match.subject", "a `match` takes an `option<T>`, closed `enum<…>`, `string` or `number`, and `active` is a `boolean`", fix),
            "{what}"
        );
        assert!(refusal.write.is_none(), "{what}: no edit offered");
    }
    let clean_string = format!("{BASE}  state size: string = \"tiny\"\n  derive d =\n    match (\n      size)\n      case \"tiny\" => 1\n      case _ => 2\n");
    clean(&[("main.pr", &clean_string)]);
}

/// An open-value `match` on a number in a value or lines does not hit ternary
/// depth or `else if` limits, while in a view it stays within the region's
/// `MAX_ARMS` (`limit.plan`) limit.
#[test]
fn a_match_written_whole_stays_within_the_limits_of_its_place() {
    let val_130 = format!(
        "{BASE}  state n = 0\n  derive d =\n    match n\n{}      case _ => 130\n",
        (0..130).map(|i| format!("      case {i} => {i}\n")).collect::<String>()
    );
    clean(&[("main.pr", &val_130)]);

    let lines_80 = format!(
        "{BASE}  state n = 0\n  state m = 0\n  action pick\n    match n\n{}      case _ => m = 80\n",
        (0..80).map(|i| format!("      case {i} => m = {i}\n")).collect::<String>()
    );
    clean(&[("main.pr", &lines_80)]);

    let view_63 = format!(
        "{BASE}  state n = 0\n  view\n    column\n      match n\n{}        case _ => text \"other\"\n",
        (0..63).map(|i| format!("        case {i} => text \"{i}\"\n")).collect::<String>()
    );
    clean(&[("main.pr", &view_63)]);

    let view_64 = format!(
        "{BASE}  state n = 0\n  view\n    column\n      match n\n{}        case _ => text \"other\"\n",
        (0..64).map(|i| format!("        case {i} => text \"{i}\"\n")).collect::<String>()
    );
    let refused = refusals_of(&[("main.pr", &view_64)]);
    assert!(refused.iter().any(|r| r.id == "limit.plan"), "65 view arms: expected limit.plan, not {refused:#?}");
}

#[test]
fn root_only() {
    // A `task` in a component the stack shows.
    let source = format!("{BASE}  state due = false\n  task reminder  when due\n    after(1d, close)\n");
    refused_nth(&source, "root.only", "task", 0);
}

#[test]
fn type_mismatch() {
    refused("component App\n  derive d = 1 + true\n", "type.mismatch", "1 + true");
    refused("component App\n  state s = none\n", "type.needed", "none");
}

/// A checker limit. Here, how deep a type's deepest value is: at most 32
/// levels, the number one of them. The work budget is earned in
/// `check_work`.
#[test]
fn limit_type_nesting() {
    clean(&[("main.pr", &format!("component App\n  state s: number{} = []\n", "[]".repeat(31)))]);
    refused(&format!("component App\n  derive d = {}1{}\n", "[".repeat(32), "]".repeat(32)), "limit.type_nesting", "[[");
}

#[test]
fn fn_recursive() {
    refused("fn f(x: number): number = g(x)\nfn g(x: number): number = f(x)\ncomponent App\n", "fn.recursive", "f(x)\n");
}

/// A comparison with `none` says nothing of what the option holds: it is
/// taken apart with `match`.
#[test]
fn a_guard_leaves_an_option_an_option() {
    refused("component App\n  state a: option<number> = none\n  derive b = a != none ? a + 1 : 0\n", "optional.unguarded", "a + 1");
    clean(&[("main.pr", "component App\n  state a: option<number> = none\n  derive b = match a { case some(v) => v + 1, case none => 0 }\n")]);
}

#[test]
fn action_written_twice() {
    // Through an action run on a line.
    let source = "component App\n  state a = 1\n  action set\n    a = 2\n    other\n  action other\n    a = 3\n";
    refused(source, "action.written_twice", "other\n");
}

#[test]
fn one_branch_each_is_one_write_a_path() {
    clean(&[("main.pr", "component App\n  state a = 1\n  state b = true\n  action set\n    if b\n      a = 2\n    else\n      a = 3\n")]);
}

#[test]
fn action_recursive() {
    refused_nth("component App\n  action a\n    b\n  action b\n    a\n", "action.recursive", "a\n", 1);
}

/// Only a prop's type holds an action: `action` or `action(T)`, with no
/// action in what it takes. Every other declared type holds none, however
/// deep.
#[test]
fn only_a_prop_is_declared_holding_an_action() {
    // What a source answers, and a resource.
    refused("source f(): action  needs client\ncomponent App\n", "action.held", "action");
    refused("resource r: action  needs client\ncomponent App\n", "action.held", "action");
    refused("resource r: map(enum<\"x\", \"y\">, action)  needs client\ncomponent App\n", "action.held", "map(");
    // What a send, a send with an answer type, a source and an action
    // are handed.
    refused("send s(x: action)  needs server\ncomponent App\n", "action.held", "action)");
    refused("shape R\n  ok: boolean\nsend e(x: action): R  needs client\ncomponent App\n", "action.held", "action)");
    refused("source f(x: action): number  needs client\ncomponent App\n", "action.held", "action)");
    refused("component App\n  action a(x: option<action>)\n    exit\n", "action.held", "option<action>");
    // A shape's field, which is also what an answer carries.
    refused("shape S\n  runs: action[]\ncomponent App\n", "action.held", "action[]");
    // A state, a map's values and a list's items.
    refused("component App\n  state s: option<action> = none\n", "action.held", "option<action>");
    refused("component App\n  state s: option<map(enum<\"x\", \"y\">, action)> = none\n", "action.held", "option<map(");
    // A prop holds one only as itself.
    refused(&BASE.replace("    close: action\n", "    close: action[]\n"), "action.held", "action[]");
    refused(&BASE.replace("    close: action\n", "    close: action(action)\n"), "action.held", "action(action)");
}

/// The base program with `Home` declaring `close: action` and `lines`.
fn home_with(lines: &str) -> String {
    BASE.replace("component Home\n  props\n    close: action\n", &format!("component Home\n  props\n    close: action\n{lines}"))
}

/// What is done with an action: a line runs it. An action prop is always
/// given an action, so it is never `none`, and is never an option.
#[test]
fn an_action_is_run_and_never_none() {
    clean(&[("main.pr", &home_with("  action done\n    close\n"))]);
    refused(&home_with("  derive given = close != none\n"), "action.held", "close !=");
    let optional = BASE.replace("    close: action\n", "    close: option<action>\n");
    refused(&optional, "prop.optional_action", "option<action>");
}

#[test]
fn an_action_is_not_read_as_a_value() {
    refused(&home_with("  derive d = close\n"), "action.held", "close\n");
    refused(&home_with("  derive d = [close]\n"), "action.held", "close]");
    refused(&home_with("  derive d = close == close\n"), "action.held", "close ==");
    refused(&home_with("  derive d = true ? close : close\n"), "action.held", "close :");
    refused(&home_with("  derive d = `${close}`\n"), "action.held", "close}");
    refused(&home_with("  state s = close\n"), "action.held", "close\n");
    let source = format!("fn f(x: number): number = x\n{}", home_with("  derive d = f(close)\n"));
    refused(&source, "action.held", "close)");
    refused(&home_with("  action done\n    other(close)\n  action other(n: number)\n    close\n"), "action.held", "close)");
}

/// A parameter written `…name` is refused where it is written, on every
/// line that takes parameters: a call takes the parameters its
/// declaration names.
#[test]
fn a_rest_parameter_is_refused() {
    refused("send log(name: string, …fields)  needs server\ncomponent App\n", "parameter.rest", "…fields");
    refused("source look(…names: string): boolean  needs server\ncomponent App\n", "parameter.rest", "…names");
    refused("fn pick(…values: number): number = 1\ncomponent App\n", "parameter.rest", "…values");
    refused("event client opened(…fields)\ncomponent App\n", "parameter.rest", "…fields");
}

/// `enum` written alone lists no values, wherever it is written, and is
/// refused at `enum` (`enum.member_unquoted`); a map keyed by an enum
/// written in place checks clean.
#[test]
fn enum_alone_lists_no_values() {
    refused("resource r: map(enum, number)  needs client\ncomponent App\n", "enum.member_unquoted", "enum");
    refused("source f(p: enum): number  needs client\ncomponent App\n", "enum.member_unquoted", "enum");
    refused("source f(): map(enum, number)  needs client\ncomponent App\n", "enum.member_unquoted", "enum");
    refused("shape R\n  ok: boolean\nsend e(x: map(enum, number)): R  needs client\ncomponent App\n", "enum.member_unquoted", "enum");
    let source = "resource c: map(enum<\"x\", \"y\">, number[])  needs client\nresource d: number[]  needs client\ncomponent App\n  derive three = c[\"x\"]\n  derive four = d\n";
    clean(&[("main.pr", source)]);
}

/// A `resource` a host hands in names its side first. One with no side is
/// refused at its name.
#[test]
fn a_handed_in_resource_names_its_side_first() {
    let since = "component App\n  derive gone = match since(seen) { case some(d) => d, case none => 0s }\n";
    clean(&[("main.pr", &format!("resource seen: boolean  needs server\n{since}"))]);
    refused("resource seen: boolean\ncomponent App\n", "resource.place", "seen");
}

const PING: &str ="shape Pong\n  ok: boolean\nsend ping(): Pong  needs client\n";

/// A name means one thing at the place it is written: what one resolver
/// finds there, a value an action receives first, then the component's
/// own names, then the file's. Each place then says which kinds it takes,
/// and refuses any other where it is written.
#[test]
fn a_name_means_what_it_resolves_to_where_it_is_written() {
    // A mutation's `then` runs later, as its own action: the name after
    // it is the root's action of that name, whatever an action that sends
    // into it receives.
    let source = format!("{PING}component App\n  mutation pong: Pong  then done\n  action start(done: string)\n    send pong = ping()\n  action done\n    exit\n");
    clean(&[("main.pr", &source)]);
    // `path` names a route by its quoted name, never by a value the action
    // receives; a line naming that value is refused, since a line runs an
    // action; and a route's name is no name of the root, so a line naming
    // one names nothing.
    let source = BASE.replace("  action leave\n", "  action pick(home: string)\n    nav = push(nav, path(home))\n  action leave\n");
    refused(&source, "router.location", "home))");
    let source = BASE.replace("  action leave\n", "  action pick(open: string)\n    open\n  action leave\n");
    refused(&source, "name.wrong_role", "open\n  action leave");
    refused(&BASE.replace("    nav = push(nav, path(\"home\"))\n", "    home\n"), "name.unknown", "home\n");
    // What an `on` line runs and a route row's action each name a state
    // here: the `on` line takes one action of the root.
    let source = BASE.replace("  action open\n", "  state open_now = 1\n  action open\n").replace("  on started\n    open\n", "  on started\n    open_now\n");
    refused(&source, "on.action", "open_now\n  state");
    let source = BASE.replace("  action open\n", "  state quit = 1\n  action open\n").replace("Home(close=leave)", "Home(close=quit)");
    refused(&source, "name.wrong_role", "quit)");
    // A type is written in the types' names, where a state is not: a
    // state named like a shape leaves the shape the type, and a name only
    // a value has is no type.
    let source = "shape Product\n  id: string\ncomponent App\n  state Product = 1\n  state p: option<Product> = none\n";
    clean(&[("main.pr", source)]);
    let source = "component App\n  state Thing = 1\n  state p: option<Thing> = none\n";
    refused(source, "type.unknown", "Thing>");
    assert!(refusals_of(&[("main.pr", source)]).iter().all(|refusal| refusal.message.contains("a state")));
    // A route is named in the `routes` table, not among the root's names:
    // a state may be named like one.
    let source = BASE.replace("  action open\n", "  state home = 1\n  action open\n");
    clean(&[("main.pr", &source)]);
}

/// A word of the language means itself wherever its namespace is written,
/// so nothing that lives there is named one: a value or an action takes
/// no value word, and a shape, which is written as a type and as a value,
/// takes neither kind.
#[test]
fn name_reserved() {
    refused("component App\n  props\n    since: boolean\n", "name.reserved", "since");
    refused("component App\n  action pick(exit: number)\n    exit\n", "name.reserved", "exit");
    refused("shape map\n  id: string\ncomponent App\n", "name.reserved", "map");
    refused("fn f(since: number): number = since\ncomponent App\n", "name.reserved", "since");
    refused("send exit()  needs client\ncomponent App\n", "name.reserved", "exit");
    // A send with an answer type is named in a test's steps, so a word
    // that begins a step is reserved for it.
    refused("shape R\n  ok: boolean\nsend app(): R  needs client\ncomponent App\n", "name.reserved", "app()");
    refused("component App\n  state none = 1\n", "name.reserved", "none");
    let refusals = refusals_of(&[("main.pr", "component App\n  state exit = 1\n")]);
    assert!(refusals.iter().all(|refusal| refusal.message.contains("`exit` is a word of the language")), "{refusals:#?}");
}

/// A type word is no value, so a value may be named one, and a type
/// written with it is still the type: a state named `action` beside an
/// action prop, a prop named `duration` beside a `duration`.
#[test]
fn a_value_named_like_a_type_word_is_a_value() {
    clean(&[("main.pr", &BASE.replace("  action open\n", "  state action = 1\n  state map = 2\n  action open\n"))]);
    let source = "component App\n  props\n    duration: number\n    name: string\n  state wait_for: option<duration> = none\n  state names: option<map(enum<\"one\", \"two\">, string)> = none\n  derive d = duration + 1\n";
    clean(&[("main.pr", source)]);
    // Where a word of the other namespace is written, it means nothing
    // there.
    refused("component App\n  derive d = number\n", "name.unknown", "number\n");
    refused("component App\n  state s: option<here> = none\n", "type.unknown", "here>");
    // A name of the language's other words, for a field and a named
    // argument, which are reached through what owns them.
    clean(&[("main.pr", "shape Pick\n  go: string\n  here: number\ncomponent App\n  derive d = Pick(go=\"a\", here=1).here\n")]);
}

/// An enum's values are quoted text, so they need nothing brought in: an
/// enum written in another file's declarations takes its values quoted in
/// this one. A value written bare where that enum is wanted is refused as
/// unquoted (`value.unquoted`), once, with the edit that quotes it, and
/// the program with the edit put in place checks clean.
#[test]
fn an_enums_values_are_quoted_wherever_it_is_written() {
    let lib = "fn get(): enum<\"first\", \"secret\"> = \"first\"\nfn put(e: enum<\"first\", \"secret\">): boolean = true\nresource table: map(enum<\"first\", \"secret\">, number)  needs client\n";
    let pick = "component Pick\n  props\n    chosen: enum<\"first\", \"secret\">\n";
    let with = |main: &str| [("main.pr", main.to_string()), ("lib.pr", lib.to_string()), ("pick.pr", pick.to_string())];
    let cases = [
        // A comparison, beside a value of the enum.
        ("component App\n  derive d = get() == secret\n", "secret"),
        // A function's argument.
        ("component App\n  derive d = put(secret)\n", "secret"),
        // A map's key.
        ("component App\n  derive d = table[secret]\n", "secret"),
        // A route row's prop.
        ("routes nav\n  pick \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Pick(chosen=secret)\n", "secret"),
    ];
    for (body, needle) in cases {
        let main = format!("use get, put, table from \"lib\"\nuse Pick from \"pick\"\n{body}");
        let files = with(&main);
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, text.as_str())).collect();
        refused_at(&files, "value.unquoted", "main", needle, 0);
        let refusals = refusals_of(&files);
        let [refusal] = refusals.as_slice() else { panic!("one refusal: {refusals:#?}") };
        let edit = refusal.write.as_ref().expect("an edit");
        assert_eq!(edit.text, "\"secret\"", "{refusal:#?}");
        // With the value quoted, the same program is clean.
        let main = applied(&main, &edit.at, &edit.text);
        let files = with(&main);
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, text.as_str())).collect();
        clean(&files);
    }
}

/// The type `derive d = …` is given, or the ids it is refused with, in a
/// root with `value: option<number>`, `maybe: option<number[]>`,
/// `maybes: option<option<number>[]>` and `flag`.
fn derived(expression: &str) -> Result<String, Vec<&'static str>> {
    let source = format!(
        "component App\n  props\n    value: option<number>\n    maybe: option<number[]>\n    maybes: option<option<number>[]>\n  state flag = true\n  derive d = {expression}\n"
    );
    match support::checked(&[("main.pr", &source)], "main") {
        Ok(checked) => {
            let app = checked.components.iter().find(|component| component.root).expect("a root");
            let derive = app.derives.iter().find(|derive| derive.name.text == "d").expect("d");
            Ok(format!("{:?}", derive.value.ty))
        }
        Err(refused) => Err(refused.refusals.iter().map(|refusal| refusal.id).collect()),
    }
}

/// Values that must agree with no declared type give one type, joined
/// from all of them, and the order they are written in changes nothing.
#[test]
fn values_that_agree_give_one_type_in_either_order() {
    let optional_numbers = Ok("List(Optional(Number))".to_string());
    let optional_number = Ok("Optional(Number)".to_string());
    let boolean = Ok("Boolean".to_string());
    let pairs: [(&str, &str, Result<String, Vec<&str>>); 13] = [
        // List items.
        ("[some(1), value]", "[value, some(1)]", optional_numbers.clone()),
        // `if` branches.
        ("flag ? [1] : [value]", "flag ? [value] : [1]", optional_numbers.clone()),
        ("flag ? some(1) : none", "flag ? none : some(1)", optional_number.clone()),
        // `match` arms.
        (
            "match (flag ? some(1) : none) { case none => [1], case some(v) => [value] }",
            "match (flag ? some(1) : none) { case none => [value], case some(v) => [1] }",
            optional_numbers.clone(),
        ),
        ("match (flag ? some(1) : none) { case none => some(1), case some(v) => none }", "match (flag ? some(1) : none) { case none => none, case some(v) => some(1) }", optional_number),
        // A plain value beside an option, as an item, a branch or a
        // case, is written `some(…)`, as it is where a place wants an
        // option.
        ("[1, value]", "[value, 1]", Err(vec!["option.value_needed"])),
        ("flag ? 1 : none", "flag ? none : 1", Err(vec!["option.value_needed"])),
        ("flag ? 1 : value", "flag ? value : 1", Err(vec!["option.value_needed"])),
        ("match value { case some(v) => v, case none => none }", "match value { case none => none, case some(v) => v }", Err(vec!["option.value_needed"])),
        // A list taken apart and its other case: the item that may be
        // `none` on either side.
        ("match maybe { case some(m) => m, case none => [value] }", "match maybes { case some(m) => m, case none => [1] }", optional_numbers),
        // Both sides of a comparison.
        ("[1] == [value]", "[value] == [1]", boolean.clone()),
        ("value == none", "none == value", boolean),
        ("value < 1", "1 < value", Err(vec!["optional.unguarded"])),
    ];
    let mut differ = Vec::new();
    for (one, other, expected) in pairs {
        for written in [one, other] {
            let got = derived(written);
            if got != expected {
                differ.push(format!("`{written}`: expected {expected:?}, got {got:?}"));
            }
        }
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

#[test]
fn a_server_send_into_a_mutation_is_clean() {
    let source = "shape Checked\n  valid: boolean\nsend check(code: string): Checked  needs server\ncomponent App\n  mutation checked: Checked  then b\n  action a\n    send checked = check(\"x\")\n  action b\n    exit\n";
    clean(&[("main.pr", source)]);
}

#[test]
fn fact_history_args() {
    // A function handed what a host answers is no more fixed than the
    // host's answer.
    let source = "use count from \"nuxie/person\"\nresource label: string  needs server\nfn wrapped(x: string): string = x\ncomponent App\n  resource d = count(wrapped(label))\n";
    refused(source, "fact.history_args", "label))");
    // What a count counts is fixed when the plan is made, so her device
    // counts it with no connection: a name in a state is not.
    let source = "use count from \"nuxie/person\"\ncomponent App\n  state event = \"offer_shown\"\n  resource seen = count(event)\n";
    refused_nth(source, "fact.history_args", "event", 1);
}

/// A `match` on an `option<T>`: `case some(v)` names the value, and the
/// value matched stays an option in its case.
#[test]
fn some_names_the_value_and_the_subject_stays_an_option() {
    clean(&[("main.pr", "component App\n  state score: option<number> = none\n  derive next = match score { case none => 0, case some(s) => s + 1 }\n")]);
    let source = "component App\n  state score: option<number> = none\n  derive next = match score { case none => 0, case some(s) => score + 1 }\n";
    refused(source, "optional.unguarded", "score + 1");
}

/// An action prop is never given `none`.
#[test]
fn an_action_prop_is_never_given_none() {
    refused(&BASE.replace("Home(close=leave)", "Home(close=none)"), "name.wrong_role", "none");
}

/// A state starts from what is fixed when the plan is made, and a
/// component's state may also start from one of its props (the machine's
/// loader: a slot's start reads no state).
#[test]
fn state_start_not_fixed() {
    refused("component App\n  derive doubled = 2\n  state copy = doubled\n", "state.start_not_fixed", "doubled\n");
    refused("component App\n  props\n    given: option<number>\n  state copy = given\n", "state.start_not_fixed", "given\n");
    refused("derive known = 1\ncomponent App\n  state copy = known\n", "state.start_not_fixed", "known\n");
    refused("use app from \"nux/app\"\ncomponent App\n  state there = app.open\n", "state.start_not_fixed", "app.open\n");
    let source = "use count from \"nuxie/person\"\ncomponent App\n  resource xs = count(\"x\")\n  state bought = xs\n";
    refused(source, "state.start_not_fixed", "xs\n");
    // A component's state starts from its props, and not from its state.
    let source = with_label(&format!("{BASE}  state first = 1\n  state shown = first\n"));
    refused(&source, "state.start_not_fixed", "first\n");
}

#[test]
fn a_state_starts_from_fixed_values_or_a_prop() {
    let source = "fn twice(n: number): number = n * 2\ncomponent App\n  state a: enum<\"x\", \"y\">[] = [\"x\", \"y\"]\n  state c = true ? twice(2) : 1\n  state d = `${\"x\"} and ${1 + 2}`\n";
    clean(&[("main.pr", source)]);
    clean(&[("main.pr", &with_label(&format!("{BASE}  state shown = label\n  state twice = `${{label}} ${{label}}`\n")))]);
}

/// The base program, with a `label` prop on `Home` that the route gives.
fn with_label(source: &str) -> String {
    source.replace("Home(close=leave)", "Home(close=leave, label=\"x\")").replace("    close: action\n", "    close: action\n    label: string\n")
}

/// A shape shared between files is declared at the top of one, and each
/// file that needs it brings it in. An enum is written where it is used:
/// the same values written in two files are one type, and its values are
/// quoted text that needs nothing brought in.
#[test]
fn a_type_at_the_top_of_a_file_is_shared_by_name() {
    let plans = "shape Offer\n  plan: enum<\"a\", \"b\">\n";
    let main = "use Pick from \"pick\"\nuse Offer from \"plans\"\nroutes nav\n  pick \"/\"\n\ncomponent App\n  state plan: enum<\"a\", \"b\"> = \"a\"\n  derive offer = Offer(plan=\"b\")\n  view\n    for e in stack(nav) key=e.id\n      Pick(selected=plan)\n";
    let pick = "component Pick\n  props\n    selected: enum<\"a\", \"b\">\n";
    clean(&[("main.pr", main), ("pick.pr", pick), ("plans.pr", plans)]);
}

/// Files that bring names in from each other in a circle are refused at
/// the `use` that closes it: two files, three, and a file that brings
/// names in from itself.
#[test]
fn use_circle() {
    let a = "use B from \"b\"\nroutes nav\n  b \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      B\n";
    let b = "use c from \"c\"\ncomponent B\n  derive d = c\n";
    let c = "use App from \"main\"\nderive c = 1\n";
    // The files are walked in path order, `b` first, so the circle is
    // closed, and refused, at the `use` of `main` that comes back to `b`.
    refused_at(&[("main.pr", a), ("b.pr", b), ("c.pr", c)], "use.circle", "main", "\"b\"", 0);
    refused("use App from \"main\"\ncomponent App\n", "use.circle", "\"main\"");
}

/// Each edit `value.if_then` gives, put in place, gives a program that
/// checks clean: nested values, an `else if`, a condition that is a
/// choice itself, written bare or in brackets.
#[test]
fn a_value_written_with_if_then_else_checks_clean_once_its_edit_is_in_place() {
    for value in [
        "if expanded then 1 else 2",
        "if expanded then 1 else if not expanded then 2 else 3",
        "if expanded then if not expanded then 1 else 2 else 3",
        "if if expanded then false else true then 1 else 2",
        "if (if expanded then false else true) then 1 else 2",
        "(if expanded then 1 else 2) + 1",
    ] {
        let source = format!("{BASE}  state expanded = false\n  derive x = {value}\n");
        let parsed = primer_compile::read(&source);
        let [refusal] = parsed.refusals.as_slice() else { panic!("one refusal expected in:\n{source}\ngot {:#?}", parsed.refusals) };
        assert_eq!(refusal.id, "value.if_then");
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("an edit for {value}"));
        clean(&[("main.pr", &support::with_edit(&source, edit))]);
    }
}

/// Each edit `choice.colon_spaces` gives, put in place, gives a program
/// that checks clean. A choice whose `:` is spaced, its two values times
/// of day, is refused for the times, not for its `:`.
#[test]
fn a_choice_with_its_colon_written_tight_checks_clean_once_its_edit_is_in_place() {
    for value in ["expanded ? 10:20", "expanded ? 25:99", "(expanded\n    ? 10:20)"] {
        let source = format!("{BASE}  state expanded = false\n  derive x = {value}\n");
        let parsed = primer_compile::read(&source);
        let [refusal] = parsed.refusals.as_slice() else { panic!("one refusal expected in:\n{source}\ngot {:#?}", parsed.refusals) };
        assert_eq!(refusal.id, "choice.colon_spaces");
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("an edit for {value}"));
        clean(&[("main.pr", &support::with_edit(&source, edit))]);
    }
    let source = format!("{BASE}  state expanded = false\n  derive x = expanded ? 10:20 : 11:30\n");
    refused_nth(&source, "value.misplaced", "10:20", 0);
    refused_nth(&source, "value.misplaced", "11:30", 0);
}

/// A value written with `if` whose branch a bracket carries over several
/// lines, with a comment line among them, is given an edit that keeps
/// the comment on its line, so the bracket still carries on over it: put
/// in place, the program checks clean.
#[test]
fn a_value_written_with_if_then_else_keeps_a_comment_its_bracket_carries_on_over() {
    let source = format!(
        "{BASE}  state expanded = false\n  derive x = (if expanded then [\n    1,\n    // the first\n    2\n  ] else [])\n"
    );
    let parsed = primer_compile::read(&source);
    let [refusal] = parsed.refusals.as_slice() else { panic!("one refusal expected in:\n{source}\ngot {:#?}", parsed.refusals) };
    assert_eq!(refusal.id, "value.if_then");
    let edit = refusal.write.as_ref().expect("an edit");
    assert_eq!(edit.text, "expanded ? [\n    1,\n    // the first\n    2\n  ] : []");
    clean(&[("main.pr", &support::with_edit(&source, edit))]);
}

/// An `if … then` line of an action whose value a bracket carries on over
/// a line holding a comment is refused as `line.if_then` with no edit: the
/// edit is given only to an `if` line written on one line of text with
/// nothing beneath it, so no edit can lose the comment, and none is
/// withheld for it.
#[test]
fn an_if_then_line_carried_on_over_a_comment_is_given_no_edit() {
    let source = "component App\n  state c = false\n  state x = 0\n  action a\n    if c then x = (1 +\n      // one more\n      2)\n";
    let parsed = primer_compile::read(source);
    let refusal = parsed
        .refusals
        .iter()
        .find(|refusal| refusal.id == "line.if_then")
        .unwrap_or_else(|| panic!("refused as `line.if_then`: {:#?}", parsed.refusals));
    assert!(refusal.write.is_none(), "{refusal:#?}");
}

/// A value written with `if` that holds one inside a template's `${…}`
/// is given one edit that rewrites the whole value, the template's part
/// included, at any depth; an `if` value inside a template with none
/// around it is given its own edit, of that part. Put in place, each
/// checks clean.
#[test]
fn a_value_written_with_if_then_else_is_rewritten_inside_a_template_too() {
    let edited = |value: &str| {
        let source = format!("{BASE}  state expanded = false\n  derive x = {value}\n");
        let parsed = primer_compile::read(&source);
        let [refusal] = parsed.refusals.as_slice() else { panic!("one refusal expected in:\n{source}\ngot {:#?}", parsed.refusals) };
        assert_eq!(refusal.id, "value.if_then");
        let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("an edit for {value}"));
        clean(&[("main.pr", &support::with_edit(&source, edit))]);
        edit.text.clone()
    };
    assert_eq!(edited("if expanded then `${if expanded then 1 else 2}` else \"off\""), "expanded ? `${expanded ? 1 : 2}` : \"off\"");
    assert_eq!(
        edited("if expanded then `${if expanded then (if not expanded then 1 else 2) else 3}` else \"off\""),
        "expanded ? `${expanded ? (not expanded ? 1 : 2) : 3}` : \"off\""
    );
    assert_eq!(
        edited("if expanded then (if not expanded then `a ${if expanded then 1 else 2}` else \"b\") else \"off\""),
        "expanded ? (not expanded ? `a ${expanded ? 1 : 2}` : \"b\") : \"off\""
    );
    assert_eq!(edited("`n ${if expanded then 1 else 2}`"), "expanded ? 1 : 2");
}

/// A root that reads when the person was last seen and how long ago, with
/// `gone` worked out from `value`.
fn away_with(value: &str) -> String {
    format!("use last_seen, away from \"nuxie/person\"\n\ncomponent App\n  derive seen = last_seen\n  derive long = away\n  derive gone = {value}\n")
}

/// The forms of `since` a newcomer writes first are each refused at what
/// is wrong, with what to write there.
#[test]
fn since_written_as_other_languages_write_it() {
    refused_nth(&away_with("since last_seen"), "syntax.after_end", "last_seen", 2);
    refused(&away_with("since(3d)"), "since.argument", "3d");
    refused(&away_with("since()"), "since.argument", "since()");
    refused(&away_with("now - last_seen"), "foreign.now", "now");
    refused(&away_with("away > 3"), "type.mismatch", "3");
    refused(&away_with("since(long > 1d)"), "since.argument", "long > 1d");
    clean(&[("main.pr", &away_with("(match last_seen { case some(last_seen) => since(last_seen), case none => 0s }) > 3d"))]);
    clean(&[("main.pr", &away_with("away > 3d"))]);
}

/// `since` handed the name a `case some(v)` gives, where its `match`
/// matched `some` of a fact, is refused with the fact's own name as the
/// fix. Where the `match` wrote the fact as a plain name that reads it
/// where `since` is, the edit writes that name in place of the case name,
/// and the program it gives is the one written by hand, which checks
/// clean. Where the case name hides the fact's name, no edit is given.
#[test]
fn since_of_a_case_name_is_handed_the_fact() {
    let app_use = "use app from \"nux/app\"\n\n";
    let alias_use = "use app as presence from \"nux/app\"\n\n";
    let fact = "use app from \"nux/app\"\nderive ready = app.open\n\n";
    let rows = [
        (
            "app.open",
            app_use,
            "match some(app.open) { case some(h) => since(h), case none => none }",
            Some("match some(app.open) { case some(h) => since(app.open), case none => none }"),
        ),
        (
            "aliased presence.open",
            alias_use,
            "match some(presence.open) { case some(h) => since(h), case none => none }",
            Some("match some(presence.open) { case some(h) => since(presence.open), case none => none }"),
        ),
        (
            "app.open hidden by case name",
            app_use,
            "match some(app.open) { case some(app) => since(app), case none => none }",
            None,
        ),
        (
            "aliased presence.open hidden by case name",
            alias_use,
            "match some(presence.open) { case some(presence) => since(presence), case none => none }",
            None,
        ),
        (
            "a fact",
            fact,
            "match some(ready) { case some(r) => since(r), case none => none }",
            Some("match some(ready) { case some(r) => since(ready), case none => none }"),
        ),
        ("a fact the case name hides", fact, "match some(ready) { case some(ready) => since(ready), case none => none }", None),
    ];
    let program = |top: &str, value: &str| format!("{top}component App\n  derive gone = {value}\n");
    for (what, top, wrong, by_hand) in rows {
        let source = program(top, wrong);
        let refusals = refusals_of(&[("main.pr", &source)]);
        let [refusal] = refusals.as_slice() else { panic!("{what}: one refusal, not {refusals:#?}") };
        assert_eq!(refusal.id, "since.argument", "{what}: {refusal:#?}");
        assert_eq!(refusal.written, Some(refusals::Written::SinceCaseName), "{what}: {refusal:#?}");
        match (&refusal.write, by_hand) {
            (Some(edit), Some(by_hand)) => {
                let edited = applied(&source, &edit.at, &edit.text);
                let by_hand = program(top, by_hand);
                assert_eq!(edited, by_hand, "{what}");
                clean(&[("main.pr", &edited)]);
            }
            (None, None) => {
                assert!(refusal.fix.contains("Rename "), "{what}: shadowed fix must advise renaming first: {}", refusal.fix);
                if what == "aliased presence.open hidden by case name" {
                    assert!(refusal.fix.contains("`presence.open`"), "{what}: must reference alias: {}", refusal.fix);
                    assert!(!refusal.fix.contains("`app.open`"), "{what}: must not reference shadowed default name: {}", refusal.fix);
                }
            }
            (write, _) => panic!("{what}: {write:?}"),
        }
    }
}

/// A member named like a value of the enum it is compared with hides no
/// value, since the value is quoted: the bare name is the member, and the
/// quoted text is the value, whatever the member holds.
#[test]
fn a_member_named_like_a_value_hides_no_value() {
    let with = |failed: &str, other: &str| {
        format!("component App\n  state wanted: enum<\"completed\", \"failed\"> = \"completed\"\n  state failed{failed}\n  derive same = wanted == {other}\n")
    };
    clean(&[("main.pr", &with(": enum<\"completed\", \"failed\"> = \"completed\"", "failed"))]);
    clean(&[("main.pr", &with(" = false", "\"failed\""))]);
}

/// A `let` takes no name already in reach, a declaration at the top of the
/// file among them: a `let` named like a resource would hide it from the
/// lines after it.
#[test]
fn a_let_takes_no_name_at_the_top_of_the_file() {
    let with = |name: &str| {
        format!(
            "event client started()\n\nresource data: option<number>  needs client\nresource other: option<number>  needs client\n\ncomponent App\n  state result = 0\n  on started\n    leave\n  action leave\n    exit\n  action pick\n    let {name} = other\n    result = match data {{ case some(d) => d + 1, case none => 0 }}\n"
        )
    };
    refused_nth(&with("data"), "name.declared_twice", "data", 1);
    clean(&[("main.pr", &with("picked"))]);
}

/// A resource's `when` and arguments are worked out again as the root's
/// values change, as a derive's body is, and are checked as one: the same
/// names in reach, the same nearest names offered, the same types and the
/// same refusals with the same words, in either body of the resource.
#[test]
fn a_resource_s_bodies_are_checked_as_a_derive_s_body_is() {
    let program = |derive: &str, argument: &str, when: &str| {
        format!(
            "shape Availability\n  taken: boolean\n\
             source check_username(name: string): Availability  needs server\n\
             component App\n  state name = \"ada\"\n  derive d = {derive}\n  \
             resource check = check_username(name={argument})  when {when}\n  \
             action leave\n    exit\n"
        )
    };
    let words = |source: &str| -> Vec<(&'static str, String, String)> {
        refusals_of(&[("main.pr", source)]).into_iter().map(|refusal| (refusal.id, refusal.message, refusal.fix)).collect()
    };
    let wrapped = |body: &str| format!("{body} ? \"a\" : \"b\"");
    for body in ["nmae == \"\"", "leave == \"\"", "current(name)", "pending(nmae)", "1 + \"a\" == 2"] {
        let as_derive = words(&program(body, "name", "name != \"\""));
        assert!(!as_derive.is_empty(), "{body}");
        assert_eq!(words(&program("name == \"\"", "name", body)), as_derive, "{body} in the `when`");
        let as_derive = words(&program(&wrapped(body), "name", "name != \"\""));
        assert_eq!(words(&program("name == \"\"", &wrapped(body), "name != \"\"")), as_derive, "{body} in an argument");
    }
}

#[test]
fn action_written_twice_attaches_first_write_and_indirect_callee_witness_spans() {
    // 1. Direct write twice in one action: `also` names the first write span.
    let direct = "\
component App
  state count = 0
  action bump
    count = 1
    count = 2
";
    let refs = refusals_of(&[("main.pr", direct)]);
    let [r] = refs.as_slice() else { panic!("expected 1 refusal, got {refs:#?}") };
    assert_eq!(r.id, "action.written_twice");
    assert_eq!(r.at.start.line, 5);
    assert_eq!(r.also.len(), 1, "{r:#?}");
    assert_eq!(r.also[0].at.start.line, 4);
    assert!(r.also[0].note.contains("`count` was first written here"), "{r:#?}");

    // 2. Direct write followed by 1-hop callee write: `also` includes first write
    //    AND the assignment inside `helper`.
    let callee_second = "\
component App
  state count = 0
  action helper
    count = 2
  action bump
    count = 1
    helper
";
    let refs2 = refusals_of(&[("main.pr", callee_second)]);
    let [r2] = refs2.as_slice() else { panic!("expected 1 refusal, got {refs2:#?}") };
    assert_eq!(r2.id, "action.written_twice");
    assert_eq!(r2.at.start.line, 7);
    assert!(r2.message.contains("`helper` writes it too"), "{r2:#?}");
    let lines2: Vec<u32> = r2.also.iter().map(|p| p.at.start.line).collect();
    assert_eq!(lines2, vec![6, 4], "expected first write (line 6) + callee assign (line 4): {r2:#?}");
    assert!(r2.also[1].note.contains("`helper` writes `count` here"), "{r2:#?}");

    // 3. 2-hop callee write (`outer -> mid -> leaf`) followed by direct write:
    //    `also` includes call-site `via mid` AND leaf assignment inside `leaf`.
    let two_hop = "\
component App
  state count = 0
  action leaf
    count = 1
  action mid
    leaf
  action outer
    mid
    count = 2
";
    let refs3 = refusals_of(&[("main.pr", two_hop)]);
    let [r3] = refs3.as_slice() else { panic!("expected 1 refusal, got {refs3:#?}") };
    assert_eq!(r3.id, "action.written_twice");
    assert_eq!(r3.at.start.line, 9);
    let lines3: Vec<u32> = r3.also.iter().map(|p| p.at.start.line).collect();
    assert_eq!(lines3, vec![8, 4], "expected call site (line 8) + leaf assign (line 4): {r3:#?}");
    assert!(r3.also[0].note.contains("via `mid`"), "{r3:#?}");
    assert!(r3.also[1].note.contains("`leaf` writes `count` here"), "{r3:#?}");
}

#[test]
fn symbol_index_collects_defs_refs_shorthand_aliases_stories_takes_and_respects_flag() {
    use primer_compile::refs::{RefKind, SelectorResolution, SymbolKind};
    use primer_compile::{CheckOptions, check_with_options};

    let files = [
        (
            "main.pr",
            "\
use Badge as Pill from \"./badge\"
use EggsPage from \"./pages\"
use Item from \"./types\"

routes nav
  home \"/\"
  other \"/other\"

event client started()

style Card
  padding=8

theme
  ink = \"light-dark(#111111, #FFFFFF)\"

fn double(flock: number): number = flock + flock

component App
  state flock = 3
  derive doubled = double(flock)

  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action bump
    flock = flock + 1

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        EggsPage(flock)
      if e.name == \"other\"
        Pill(label=\"hi\")

take intro
  event started
  expect route home
",
        ),
        (
            "pages.pr",
            "\
export component EggsPage
  props
    flock: number
  view
    box class=Card
      text `${flock}` color=\"ink\"
",
        ),
        (
            "badge.pr",
            "\
export component Badge
  props
    label: string
  view
    text label
",
        ),
        (
            "types.pr",
            "\
export shape Item
  title: string
",
        ),
        (
            "main.test.pr",
            "\
test \"starts on home\"
  event started
  expect route home
  expect state flock == 3
",
        ),
    ];

    //Wait: pages.pr needs `use Card` or keep style in main.pr -> let's test without cross-file unimported style.
    let files_clean = [
        files[0],
        (
            "pages.pr",
            "\
export component EggsPage
  props
    flock: number
  view
    text `${flock}`
",
        ),
        files[2],
        files[3],
        files[4],
    ];

    // 1. Default `collect_refs: false` has zero index overhead (`symbols == None`).
    let default_checked = check_with_options(&files_clean, CheckOptions::default(), "main")
        .expect("compiles cleanly");
    assert!(default_checked.symbols.is_none());

    // 2. `collect_refs: true` populates defs, refs, shorthand props, aliases, stories, takes,
    //    and does NOT treat shadowed `let flock = 99` as a ref to `App.flock`.
    let checked = check_with_options(
        &files_clean,
        CheckOptions { collect_refs: true, ..CheckOptions::default() },
        "main",
    )
    .expect("compiles cleanly with collect_refs");
    let index = checked.symbols.as_ref().expect("SymbolIndex populated");
    let paths: Vec<String> = checked.files.iter().map(|f| format!("{}.pr", f.path)).collect();

    // Ambiguous bare `flock` returns 2 candidates (`App.flock` state & `EggsPage.flock` prop).
    match index.resolve_selector("flock", &paths) {
        SelectorResolution::Ambiguous(cands) => assert_eq!(cands.len(), 2),
        other => panic!("expected Ambiguous for `flock`, got {other:?}"),
    }

    // Qualified `EggsPage.flock` has ShorthandProp + Read refs.
    let SelectorResolution::Exact(prop_def) = index.resolve_selector("EggsPage.flock", &paths)
    else {
        panic!("expected Exact for EggsPage.flock");
    };
    assert_eq!(prop_def.kind, SymbolKind::Prop);
    let prop_refs = index.refs_for(prop_def.id);
    assert!(prop_refs.iter().any(|r| r.kind == RefKind::ShorthandProp), "{prop_refs:#?}");
    assert!(prop_refs.iter().any(|r| r.kind == RefKind::Read), "{prop_refs:#?}");

    // `App.flock` has Read, Write, and StoryRef, and NO ref on `fn double(flock: number)` (line 17).
    let SelectorResolution::Exact(state_def) = index.resolve_selector("App.flock", &paths) else {
        panic!("expected Exact for App.flock");
    };
    let state_refs = index.refs_for(state_def.id);
    assert!(state_refs.iter().any(|r| r.kind == RefKind::Write), "{state_refs:#?}");
    assert!(state_refs.iter().any(|r| r.kind == RefKind::StoryRef), "{state_refs:#?}");
    assert!(
        state_refs.iter().all(|r| r.span.start.line != 17),
        "fn parameter `flock` on line 17 must not be indexed as App.flock ref: {state_refs:#?}"
    );

    // `Badge` has AliasImport (`use Badge as Pill`) and alias-marked reference (`Pill(...)`).
    let SelectorResolution::Exact(badge_def) = index.resolve_selector("Badge", &paths) else {
        panic!("expected Exact for Badge");
    };
    let badge_refs = index.refs_for(badge_def.id);
    assert!(badge_refs.iter().any(|r| r.kind == RefKind::AliasImport), "{badge_refs:#?}");
    assert!(badge_refs.iter().any(|r| r.via_alias), "{badge_refs:#?}");

    // Route `home` has both `StoryRef` (`main.test.pr`) and `TakeRef` (`take intro`).
    let SelectorResolution::Exact(route_def) = index.resolve_selector("home", &paths) else {
        panic!("expected Exact for route home");
    };
    let route_refs = index.refs_for(route_def.id);
    assert!(route_refs.iter().any(|r| r.kind == RefKind::StoryRef), "{route_refs:#?}");
    assert!(route_refs.iter().any(|r| r.kind == RefKind::TakeRef), "{route_refs:#?}");

    // ThemeToken `ink`, Style `Card`, Function `double`, ShapeField `Item.title` all indexed.
    assert!(matches!(index.resolve_selector("ink", &paths), SelectorResolution::Exact(d) if d.kind == SymbolKind::ThemeToken));
    assert!(matches!(index.resolve_selector("Card", &paths), SelectorResolution::Exact(d) if d.kind == SymbolKind::Style));
    assert!(matches!(index.resolve_selector("double", &paths), SelectorResolution::Exact(d) if d.kind == SymbolKind::Function));
    assert!(matches!(index.resolve_selector("Item.title", &paths), SelectorResolution::Exact(d) if d.kind == SymbolKind::ShapeField));
}

#[test]
fn symbol_index_covers_hearings_stack_router_route_comparisons_story_aliases_nested_fields_and_top_level_ambiguity() {
    use primer_compile::refs::{RefKind, SelectorResolution, SymbolKind};
    use primer_compile::{CheckOptions, check_with_options};

    let files = [
        (
            "main.pr",
            "\
use Order from \"./events\"
use started as launch from \"./events\"
use log_order as send_log from \"./events\"
use save_order as call_save from \"./events\"

routes nav
  home \"/home\"
  detail \"/detail\"

derive count = 1

component App
  state count = 0
  mutation saved: Order

  derive on_home = match top(nav) { case some(entry) => entry.name == \"home\", case none => false }

  derive opt_home = top(nav)?.name == some(\"home\")

  on launch
    once(open)

  action open
    nav = push(nav, path(\"home\"))
    send_log(order=Order(amount=42))
    send saved = call_save(order=Order(amount=42))

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page(flag=on_home and opt_home)
      if e.name == \"detail\"
        Page(flag=false)

component Page
  props
    flag: boolean
  view
    text `${flag ? \"yes\" : \"no\"}`
",
        ),
        (
            "events.pr",
            "\
export shape Order
  amount: number

export event client started()
export send log_order(order: Order)  needs server
export send save_order(order: Order): Order  needs client
",
        ),
        (
            "main.test.pr",
            "\
test \"covers aliases and nested fields\"
  event launch
  expect sent send_log order.amount=42
  expect state pending(saved)
  call_save answers amount=42
  expect state not pending(saved)
",
        ),
    ];

    let checked = check_with_options(
        &files,
        CheckOptions { collect_refs: true, ..CheckOptions::default() },
        "main",
    )
    .expect("compiles cleanly with collect_refs");
    let index = checked.symbols.as_ref().expect("SymbolIndex populated");
    let paths: Vec<String> = checked.files.iter().map(|f| format!("{}.pr", f.path)).collect();

    let main_file_idx = checked
        .files
        .iter()
        .position(|f| f.path == "main")
        .expect("main file");

    // 1. Hearing action (`on launch / once(open)`) is indexed as a Call ref to `App.open`.
    let SelectorResolution::Exact(open_def) = index.resolve_selector("App.open", &paths) else {
        panic!("expected Exact for App.open");
    };
    let open_refs = index.refs_for(open_def.id);
    assert!(
        open_refs.iter().any(|r| r.kind == RefKind::Call && r.file.0 == main_file_idx),
        "expected Call ref to App.open from `on launch / once(open)`: {open_refs:#?}"
    );

    // 2. Router state read in `for e in stack(nav) key=e.id` is indexed as a Read ref to `App.nav`.
    let SelectorResolution::Exact(nav_def) = index.resolve_selector("App.nav", &paths) else {
        panic!("expected Exact for App.nav");
    };
    let nav_refs = index.refs_for(nav_def.id);
    // Should include `top(nav)` x2, `nav = ...` (Write), `push(nav, ...)` (Read), AND `stack(nav)` (Read on line 29).
    assert!(
        nav_refs.iter().any(|r| r.kind == RefKind::Read && r.span.start.line == 29),
        "expected Read ref on `stack(nav)` at line 29: {nav_refs:#?}"
    );

    // 3. Route comparisons outside stack rows (`entry.name == "home"` on line 16 and `top(nav)?.name == some("home")` on line 18).
    let SelectorResolution::Exact(home_def) = index.resolve_selector("home", &paths) else {
        panic!("expected Exact for route home");
    };
    let home_refs = index.refs_for(home_def.id);
    assert!(
        home_refs.iter().any(|r| r.kind == RefKind::RouteRef && r.quoted && r.span.start.line == 16),
        "expected quoted RouteRef on `entry.name == \"home\"` (line 16): {home_refs:#?}"
    );
    assert!(
        home_refs.iter().any(|r| r.kind == RefKind::RouteRef && r.quoted && r.span.start.line == 18),
        "expected quoted RouteRef on `top(nav)?.name == some(\"home\")` (line 18): {home_refs:#?}"
    );

    // 4. Story references to aliased imports (`event launch`, `expect sent send_log`, `call_save answers`)
    //    are marked `via_alias == true` by resolving aliases in the root scope file (`main.pr`).
    let test_file_idx = checked
        .files
        .iter()
        .position(|f| f.path.ends_with(".test"))
        .expect("test file");
    let SelectorResolution::Exact(ev_def) = index.resolve_selector("started", &paths) else {
        panic!("expected Exact for event started");
    };
    assert!(
        index
            .refs_for(ev_def.id)
            .iter()
            .any(|r| r.file.0 == test_file_idx && r.kind == RefKind::StoryRef && r.via_alias),
        "expected `event launch` in main.test.pr to be marked via_alias=true: {:#?}",
        index.refs_for(ev_def.id)
    );
    let SelectorResolution::Exact(send_def) = index.resolve_selector("log_order", &paths) else {
        panic!("expected Exact for send log_order");
    };
    assert!(
        index
            .refs_for(send_def.id)
            .iter()
            .any(|r| r.file.0 == test_file_idx && r.kind == RefKind::StoryRef && r.via_alias),
        "expected `expect sent send_log` in main.test.pr to be marked via_alias=true: {:#?}",
        index.refs_for(send_def.id)
    );
    let SelectorResolution::Exact(ext_def) = index.resolve_selector("save_order", &paths) else {
        panic!("expected Exact for extern save_order");
    };
    assert!(
        index
            .refs_for(ext_def.id)
            .iter()
            .any(|r| r.file.0 == test_file_idx && r.kind == RefKind::StoryRef && r.via_alias),
        "expected `call_save answers` in main.test.pr to be marked via_alias=true: {:#?}",
        index.refs_for(ext_def.id)
    );

    // 5. Nested shape field in `expect sent send_log order.amount=42` is indexed as StoryRef.
    let SelectorResolution::Exact(amount_def) = index.resolve_selector("Order.amount", &paths)
    else {
        panic!("expected Exact for Order.amount");
    };
    let amount_test_refs: Vec<_> = index
        .refs_for(amount_def.id)
        .into_iter()
        .filter(|r| r.file.0 == test_file_idx)
        .collect();
    // Both `expect sent send_log order.amount=42` (line 3) and `call_save answers amount=42` (line 5).
    assert!(
        amount_test_refs.iter().any(|r| r.span.start.line == 3),
        "expected nested `order.amount` in `expect sent` (line 3) to be indexed: {amount_test_refs:#?}"
    );

    // 6. `expect state pending(saved)` indexes `App.saved` as StoryRef.
    let SelectorResolution::Exact(saved_def) = index.resolve_selector("App.saved", &paths) else {
        panic!("expected Exact for App.saved");
    };
    assert!(
        index
            .refs_for(saved_def.id)
            .iter()
            .any(|r| r.file.0 == test_file_idx && r.kind == RefKind::StoryRef),
        "expected `expect state pending(saved)` to index App.saved: {:#?}",
        index.refs_for(saved_def.id)
    );

    // 7. Bare `count` is ambiguous between top-level `derive count` and `App.count`,
    //    and disambiguates cleanly with `main.pr::count` and `App.count`.
    match index.resolve_selector("count", &paths) {
        SelectorResolution::Ambiguous(cands) => {
            assert_eq!(cands.len(), 2, "expected 2 candidates for bare `count`: {cands:#?}");
        }
        other => panic!("expected Ambiguous for bare `count`, got {other:?}"),
    }
    let SelectorResolution::Exact(top_count) = index.resolve_selector("main.pr::count", &paths)
    else {
        panic!("expected Exact for `main.pr::count`");
    };
    assert_eq!(top_count.kind, SymbolKind::Fact);
    let SelectorResolution::Exact(state_count) = index.resolve_selector("App.count", &paths)
    else {
        panic!("expected Exact for `App.count`");
    };
    assert_eq!(state_count.kind, SymbolKind::State);
}

#[test]
fn wave_c2a_resource_retry_validation_bounds_and_eligibility_refusals() {
    use primer_compile::{Header, compile};
    use primer_plan::ReadRetry;

    const HEADER: Header<'static> = Header {
        app: "app",
        experience: "retry-refusals",
        version: 1,
    };

    // 1. Valid resource retry compiles and emits `ReadRetry` onto `ReadRow`,
    //    while `retry` and `backoff` remain contextual identifiers elsewhere.
    let ok_src = r#"
shape Catalog
  count: number

source fetch_catalog(region: string): Catalog  needs server

event client opened()

component App
  state retry = true
  state backoff = 1
  state region = "us"
  resource catalog = fetch_catalog(region) when retry retry=backoff(3, base=500ms, max=5s) transient
  resource max_bounds = fetch_catalog(region) retry=backoff(10, base=60s, max=5m)
  resource min_bounds = fetch_catalog(region) retry=backoff(1, base=1ms, max=1ms)
  on opened
    noop
  action noop
"#;
    let plan = compile(&[("main.pr", ok_src)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("expected valid retry resources to compile:\n{}", r.text(&[("main.pr", ok_src)])));
    assert_eq!(
        plan.tables().reads[0].retry,
        Some(ReadRetry { max_attempts: 3, base_ms: 500, max_ms: 5_000 })
    );
    assert_eq!(
        plan.tables().reads[1].retry,
        Some(ReadRetry { max_attempts: 10, base_ms: 60_000, max_ms: 300_000 })
    );
    assert_eq!(
        plan.tables().reads[2].retry,
        Some(ReadRetry { max_attempts: 1, base_ms: 1, max_ms: 1 })
    );

    let refuse_id = |src: &str, expected_id: &str| {
        let Err(refused) = compile(&[("main.pr", src)], "main", &HEADER) else {
            panic!("expected `{expected_id}` refusal, but compiled:\n{src}");
        };
        assert!(
            refused.refusals.iter().any(|r| r.id == expected_id),
            "expected `{expected_id}`, got {:?} for:\n{src}",
            refused.refusals
        );
    };

    // 2. Refuse retry= on mutation.
    refuse_id(
        r#"
shape Receipt
  ok: boolean
component App
  mutation bought: Receipt retry=backoff(3, base=500ms, max=5s)
"#,
        "mutation.retry",
    );

    // 3. Refuse retry= on handed-in resource.
    refuse_id(
        r#"
shape Profile
  name: string
resource profile: Profile retry=backoff(3, base=500ms, max=5s) needs server
component App
"#,
        "resource.retry",
    );

    // 4. Refuse retry= on count(...).
    refuse_id(
        r#"
use count from "nuxie/person"
component App
  resource shown = count("offer_shown") retry=backoff(3, base=500ms, max=5s)
"#,
        "count.not_asked",
    );

    // 4b. Refuse retry= on assigned(...).
    refuse_id(
        r#"
use assigned from "nuxie/experiments"
component App
  resource arm: enum<"a", "b"> = assigned("exp") retry=backoff(3, base=500ms, max=5s)
"#,
        "assigned.not_fixed",
    );

    // 5. Refuse retry= on publish-time nuxie/media read.
    refuse_id(
        r#"
use picture from "nuxie/media"
component App
  resource hero = picture(model="xai/grok-imagine-image-2.0", prompt="quiet lake") retry=backoff(2, base=500ms, max=5s)
"#,
        "media.asset_fixed",
    );

    // 6. Refuse invalid bounds, non-literal args, duplicate args, missing args, unknown strategy.
    let bad_clauses = [
        "retry=backoff(0, base=500ms, max=5s)",
        "retry=backoff(11, base=500ms, max=5s)",
        "retry=backoff(-1, base=500ms, max=5s)",
        "retry=backoff(1.5, base=500ms, max=5s)",
        "retry=backoff(n, base=500ms, max=5s)",
        "retry=backoff(3, base=0ms, max=5s)",
        "retry=backoff(3, base=61s, max=5m)",
        "retry=backoff(3, base=5s, max=4s)",
        "retry=backoff(3, base=500ms, max=6m)",
        "retry=backoff(3, base=500ms, base=1s, max=5s)",
        "retry=backoff(3, base=500ms, max=5s, max=10s)",
        "retry=backoff(3, base=500ms)",
        "retry=backoff(3, max=5s)",
        "retry=backoff(base=500ms, max=5s)",
        "retry=backoff(3, base=500ms, max=5s, jitter=1s)",
        "retry=backoff(base=500ms, max=5s, 2)",
        "retry=backoff(base=500ms, 2, max=5s)",
        "retry=linear(3, base=500ms, max=5s)",
        "retry=3",
    ];
    for clause in bad_clauses {
        let src = format!(
            r#"
shape Catalog
  count: number
source fetch_catalog(): Catalog  needs server
component App
  state n = 3
  resource catalog = fetch_catalog() {clause}
"#
        );
        refuse_id(&src, "resource.retry");
    }

    // 7. Ordering mistakes (`transient` before `retry=`, `retry=` before `when`, duplicate `retry=`).
    for (clause, expected_id) in [
        ("transient retry=backoff(3, base=500ms, max=5s)", "syntax.expected"),
        ("retry=backoff(3, base=500ms, max=5s) when ok", "syntax.expected"),
        ("retry=backoff(1, base=100ms, max=1s) retry=backoff(2, base=100ms, max=1s)", "syntax.twice"),
    ] {
        let src = format!(
            r#"
shape Catalog
  count: number
source fetch_catalog(): Catalog  needs server
component App
  state ok = true
  resource catalog = fetch_catalog() {clause}
"#
        );
        refuse_id(&src, expected_id);
    }
}
