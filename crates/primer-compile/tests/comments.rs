//! Comments: a whole line that starts with `//`. The reader keeps each
//! with the item below it, or with the item that holds the line below it,
//! and the ones after the last line of code apart, each with its text and
//! its place exact. A comment after code, or one written with `--`, is
//! refused where it starts.

mod common;

use common::{clean, component, members, read_placed, span, tree};
use primer_compile::read;
use primer_compile::refusals;
use primer_compile::syntax::{Comment, Declaration, Member, Node, Span, Step};

const COMMENT_AFTER_CODE: &str = refusals::COMMENT_AFTER_CODE.id;
const COMMENT_DASHES: &str = refusals::COMMENT_DASHES.id;

fn texts(comments: &[Comment]) -> Vec<&str> {
    comments.iter().map(|comment| comment.text.as_str()).collect()
}

#[test]
fn consecutive_comments_are_kept_together_on_the_declaration_below() {
    let source = "\
// The first line.
//   indented text, kept as written
//
use Product from \"nux/store\"
// Where the plans are listed.
  // any indentation
component Root
";
    let file = clean(source);
    assert_eq!(texts(&file.uses[0].comments), [" The first line.", "   indented text, kept as written", ""]);
    assert_eq!(file.uses[0].comments[1].span, span(2, 1, 2, 36));
    let root = component(&file);
    assert_eq!(texts(&root.comments), [" Where the plans are listed.", " any indentation"]);
    assert_eq!(root.comments[1].span, span(6, 3, 6, 21));
    assert!(file.comments_after.is_empty());
}

#[test]
fn a_comment_at_the_end_of_a_block_goes_with_what_follows_it() {
    let source = "\
component Root
  action a
    go(x)
    // after the last step
  state s = 1
  // at the end of the component
component Other
  state t = 1
// at the end of the file
  // and another
";
    let file = clean(source);
    let [Member::Action(action), Member::State(state)] = members(&file) else { panic!() };
    let [Step::Call { comments, .. }] = action.steps.as_slice() else { panic!() };
    assert!(comments.is_empty());
    assert_eq!(texts(&state.comments), [" after the last step"]);
    let Some(Declaration::Component(other)) = file.declarations.get(1) else { panic!() };
    assert_eq!(texts(&other.comments), [" at the end of the component"]);
    assert_eq!(texts(&file.comments_after), [" at the end of the file", " and another"]);
}

#[test]
fn each_kind_of_item_keeps_its_own() {
    let source = "\
// shape
shape Offer
  // field
  price: number
// answered send
send buy(product: Product): Offer  needs client
// send
send seen(name: string)  needs server
// fn
fn label(plan: Plan): string = \"x\"
// routes
routes nav
  // row
  home \"/home\"
component Root
  // props
  props
    // a prop
    plans: Product[]
  // state
  state plan =
    // the value beneath, on the state
    match picked
      // a case
      case none => 1
      case some(p) => 2
  // action
  action a
    // assign
    plan = annual
    // if
    if yes
      // call
      go(x)
    // else
    else
      back
  // view
  view
    // element
    column
      // attribute line, on the element
      gap=8
      // if node
      if yes
        text \"a\"
  // on
  on x
    // the line beneath, on the `on` line
    start
  // task
  task w  when here
    // schedule line, on the task
    after(1d, a)
// test
test \"t\"
  // step
  app opens
";
    let file = clean(source);
    let [Declaration::Shape(shape), Declaration::Send(answered), Declaration::Send(send), Declaration::Function(function), Declaration::Component(root)] =
        file.declarations.as_slice()
    else {
        panic!("{:?}", file.declarations)
    };
    assert_eq!(texts(&shape.comments), [" shape"]);
    assert_eq!(texts(&shape.fields[0].comments), [" field"]);
    assert_eq!(texts(&answered.comments), [" answered send"]);
    assert_eq!(texts(&send.comments), [" send"]);
    assert_eq!(texts(&function.comments), [" fn"]);
    let [Member::Props { fields, comments: props, .. }, Member::State(state), Member::Action(action), Member::View { nodes, comments: view, .. }, Member::Hearing(hearing), Member::Task(task)] =
        root.members.as_slice()
    else {
        panic!("{:?}", root.members)
    };
    let [test] = file.tests.as_slice() else { panic!("{:?}", file.tests) };
    assert_eq!(texts(props), [" props"]);
    assert_eq!(texts(&fields[0].comments), [" a prop"]);
    assert_eq!(texts(&state.comments), [" state", " the value beneath, on the state"]);
    let primer_compile::syntax::ExprKind::Match { cases, .. } = &state.value.kind else { panic!() };
    assert_eq!(texts(&cases[0].comments), [" a case"]);
    assert!(cases[1].comments.is_empty());
    assert_eq!(texts(&action.comments), [" action"]);
    let [Step::Assign { comments: assign, .. }, Step::If { comments: branch, then, otherwise: Some(otherwise), .. }] = action.steps.as_slice() else {
        panic!()
    };
    assert_eq!(texts(assign), [" assign"]);
    assert_eq!(texts(branch), [" if"]);
    let [Step::Call { comments: call, .. }] = then.as_slice() else { panic!() };
    assert_eq!(texts(call), [" call"]);
    assert_eq!(texts(&otherwise.comments), [" else"]);
    assert_eq!(texts(view), [" view"]);
    let [Node::Element(column)] = nodes.as_slice() else { panic!() };
    assert_eq!(texts(&column.comments), [" element", " attribute line, on the element"]);
    let [Node::If { comments: node_if, .. }] = column.children.as_slice() else { panic!() };
    assert_eq!(texts(node_if), [" if node"]);
    let [table] = file.tables.as_slice() else { panic!("{:?}", file.tables) };
    assert_eq!(texts(&table.comments), [" routes"]);
    assert_eq!(texts(&table.rows[0].comments), [" row"]);
    assert_eq!(texts(&hearing.comments), [" on", " the line beneath, on the `on` line"]);
    assert_eq!(texts(&task.comments), [" task", " schedule line, on the task"]);
    assert_eq!(texts(&test.comments), [" test"]);
    assert_eq!(texts(&test.steps[0].comments), [" step"]);
}

/// A comment among the lines a bracket carries on is kept on the line,
/// and every place after it is where it was written.
#[test]
fn a_comment_inside_brackets_is_kept_on_the_line_and_moves_nothing() {
    let source = "\
component Root
  action a
    go(
      // which route
      x
    // the last one
    )
  state s = 1
";
    let file = clean(source);
    let [Member::Action(action), Member::State(state)] = members(&file) else { panic!() };
    let [Step::Call { call, comments, span: line }] = action.steps.as_slice() else { panic!() };
    assert_eq!(tree(call), "(call go x)");
    assert_eq!(texts(comments), [" which route", " the last one"]);
    assert_eq!(comments[0].span, span(4, 7, 4, 21));
    assert_eq!(*line, span(3, 5, 7, 6));
    assert_eq!(state.span, span(8, 3, 8, 14));
}

/// A comment between the lines a bracket carries on is taken out before
/// its indentation is looked at: one less indented than the line that
/// opened the bracket, or deeper than any line, ends nothing.
#[test]
fn a_comment_at_any_indentation_inside_brackets_ends_nothing() {
    let source = "\
component Root
  state s = [
    1,
// at the margin
    2,
                    // deep
    3
  // at the opening line
  ]
  state t = 1
";
    let file = clean(source);
    let [Member::State(s), Member::State(t)] = members(&file) else { panic!() };
    assert_eq!(tree(&s.value), "[1 2 3]");
    assert_eq!(texts(&s.comments), [" at the margin", " deep", " at the opening line"]);
    assert_eq!(s.comments[0].span, span(4, 1, 4, 17));
    assert_eq!(s.span, span(2, 3, 9, 4));
    assert_eq!(t.span, span(10, 3, 10, 14));
}

/// Comments after the last line a bracket carries on, at any indentation,
/// go with the next line of code, or after the last.
#[test]
fn a_comment_after_a_bracket_closes_goes_with_what_follows() {
    let file = clean("component Root\n  state s = [\n    1\n  ]\n// next\n  state t = 1\n// last\n");
    let [Member::State(s), Member::State(t)] = members(&file) else { panic!() };
    assert!(s.comments.is_empty(), "{:?}", s.comments);
    assert_eq!(texts(&t.comments), [" next"]);
    assert_eq!(texts(&file.comments_after), [" last"]);
}

/// A comment's own indentation counts toward no limit: one far deeper than
/// the deepest a line may be is refused nowhere.
#[test]
fn a_comment_deeper_than_any_line_may_be_is_not_refused() {
    let deep = " ".repeat(2 * primer_compile::limits::MAX_LEVELS + 10);
    let file = clean(&format!("{deep}// first\ncomponent Root\n{deep}// deep\n  state s = 1\n{deep}// last\n"));
    let [Member::State(s)] = members(&file) else { panic!() };
    assert_eq!(texts(&s.comments), [" deep"]);
    assert_eq!(texts(&file.comments_after), [" last"]);
}

#[test]
fn slashes_inside_quotes_are_text() {
    let file = clean("component Root\n  state s = \"a // b\"\n  state t = `c // ${\"d // e\"}`\n");
    let [Member::State(s), Member::State(t)] = members(&file) else { panic!() };
    assert_eq!(tree(&s.value), "\"a // b\"");
    assert_eq!(tree(&t.value), "(template \"c // \" \"d // e\")");
    assert!(s.comments.is_empty() && t.comments.is_empty());
}

/// Where each refusal of `source` is, with its id.
fn refused(source: &str) -> Vec<(&'static str, Span)> {
    read_placed(source).refusals.into_iter().map(|refusal| (refusal.id, refusal.at)).collect()
}

#[test]
fn a_comment_after_code_is_refused_where_it_starts() {
    assert_eq!(refused("component Root\n  state s = 1 // one\n"), [(COMMENT_AFTER_CODE, span(2, 15, 2, 21))]);
    assert_eq!(refused("component Root\n  state s = `${a //b}`\n"), [(COMMENT_AFTER_CODE, span(2, 18, 2, 21))]);
    let parsed = read("component Root\n  state s = 1 // one\n");
    assert!(parsed.refusals[0].message.contains("//"), "{}", parsed.refusals[0].message);
}

#[test]
fn a_comment_written_with_dashes_names_slashes() {
    let parsed = read_placed("-- old\ncomponent Root\n    -- deeper\n  state s = 1\n");
    let found: Vec<(&str, Span)> = parsed.refusals.iter().map(|refusal| (refusal.id, refusal.at)).collect();
    assert_eq!(found, [(COMMENT_DASHES, span(1, 1, 1, 7)), (COMMENT_DASHES, span(3, 5, 3, 14))]);
    assert!(parsed.refusals.iter().all(|refusal| refusal.message.contains("`//`")), "{:?}", parsed.refusals);
    // What is below it is read as if it were written right.
    let [Member::State(state)] = members(&parsed.file) else { panic!() };
    assert_eq!(state.comments[0].text, " deeper");
}

/// Two dashes together anywhere in code are refused over the run of them,
/// and the message names `//` and how a minus of a negative is written.
#[test]
fn two_dashes_together_in_code_are_refused_where_they_start() {
    assert_eq!(refused("derive x = 1 -- 1\n"), [(COMMENT_DASHES, span(1, 14, 1, 16))]);
    assert_eq!(refused("derive x = 1--1\n"), [(COMMENT_DASHES, span(1, 13, 1, 15))]);
    assert_eq!(refused("derive x = a---b\n"), [(COMMENT_DASHES, span(1, 13, 1, 16))]);
    assert_eq!(refused("derive x = a ---b\n"), [(COMMENT_DASHES, span(1, 14, 1, 17))]);
    assert_eq!(refused("derive x = a -->b\n"), [(COMMENT_DASHES, span(1, 14, 1, 16))]);
    assert_eq!(refused("derive x = `${a -- b}`\n"), [(COMMENT_DASHES, span(1, 17, 1, 19))]);
    // On a line a bracket carries on over.
    assert_eq!(refused("derive x = max(\n  1,\n  2 -- one\n)\n"), [(COMMENT_DASHES, span(3, 5, 3, 7))]);
    let parsed = read("component Root\n  action a\n    go(home) -- opens home\n");
    let message = &parsed.refusals[0].message;
    assert!(message.contains("`//`") && message.contains("`a - -b`"), "{message}");
}

/// A minus of a negative is written with something between the dashes,
/// and two dashes in quoted text, a template's fixed text or a comment
/// line are text.
#[test]
fn a_minus_of_a_negative_and_dashes_in_text_are_read() {
    for (value, read_as) in [("a - -b", "(- a (- b))"), ("a - (-b)", "(- a (- b))"), ("-(-b)", "(- (- b))"), ("- -b", "(- (- b))")] {
        let file = clean(&format!("derive x = {value}\n"));
        let Some(Declaration::Derive(derive)) = file.declarations.first() else { panic!() };
        assert_eq!(tree(&derive.value), read_as, "{value}");
    }
    let file = clean("component Root\n  // a -- b, a--b\n  state s = \"a -- b\"\n  state t = `c -- ${\"d -- e\"} --`\n");
    let [Member::State(s), Member::State(t)] = members(&file) else { panic!() };
    assert_eq!(tree(&s.value), "\"a -- b\"");
    assert_eq!(tree(&t.value), "(template \"c -- \" \"d -- e\" \" --\")");
    assert_eq!(texts(&s.comments), [" a -- b, a--b"]);
}

/// The fixtures with a comment above every line, and one after the last,
/// read clean, and keep each comment once. That they compile to the same
/// plan is shown where the plan is compared (`nux-machine-harness`).
#[test]
fn comments_change_nothing_read() {
    for fixture in [
        include_str!("../fixtures/stillwater/main.pr"),
        include_str!("../fixtures/stillwater/paywall.pr"),
        include_str!("../fixtures/stillwater/plan-card.pr"),
        include_str!("../fixtures/stillwater/screens.pr"),
        include_str!("../fixtures/stillwater/done.pr"),
        include_str!("../fixtures/stillwater/main.test.pr"),
    ] {
        let plain = read(fixture);
        let commented = read(&common::commented(fixture));
        assert_eq!(commented.refusals, Vec::new());
        assert_eq!(plain.file.declarations.len(), commented.file.declarations.len());
        let lines = fixture.lines().filter(|line| !line.trim().is_empty()).count();
        // A fixture's own comments are kept too, beside the ones added.
        let own = fixture.lines().filter(|line| line.trim_start().starts_with("//")).count();
        let kept = format!("{:?}", commented.file).matches("Comment {").count();
        assert_eq!(kept, lines + own + 1, "every comment is kept once");
        assert_eq!(texts(&commented.file.comments_after), [" after the last line"]);
    }
}

#[test]
fn reader_ids_are_the_comment_ids_or_the_readers() {
    for source in ["a // b\n", "-- a\n", "component A\n  state s = )\n"] {
        for refusal in read(source).refusals {
            assert!(refusals::reader_gives(refusal.id), "{refusal:?}");
        }
    }
}
