//! Chosen lines and the trees they read into, with where each part is.

mod common;

use common::{argument_tree, clean, component, expr, members, span, tree, type_tree};
use primer_compile::syntax::{
    CaseMark, Chooser, Declaration, Does, Duration, Element, ExprKind, File, Limit, Member, Node, Pattern, Side, SideAt, Span, Step, TimeOfDay, Runs, TypeKind, Unit,
};

// Expressions. `derive x = ` puts a value's first character at column 12.

#[test]
fn an_index_reads_into_its_value_and_position() {
    let value = expr("listing[plan]");
    assert_eq!(tree(&value), "(index listing plan)");
    assert_eq!(value.span, span(1, 12, 1, 25));
    let nested = expr("paid[annual] or paid[monthly]");
    assert_eq!(tree(&nested), "(or (index paid annual) (index paid monthly))");
}

#[test]
fn a_bracket_after_a_space_is_a_list_not_an_index() {
    assert_eq!(tree(&expr("[listing[annual], listing[monthly]]")), "[(index listing annual) (index listing monthly)]");
    assert!(common::read_placed("derive x = a [b]").refusals.iter().any(|refused| refused.at == span(1, 14, 1, 15)));
}

#[test]
fn an_index_binds_tighter_than_a_field_after_it_and_any_operator() {
    assert_eq!(tree(&expr("plans[0]?.price ?? \"\"")), "(?? (?. (index plans 0) price) \"\")");
    assert_eq!(tree(&expr("-a[1].b")), "(- (. (index a 1) b))");
}

#[test]
fn a_time_of_day_is_one_value() {
    let value = expr("18:00");
    assert_eq!(tree(&value), "18:00");
    assert_eq!(value.span, span(1, 12, 1, 17));
    assert_eq!(tree(&expr("09:05")), "09:05");
}

#[test]
fn a_length_of_time_takes_each_unit() {
    assert_eq!(tree(&expr("[14d, 6h, 30m, 90s, 250ms]")), "[14d 6h 30m 90s 250ms]");
}

/// A number with `rem` straight after it is one value: alone, after `-`
/// and inside `calc()`. In quoted text it stays text, read where a length
/// goes.
#[test]
fn a_length_in_rem_is_one_value() {
    let value = expr("0.94rem");
    assert_eq!(tree(&value), "0.94rem");
    assert_eq!(value.span, span(1, 12, 1, 19));
    assert_eq!(tree(&expr("-1rem")), "(- 1rem)");
    assert_eq!(tree(&expr("calc(2rem + 12)")), "(call calc (+ 2rem 12))");
    assert_eq!(tree(&expr("calc(env(safe-area-inset-top) + 1.41rem)")), "(call calc (+ (call env safe-area-inset-top) 1.41rem))");
    assert_eq!(tree(&expr("\"0 1.18rem\"")), "\"0 1.18rem\"");
}

#[test]
fn otherwise_is_the_loosest_operator() {
    assert_eq!(tree(&expr("a or b ?? c and d")), "(?? (or a b) (and c d))");
    assert_eq!(tree(&expr("a ?? b ?? c")), "(?? a (?? b c))");
    assert_eq!(tree(&expr("not (device.onLine ?? false)")), "(not (?? (. device onLine) false))");
}

/// `c ? a : b` is the loosest form, looser than `??` (which requires explicit
/// parentheses when mixed directly with `? :`), and the values on each side
/// of `:` are whole values, so a choice after `:` chooses again and one
/// between `?` and `:` is read whole.
#[test]
fn a_choice_is_looser_than_otherwise_and_nests_to_the_right() {
    let value = expr("(a ?? b) ? c : d");
    assert_eq!(tree(&value), "(if (?? a b) c d)");
    assert_eq!(value.span, span(1, 12, 1, 28));
    assert!(common::read_placed("component Root\n  derive x = a ?? b ? c : d\n").refusals.iter().any(|r| r.id == "syntax.expected"));
    assert!(common::read_placed("component Root\n  derive x = c ? a : b ?? d\n").refusals.iter().any(|r| r.id == "syntax.expected"));
    assert_eq!(tree(&expr("c ? a : (b ?? d)")), "(if c a (?? b d))");
    assert_eq!(tree(&expr("a ? b : c ? d : e")), "(if a b (if c d e))");
    assert_eq!(tree(&expr("a ? b ? c : d : e")), "(if a (if b c d) e)");
    assert_eq!(tree(&expr("a or b ? n + 1 : n * 2")), "(if (or a b) (+ n 1) (* n 2))");
    assert_eq!(tree(&expr("(a ? b : c) ? d : e")), "(if (if a b c) d e)");
}

/// An option is `option<T>`, read by the type; a `?` in the value after
/// `=` chooses. A `?` after a type is refused by the reader, with the
/// edit that writes the type as an option around it.
#[test]
fn an_option_is_read_by_the_type_and_a_question_mark_in_a_value_chooses() {
    let file = clean("component Root\n  state picked: option<enum<\"annual\", \"monthly\">> = none\n  derive shown = picked == none ? 1 : 2\n");
    let [Member::State(picked), Member::Derive(shown)] = members(&file) else { panic!("{:?}", members(&file)) };
    assert_eq!(picked.is.as_ref().map(type_tree).as_deref(), Some("option<enum<\"annual\", \"monthly\">>"));
    assert_eq!(tree(&picked.value), "none");
    assert_eq!(tree(&shown.value), "(if (== picked none) 1 2)");
    let refused = common::read_placed("component Root\n  state picked: enum<\"annual\", \"monthly\">? = none\n").refusals;
    let [only] = refused.as_slice() else { panic!("{refused:#?}") };
    assert_eq!((only.id, only.at), ("option.question_mark", span(2, 17, 2, 43)));
    assert_eq!(only.message, "`enum<\"annual\", \"monthly\">?` is no type: an `enum<\"annual\", \"monthly\">` that may be missing is `option<enum<\"annual\", \"monthly\">>`");
    assert_eq!(only.write.as_ref().map(|edit| edit.text.as_str()), Some("option<enum<\"annual\", \"monthly\">>"));
}

/// The marks are read longest first, so `?.` straight after a value is a
/// field read, never `?` and a number: `c ?.5 : 1` is refused at the `5`,
/// where a field's name goes. A number is written with a digit first.
#[test]
fn a_question_mark_and_a_dot_read_as_a_field_read() {
    let parsed = common::read_placed("derive x = c ?.5 : 1");
    let first = parsed.refusals.first().expect("a refusal");
    assert_eq!((first.id, first.at), ("syntax.expected", span(1, 16, 1, 17)), "{:#?}", parsed.refusals);
    assert_eq!(tree(&expr("c ? 0.5 : 1")), "(if c 0.5 1)");
}

#[test]
fn the_start_condition_of_stillwater_reads_with_not_looser_than_a_comparison() {
    let value = expr("who.plan == \"free\" and not pro");
    assert_eq!(tree(&value), "(and (== (. who plan) \"free\") (not pro))");
    assert_eq!(value.span, span(1, 12, 1, 42));
}

#[test]
fn a_call_whose_arguments_run_over_several_lines() {
    let source = "\
component Root
  derive listing = price_of(Plan,
    annual  = codes(ios=\"a.yearly\", android=\"pro:yearly\"),
    monthly = codes(ios=\"a.monthly\"))
  state plan = annual
";
    let file = clean(source);
    let [Member::Derive(derive), Member::State(state)] = members(&file) else { panic!("{:?}", members(&file)) };
    assert_eq!(
        tree(&derive.value),
        "(call price_of Plan annual=(call codes ios=\"a.yearly\" android=\"pro:yearly\") monthly=(call codes ios=\"a.monthly\"))"
    );
    assert_eq!(derive.value.span, span(2, 20, 4, 38));
    assert_eq!(derive.span, span(2, 3, 4, 38));
    let ExprKind::Call { arguments, .. } = &derive.value.kind else { panic!() };
    assert_eq!(arguments[1].span, span(3, 5, 3, 58));
    assert_eq!(arguments[2].name.as_ref().map(|name| name.span), Some(span(4, 5, 4, 12)));
    // The line after the call is read on its own.
    assert_eq!(state.span, span(5, 3, 5, 22));
}

#[test]
fn a_match_on_the_line_beneath_a_derive() {
    let source = "\
component Root
  derive headline_text =
    match headline
      calm -> \"Ten quiet minutes\"
      sleep -> \"Fall asleep\"
";
    let file = clean(source);
    let [Member::Derive(derive)] = members(&file) else { panic!() };
    assert_eq!(tree(&derive.value), "(match headline [calm \"Ten quiet minutes\"] [sleep \"Fall asleep\"])");
    assert_eq!(derive.value.span, span(3, 5, 5, 29));
    assert_eq!(derive.span, span(2, 3, 5, 29));
}

#[test]
fn a_call_with_named_arguments_and_a_choice() {
    assert_eq!(
        tree(&expr("price(listing[plan], shown=pick(done, replace), note=mark_failed)")),
        "(call price (index listing plan) shown=(call pick done replace) note=mark_failed)"
    );
    assert_eq!(tree(&expr("a ? \"x\" : \"y\"")), "(if a \"x\" \"y\")");
    assert_eq!(tree(&expr("pending(bought)")), "(call pending bought)");
}

// Files and library declarations.

#[test]
fn a_use_brings_in_names_from_a_path() {
    let file = clean("use product, purchase from \"nux/store\"\n");
    let [declared] = file.uses.as_slice() else { panic!() };
    let names: Vec<&str> = declared.names.iter().map(|name| name.name.text.as_str()).collect();
    assert_eq!(names, ["product", "purchase"]);
    assert_eq!(declared.names[1].name.span, span(1, 14, 1, 22));
    assert_eq!(declared.from.text, "nux/store");
    assert_eq!(declared.from.span, span(1, 28, 1, 39));
    assert_eq!(declared.span, span(1, 1, 1, 39));
}

#[test]
fn a_shape_and_its_fields() {
    let file = clean("shape StoreIds\n  ios: option<string>\n  android: option<string>\n");
    let [Declaration::Shape(shape)] = file.declarations.as_slice() else { panic!() };
    assert_eq!(shape.name.text, "StoreIds");
    assert_eq!(shape.span, span(1, 1, 3, 26));
    assert_eq!(shape.fields[1].name.text, "android");
    assert_eq!(type_tree(&shape.fields[1].is), "option<string>");
    assert_eq!(shape.fields[1].span, span(3, 3, 3, 26));
}

#[test]
fn a_resource_has_its_side_first_then_its_name_and_type() {
    let file = clean("resource server flags: map(Plan, option<boolean>)\n");
    let [Declaration::Resource(resource)] = file.declarations.as_slice() else { panic!() };
    assert_eq!(resource.place, Some(SideAt { side: Side::Server, span: span(1, 10, 1, 16) }));
    assert_eq!(resource.name.text, "flags");
    assert_eq!(type_tree(&resource.is), "map(Plan, option<boolean>)");
    assert_eq!(resource.is.span, span(1, 24, 1, 50));
}

/// A line with no side is read whole, for the checker to refuse by name.
#[test]
fn a_resource_with_no_side_is_read() {
    let file = clean("resource level: number\n");
    let [Declaration::Resource(resource)] = file.declarations.as_slice() else { panic!() };
    assert_eq!((resource.place, resource.name.text.as_str()), (None, "level"));
    // A resource named as a side is still a name when no name follows it.
    let file = clean("resource client: number\n");
    let [Declaration::Resource(resource)] = file.declarations.as_slice() else { panic!() };
    assert_eq!((resource.place, resource.name.text.as_str()), (None, "client"));
}

#[test]
fn a_send_with_its_place_and_its_answer_type() {
    let file = clean("send server check_code(code: string): Checked\n");
    let [Declaration::Send(declared)] = file.declarations.as_slice() else { panic!() };
    assert_eq!(declared.name.text, "check_code");
    assert_eq!(declared.parameters.len(), 1);
    assert_eq!(declared.place, Some(SideAt { side: Side::Server, span: span(1, 6, 1, 12) }));
    let answer = declared.answer.as_ref().expect("an answer type");
    assert_eq!(type_tree(answer), "Checked");
    assert_eq!(answer.span, span(1, 39, 1, 46));
    assert_eq!(declared.span, span(1, 1, 1, 46));
}

#[test]
fn a_send_with_no_place_is_read_for_the_checker_to_refuse() {
    let file = clean("send b()\n");
    let [Declaration::Send(none)] = file.declarations.as_slice() else { panic!() };
    assert!(none.place.is_none());
    assert!(none.answer.is_none());
}

#[test]
fn a_send_and_an_optional_parameter_with_no_type() {
    let file = clean("send event(name: string, props?)\n");
    let [Declaration::Send(send)] = file.declarations.as_slice() else { panic!() };
    assert_eq!(send.name.text, "event");
    let [name, props] = send.parameters.as_slice() else { panic!() };
    assert!(!name.optional && name.is.is_some());
    assert!(props.optional && props.is.is_none());
    assert_eq!(props.name.text, "props");
    assert_eq!(props.span, span(1, 26, 1, 32));
}

#[test]
fn a_function_with_a_body_reads_its_signature_and_body() {
    let file = clean("fn double(plan: Plan, n: number): map(Plan, number) = n * 2\n");
    let [Declaration::Function(double)] = file.declarations.as_slice() else { panic!() };
    assert_eq!(double.name.text, "double");
    assert_eq!(type_tree(&double.returns), "map(Plan, number)");
    let [plan, n] = double.parameters.as_slice() else { panic!() };
    assert_eq!(plan.is.as_ref().map(type_tree).as_deref(), Some("Plan"));
    assert_eq!(n.is.as_ref().map(type_tree).as_deref(), Some("number"));
    assert_eq!(tree(&double.body), "(* n 2)");
}

/// A `fn` with nothing after its signature, and one with words after it
/// that are not `=`, are each refused once, at the `fn`, and the line
/// beneath still reads.
#[test]
fn a_function_with_no_body_is_refused_at_its_fn() {
    for line in ["fn price(code: string): number", "fn price(code: string): number  from server", "fn price(code: string): number then"] {
        let source = format!("{line}\nfn double(n: number): number = n * 2\n");
        assert_eq!(refused_at(&source, "fn.no_body"), [(1, 1, 1, 3)], "{line}");
        let read = common::read_placed(&source);
        assert!(matches!(read.file.declarations.as_slice(), [Declaration::Function(double)] if double.name.text == "double"), "{line}");
    }
}

/// The fix is built from the function's own name, parameters and answer
/// type: a source read in the root when it takes parameters, the handed-in
/// resource when it takes none.
#[test]
fn a_function_with_no_body_is_fixed_from_its_own_signature() {
    let fix = |source: &str| common::read_placed(source).refusals.into_iter().map(|refused| refused.fix.as_str().to_string()).collect::<Vec<_>>();
    assert_eq!(
        fix("fn price(code: string): number  from server\n"),
        ["Give it a body, `fn price(code: string): number = …`, or write `source price(code: string): number  needs server` (`needs client` when the app answers it) and read it in the root: `resource price_now = price(code=…)`."]
    );
    assert_eq!(
        fix("fn when(): moment\n"),
        ["Give it a body, `fn when(): moment = …`, or write `resource when: moment  needs server` (`needs client` when the app answers it) and read `when` in place of `when()`."]
    );
}

#[test]
fn a_derive_at_the_top_of_a_file_is_a_fact() {
    let file = clean("derive power_user = sessions(\"app\", within=7d) >= 5\n");
    let [Declaration::Derive(derive)] = file.declarations.as_slice() else { panic!() };
    assert_eq!(derive.name.text, "power_user");
    assert_eq!(tree(&derive.value), "(>= (call sessions \"app\" within=7d) 5)");
}

// In a component.

#[test]
fn enum_props_and_state() {
    let source = "\
component Root
  props
    select: action(enum<\"annual\", \"monthly\", \"annual_offer\">)
    plans: Product[]
  state plan = \"annual\"
  state picked: option<enum<\"annual\", \"monthly\", \"annual_offer\">> = none
";
    let file = clean(source);
    let [Member::Props { fields, span: props, .. }, Member::State(state), Member::State(picked)] = members(&file) else {
        panic!("{:?}", members(&file))
    };
    let TypeKind::Action(Some(plan)) = &fields[0].is.kind else { panic!("{:?}", fields[0].is) };
    let TypeKind::Enum(plan) = &plan.kind else { panic!("{plan:?}") };
    assert_eq!(plan.iter().map(|value| value.text.as_str()).collect::<Vec<_>>(), ["annual", "monthly", "annual_offer"]);
    assert_eq!(plan[2].span, span(3, 46, 3, 60));
    assert_eq!(type_tree(&fields[0].is), "action(enum<\"annual\", \"monthly\", \"annual_offer\">)");
    assert_eq!(type_tree(&fields[1].is), "Product[]");
    assert_eq!(*props, span(2, 3, 4, 21));
    assert_eq!(state.name.text, "plan");
    assert_eq!(tree(&state.value), "\"annual\"");
    assert_eq!(picked.is.as_ref().map(type_tree).as_deref(), Some("option<enum<\"annual\", \"monthly\", \"annual_offer\">>"));
}

#[test]
fn an_action_with_assignment_if_else_calls_and_bare_names() {
    let source = "\
component Root
  action start(picked: Plan)
    plan = picked
    if paid[annual] or paid[monthly]
      note(thanks)
    else
      exposed(\"headline\")
      note(paywall, replace)
    track(\"offer_declined\")
    exit
    finish
";
    let file = clean(source);
    let [Member::Action(action)] = members(&file) else { panic!() };
    assert_eq!(action.name.text, "start");
    assert_eq!(action.receives[0].name.text, "picked");
    assert_eq!(action.span, span(2, 3, 11, 11));
    let [Step::Assign { name, value, span: assigned, .. }, Step::If { condition, then, otherwise: Some(otherwise), span: branch, .. }, Step::Call { call: track, .. }, Step::Call { call: exit, .. }, Step::Call { call: finish, span: finish_span, .. }] =
        action.steps.as_slice()
    else {
        panic!("{:?}", action.steps)
    };
    assert_eq!((name.text.as_str(), tree(value)), ("plan", "picked".to_string()));
    assert_eq!(*assigned, span(3, 5, 3, 18));
    assert_eq!(tree(condition), "(or (index paid annual) (index paid monthly))");
    assert_eq!(*branch, span(4, 5, 5, 19));
    let [Step::Call { call, .. }] = then.as_slice() else { panic!() };
    assert_eq!(tree(call), "(call note thanks)");
    assert_eq!(otherwise.span, span(6, 5, 8, 29));
    let calls: Vec<String> = otherwise
        .steps
        .iter()
        .map(|step| match step {
            Step::Call { call, .. } => tree(call),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(calls, ["(call exposed \"headline\")", "(call note paywall replace)"]);
    assert_eq!(tree(track), "(call track \"offer_declined\")");
    assert_eq!((tree(exit), tree(finish)), ("exit".to_string(), "finish".to_string()));
    assert_eq!(*finish_span, span(11, 5, 11, 11));
}

#[test]
fn a_send_into_a_mutation_and_a_let_are_lines() {
    let file = clean("component Root\n  action buy\n    let chosen = listing[plan]\n    send bought = purchase(chosen)\n");
    let [Member::Action(action)] = members(&file) else { panic!() };
    let [Step::Let { name: local, value, .. }, Step::Send { span: line, mutation, call, .. }] = action.steps.as_slice() else { panic!() };
    assert_eq!((local.text.as_str(), tree(value)), ("chosen", "(index listing plan)".to_string()));
    assert_eq!(mutation.text, "bought");
    let ExprKind::Call { name, arguments } = &call.kind else { panic!() };
    assert_eq!(name.text, "purchase");
    assert_eq!(arguments.iter().map(argument_tree).collect::<Vec<_>>(), ["chosen"]);
    assert_eq!(*line, span(4, 5, 4, 35));
}

/// A `match` as a line of an action: a case alone on its line with its
/// lines beneath it, and a case with one line after `->`, each where its
/// pattern is written, with the comment above it kept on it.
#[test]
fn a_match_of_lines_reads_both_spellings_of_a_case() {
    let source = "\
component Root
  action next
    match picked
      // Nothing picked yet.
      none
        tries = tries + 1
        close
      else -> select(picked)
";
    let file = clean(source);
    let [Member::Action(action)] = members(&file) else { panic!() };
    let [Step::Match { value, cases, broken: false, span: whole, .. }] = action.steps.as_slice() else { panic!("{:?}", action.steps) };
    assert_eq!(tree(value), "picked");
    assert_eq!(*whole, span(3, 5, 8, 29));
    let [first, second] = cases.as_slice() else { panic!("{cases:?}") };
    assert_eq!((&first.pattern, first.at), (&Pattern::None, span(5, 7, 5, 11)));
    assert_eq!(first.comments.iter().map(|comment| comment.text.as_str()).collect::<Vec<_>>(), [" Nothing picked yet."]);
    let [Step::Assign { name, .. }, Step::Call { call, .. }] = first.steps.as_slice() else { panic!("{:?}", first.steps) };
    assert_eq!((name.text.as_str(), tree(call)), ("tries", "close".to_string()));
    assert_eq!((&second.pattern, second.at), (&Pattern::Else, span(8, 7, 8, 11)));
    let [Step::Call { call, span: line, .. }] = second.steps.as_slice() else { panic!("{:?}", second.steps) };
    assert_eq!(tree(call), "(call select picked)");
    assert_eq!(*line, span(8, 15, 8, 29));
}

/// A case of lines written alone with nothing beneath it is refused at its
/// pattern, and the cases kept leave the `match` marked broken. After
/// `->`, a `let`, a block `if` and a `match` are refused: a case written
/// there runs one line whole on its own.
#[test]
fn a_case_of_lines_runs_something_on_its_line_or_beneath_it() {
    let empty = "component Root\n  action toggle\n    match lit\n      true -> lit = false\n      false\n";
    assert_eq!(refused_at(empty, "syntax.nothing_beneath"), [(5, 7, 5, 12)]);
    let parsed = common::read_placed(empty);
    let [Declaration::Component(component)] = parsed.file.declarations.as_slice() else { panic!() };
    let [Member::Action(action)] = component.members.as_slice() else { panic!() };
    assert!(matches!(action.steps.as_slice(), [Step::Match { broken: true, cases, .. }] if cases.len() == 1), "{:?}", action.steps);
    for (line, at) in [("let x = 1", (4, 15, 4, 18)), ("if lit", (4, 15, 4, 17)), ("match lit", (4, 15, 4, 20))] {
        let source = format!("component Root\n  action toggle\n    match lit\n      true -> {line}\n      false -> lit = true\n");
        assert_eq!(refused_at(&source, "syntax.expected"), [at], "{line}");
    }
}

/// The last line of a send with an answer type is its answer when it is a
/// `match` whose cases each give a value on their own line, and a line of
/// its steps when a case holds lines beneath it.
#[test]
fn a_last_match_is_the_answer_only_when_each_case_gives_a_value() {
    let file = clean("send server price_of(plan: Plan): number\n  match plan\n    annual -> 59\n    monthly -> 9\n");
    let [Declaration::Send(send)] = file.declarations.as_slice() else { panic!() };
    let body = send.body.as_ref().expect("steps");
    assert!(body.steps.is_empty(), "{:?}", body.steps);
    assert!(matches!(body.answer.as_ref().map(|answer| &answer.kind), Some(ExprKind::Match { .. })), "{:?}", body.answer);
    let file = clean("send server note(plan: Plan): number\n  match plan\n    annual\n      post(\"yearly\")\n    monthly -> post(\"monthly\")\n");
    let [Declaration::Send(send)] = file.declarations.as_slice() else { panic!() };
    let body = send.body.as_ref().expect("steps");
    assert!(body.answer.is_none(), "{:?}", body.answer);
    assert!(matches!(body.steps.as_slice(), [Step::Match { cases, .. }] if cases.len() == 2), "{:?}", body.steps);
}

/// A `match` in a view, anywhere but straight beneath the stack's `for`:
/// a case with its element after `->`, read as a line of its own, and a
/// case alone on its line with its element beneath it, each with its
/// pattern as written; and the value matched as written.
#[test]
fn a_match_in_a_view_reads_both_spellings_of_a_case() {
    let source = "\
component Welcome
  view
    column
      match mood
        calm -> text \"Ten quiet minutes.\" id=\"calm\"
        busy
          row gap=8
            text \"A busy day?\" id=\"busy\"
";
    let file = clean(source);
    let [Member::View { nodes, .. }] = members(&file) else { panic!() };
    let [Node::Element(column)] = nodes.as_slice() else { panic!() };
    let [Node::Match { value, written, cases, broken: false, span: whole, .. }] = column.children.as_slice() else { panic!("{:?}", column.children) };
    assert_eq!((tree(value), written.as_str()), ("mood".to_string(), "mood"));
    assert_eq!(*whole, span(4, 7, 8, 41));
    let [calm, busy] = cases.as_slice() else { panic!("{cases:?}") };
    assert_eq!((&calm.pattern, calm.at, calm.written.as_str()), (&Pattern::Name("calm".to_string()), span(5, 9, 5, 13), "calm"));
    let [Node::Element(text)] = calm.nodes.as_slice() else { panic!("{:?}", calm.nodes) };
    assert_eq!((text.tag.text.as_str(), text.span), ("text", span(5, 17, 5, 52)));
    assert_eq!(text.content.as_ref().map(tree).as_deref(), Some("\"Ten quiet minutes.\""));
    assert_eq!((&busy.pattern, busy.at, busy.written.as_str()), (&Pattern::Name("busy".to_string()), span(6, 9, 6, 13), "busy"));
    let [Node::Element(row)] = busy.nodes.as_slice() else { panic!("{:?}", busy.nodes) };
    assert_eq!((row.tag.text.as_str(), row.children.len()), ("row", 1));
}

/// Beneath a `for` over the stack, each page is a line of its own, `if
/// e.name == "home"` with its component beneath it; a `match` there is
/// read as a `match` anywhere in a view is, which the checker refuses.
#[test]
fn a_page_of_the_stack_is_an_if_line_and_a_match_there_is_a_view_s() {
    let stack = "component Root\n  view\n    for e in stack(nav) key=e.id\n      if e.name == \"home\"\n        Home\n";
    let file = clean(stack);
    let [Member::View { nodes, .. }] = members(&file) else { panic!() };
    let [Node::For { body, .. }] = nodes.as_slice() else { panic!("{nodes:?}") };
    let [Node::If { condition, then, otherwise: None, .. }] = body.as_slice() else { panic!("{body:?}") };
    assert_eq!(tree(condition), "(== (. e name) \"home\")");
    assert!(matches!(then.as_slice(), [Node::Element(home)] if home.tag.text == "Home"), "{then:?}");
    let matched = "component Root\n  view\n    for e in stack(nav) key=e.id\n      match e.name\n        home -> Home\n";
    let file = clean(matched);
    let [Member::View { nodes, .. }] = members(&file) else { panic!() };
    let [Node::For { body, .. }] = nodes.as_slice() else { panic!("{nodes:?}") };
    let [Node::Match { cases, chooser, .. }] = body.as_slice() else { panic!("{body:?}") };
    assert_eq!(cases.len(), 1);
    assert_eq!((chooser.subject.as_str(), chooser.cases.iter().map(|case| case.pattern.as_str()).collect::<Vec<_>>()), ("e.name", vec!["home"]));
}

/// A case of a view's `match` written alone with nothing beneath it is
/// refused at its pattern, and the `match` is kept marked broken. After
/// `->`, an `if`, a `match` and a `for` are refused, since a case there
/// shows one element. A case that gives a value where the view takes an
/// element leaves the `match` with no cases, broken, and `view.match`
/// over that case held for a `match` on a value that may be `none`.
#[test]
fn a_case_in_a_view_shows_one_element_on_its_line_or_beneath_it() {
    let empty = "component Root\n  view\n    match lit\n      true -> text \"On\"\n      false\n";
    assert_eq!(refused_at(empty, "syntax.nothing_beneath"), [(5, 7, 5, 12)]);
    let parsed = common::read_placed(empty);
    let [Declaration::Component(component)] = parsed.file.declarations.as_slice() else { panic!() };
    let [Member::View { nodes, .. }] = component.members.as_slice() else { panic!() };
    assert!(matches!(nodes.as_slice(), [Node::Match { broken: true, cases, .. }] if cases.len() == 1), "{nodes:?}");
    for (line, at) in [("if lit", (4, 15, 4, 17)), ("match lit", (4, 15, 4, 20)), ("for x in xs key=x", (4, 15, 4, 18))] {
        let source = format!("component Root\n  view\n    match lit\n      true -> {line}\n      false -> text \"Off\"\n");
        assert_eq!(refused_at(&source, "syntax.expected"), [at], "{line}");
    }
    let value = "component Root\n  view\n    match picked\n      none -> \"Off\"\n      else -> text \"On\"\n";
    assert_eq!(held(value).into_iter().map(|(id, at, ..)| (id, at)).collect::<Vec<_>>(), [("view.match", span(4, 7, 4, 20))]);
    let file = clean(value);
    let [Member::View { nodes, .. }] = members(&file) else { panic!() };
    assert!(matches!(nodes.as_slice(), [Node::Match { broken: true, cases, chooser, .. }] if cases.is_empty() && chooser.cases.len() == 2), "{nodes:?}");
}

/// What the reader read past in the first `match` of `source`'s
/// component, held for a `match` on a value that may be `none`
/// ([`Chooser::held`]): each id, place, edit and fix. The reader refuses
/// nothing of it.
fn held(source: &str) -> Vec<(&'static str, Span, Option<String>, String)> {
    let file = clean(source);
    let chooser = first_chooser(&file).expect("a `match`");
    chooser.held.iter().map(|refused| (refused.id, refused.at, refused.write.as_ref().map(|edit| edit.text.clone()), refused.fix.as_str().to_string())).collect()
}

/// The first `match` of `file`'s component, as written: an action's line,
/// a `derive`'s value or a line of its view.
fn first_chooser(file: &File) -> Option<&Chooser> {
    component(file).members.iter().find_map(|member| match member {
        Member::Action(action) => action.steps.iter().find_map(|step| match step {
            Step::Match { chooser, .. } => Some(chooser.as_ref()),
            _ => None,
        }),
        Member::Derive(derive) => match &derive.value.kind {
            ExprKind::Match { chooser, .. } => Some(chooser.as_ref()),
            _ => None,
        },
        Member::View { nodes, .. } => nodes.iter().find_map(|node| match node {
            Node::Match { chooser, .. } => Some(chooser.as_ref()),
            _ => None,
        }),
        _ => None,
    })
}

/// A case of a `match` is read whichever way it is written, in a value,
/// in lines and in a view: starting with `case` or not, its pattern
/// joined to what follows by `=>`, `->` or `:`, or with its lines beneath
/// it. Each keeps how it was written: whether it starts with `case`, the
/// mark, and its head, from the line's start through the mark, so the
/// checker can refuse an old form on an option with the edit that writes
/// that head as it is now (`match.case_form`). A case whose pattern is a
/// name `case` does not start with `case`. The reader refuses and holds
/// none of them.
#[test]
fn a_case_is_read_whichever_way_it_is_written_and_keeps_how() {
    let cases = |source: &str| -> Vec<(bool, CaseMark, Span)> {
        let file = clean(source);
        let chooser = first_chooser(&file).expect("a `match`");
        assert!(chooser.held.is_empty(), "{source}: {:?}", chooser.held);
        chooser.cases.iter().map(|case| (case.word, case.mark, case.head)).collect()
    };
    let lines = "component A\n  action a\n    match picked\n      case none:\n        go\n      case some(p): stay\n";
    assert_eq!(cases(lines), [(true, CaseMark::Colon, span(4, 7, 4, 17)), (true, CaseMark::Colon, span(6, 7, 6, 20))]);
    let value = "component A\n  derive d =\n    match picked\n      case none => 1\n      else -> 2\n";
    assert_eq!(cases(value), [(true, CaseMark::Lambda, span(4, 7, 4, 19)), (false, CaseMark::Arrow, span(5, 7, 5, 14))]);
    let view = "component A\n  view\n    match picked\n      case none\n        text \"Off\"\n      none -> text \"On\"\n";
    assert_eq!(cases(view), [(true, CaseMark::None, span(4, 7, 4, 16)), (false, CaseMark::Arrow, span(6, 7, 6, 14))]);
    let beneath = "component A\n  action a\n    match picked\n      case some(p) =>\n        go\n      none\n        stay\n";
    assert_eq!(cases(beneath), [(true, CaseMark::Lambda, span(4, 7, 4, 22)), (false, CaseMark::None, span(6, 7, 6, 11))]);
    let named = "component A\n  action a\n    match level\n      case -> go\n      else -> stay\n";
    assert_eq!(cases(named), [(false, CaseMark::Arrow, span(4, 7, 4, 14)), (false, CaseMark::Arrow, span(5, 7, 5, 14))]);
}

#[test]
fn a_view_with_content_attributes_children_and_if_else() {
    let source = "\
component Card
  view
    column gap=8
      text headline id=\"title\"
      button id=\"buy\" busy=busy press=buy
        label=(busy ? \"Wait\" : \"Buy\")
        text \"Continue\"
      if failed
        text \"Try again\" id=\"error\"
      else
        spacer
";
    let file = clean(source);
    let [Member::View { nodes, span: view, .. }] = members(&file) else { panic!() };
    assert_eq!(*view, span(2, 3, 11, 15));
    let [Node::Element(column)] = nodes.as_slice() else { panic!() };
    assert_eq!(column.tag.text, "column");
    assert_eq!(column.attributes[0].name.text, "gap");
    let [Node::Element(title), Node::Element(button), Node::If { condition, then, otherwise: Some(otherwise), span: branch, .. }] =
        column.children.as_slice()
    else {
        panic!("{:?}", column.children)
    };
    assert_eq!(title.content.as_ref().map(tree).as_deref(), Some("headline"));
    assert_eq!(title.attributes[0].name.text, "id");
    assert_eq!(title.attributes[0].span, span(4, 21, 4, 31));
    assert_eq!(title.span, span(4, 7, 4, 31));
    let names: Vec<&str> = button.attributes.iter().map(|attribute| attribute.name.text.as_str()).collect();
    assert_eq!(names, ["id", "busy", "press", "label"]);
    assert_eq!(tree(&button.attributes[3].value), "(if busy \"Wait\" \"Buy\")");
    let [Node::Element(Element { tag, content: Some(content), .. })] = button.children.as_slice() else { panic!() };
    assert_eq!((tag.text.as_str(), tree(content)), ("text", "\"Continue\"".to_string()));
    assert_eq!(button.span, span(5, 7, 7, 24));
    assert_eq!(tree(condition), "failed");
    assert_eq!(*branch, span(8, 7, 9, 36));
    assert_eq!(then.len(), 1);
    assert_eq!(otherwise.span, span(10, 7, 11, 15));
    assert_eq!(otherwise.nodes.len(), 1);
}

#[test]
fn a_for_in_a_view_with_its_index_attribute_lines_and_body() {
    let source = "\
component Card
  view
    column
      for plan, index in plans key=plan.id
        gap=4
        PlanCard(name=plan.title, place=index)
      for name in [\"a\", \"b\"] key=name
        Badge(label=name)
";
    let file = clean(source);
    let [Member::View { nodes, .. }] = members(&file) else { panic!() };
    let [Node::Element(column)] = nodes.as_slice() else { panic!() };
    let [Node::For { span: first, item, index: Some(index), list, attributes, body, .. }, Node::For { item: name, index: None, list: written, attributes: keyed, body: row, .. }] =
        column.children.as_slice()
    else {
        panic!("{:?}", column.children)
    };
    assert_eq!(*first, span(4, 7, 6, 47));
    assert_eq!((item.text.as_str(), index.text.as_str()), ("plan", "index"));
    assert_eq!(item.span, span(4, 11, 4, 15));
    assert_eq!(tree(list), "plans");
    let names: Vec<&str> = attributes.iter().map(|attribute| attribute.name.text.as_str()).collect();
    assert_eq!(names, ["key", "gap"]);
    assert_eq!(tree(&attributes[0].value), "(. plan id)");
    let [Node::Element(used)] = body.as_slice() else { panic!("{body:?}") };
    assert_eq!(used.tag.text, "PlanCard");
    assert_eq!(name.text, "name");
    assert_eq!(tree(written), "[\"a\" \"b\"]");
    assert_eq!(keyed.len(), 1);
    assert_eq!(row.len(), 1);
}

#[test]
fn a_for_is_read_only_whole() {
    for source in [
        // No `in`.
        "component Card\n  view\n    column\n      for plan plans key=plan.id\n        Badge\n",
        // No list.
        "component Card\n  view\n    column\n      for plan in\n        Badge\n",
    ] {
        let parsed = common::read_placed(source);
        assert!(parsed.refusals.iter().any(|refused| refused.id == "syntax.expected" && refused.at.start.line == 4), "{source}: {:#?}", parsed.refusals);
    }
    // An `else` after a `for` follows no `if`.
    let source = "component Card\n  view\n    column\n      for name in names key=name\n        Badge(label=name)\n      else\n        Badge(label=\"none\")\n";
    let parsed = common::read_placed(source);
    assert!(parsed.refusals.iter().any(|refused| refused.id == "else.without_if" && refused.at.start.line == 6), "{:#?}", parsed.refusals);
}

/// A `routes` line with no name, at the top of a file or inside a
/// component, is refused with one message: the table takes the router's
/// name. Written with it, it is the table.
#[test]
fn a_routes_line_with_no_name_is_refused_wherever_it_is_written() {
    let message = "`routes` takes the router's name: `routes nav`, then a row for each route beneath it.";
    for (source, line) in [
        ("routes\n  home \"/home\"\n\ncomponent Root\n  state n = 1\n", 1),
        ("component Root\n  routes\n    home  Home sheet\n      title=\"x\"\n  state n = 1\n", 2),
    ] {
        let parsed = common::read_placed(source);
        let refused: Vec<_> = parsed.refusals.iter().filter(|refused| refused.message == message).collect();
        assert_eq!(refused.len(), 1, "{source}: {:#?}", parsed.refusals);
        assert_eq!((refused[0].id, refused[0].at.start.line), ("syntax.expected", line), "{source}");
    }
    let file = clean("routes nav\n  home \"/home\"\n\ncomponent Root\n  state n = 1\n");
    assert_eq!(file.tables.len(), 1);
}

/// An `on` line and the line beneath it: `once(…)` with no length, with
/// `per=`, and the action alone.
#[test]
fn an_on_line_and_the_line_beneath_it() {
    let source = "\
component Root
  on onboarding_completed
    once(start)
  on week_started
    once(start, per=7d)
  on opened
    start
";
    let file = clean(source);
    let [Member::Hearing(once), Member::Hearing(per), Member::Hearing(each)] = members(&file) else { panic!() };
    assert_eq!(once.span, span(2, 3, 3, 16));
    assert_eq!((once.event.text.as_str(), once.event.span), ("onboarding_completed", span(2, 6, 2, 26)));
    assert_eq!(once.limit, Limit::Once(span(3, 5, 3, 9)));
    assert_eq!(once.action.as_ref().map(tree).as_deref(), Some("start"));
    assert_eq!(per.event.text, "week_started");
    assert_eq!(per.limit, Limit::Per(Duration { span: span(5, 21, 5, 23), count: 7, unit: Unit::Days }));
    assert_eq!(per.action.as_ref().map(tree).as_deref(), Some("start"));
    assert_eq!(each.limit, Limit::None);
    assert_eq!(each.action.as_ref().map(tree).as_deref(), Some("start"));
}

#[test]
fn a_task_after_the_next_time_of_day() {
    let file = clean("component Root\n  task due  when offer_due\n    after(next 18:00, mark_ready)\n");
    let [Member::Task(task)] = members(&file) else { panic!() };
    assert_eq!(task.name.text, "due");
    assert_eq!(task.span, span(2, 3, 3, 34));
    assert_eq!(task.when.as_ref().map(tree).as_deref(), Some("offer_due"));
    assert!(task.key.is_none());
    let schedule = task.schedule.as_ref().expect("a schedule");
    assert_eq!(schedule.span, span(3, 5, 3, 34));
    assert_eq!(schedule.runs, Runs::AfterNext { span: span(3, 11, 3, 21), time: TimeOfDay { span: span(3, 16, 3, 21), hour: 18, minute: 0 } });
    assert_eq!(tree(&schedule.action), "mark_ready");
}

#[test]
fn a_task_after_a_length_with_a_key() {
    let file = clean("component Root\n  task settle  when name != asked  key=name\n    after(300ms, ask)\n");
    let [Member::Task(task)] = members(&file) else { panic!() };
    assert_eq!(task.when.as_ref().map(tree).as_deref(), Some("(!= name asked)"));
    assert_eq!(task.key.as_ref().map(tree).as_deref(), Some("name"));
    let schedule = task.schedule.as_ref().expect("a schedule");
    assert_eq!(schedule.runs, Runs::After(Duration { span: span(3, 11, 3, 16), count: 300, unit: Unit::Milliseconds }));
    assert_eq!(tree(&schedule.action), "ask");
}

#[test]
fn a_task_every_length_and_one_on_change() {
    let file = clean("component Root\n  task tick  when running\n    every(1h, check)\n  task show  when ready and here\n    change(show_offer)\n");
    let [Member::Task(tick), Member::Task(show)] = members(&file) else { panic!() };
    let runs = |task: &primer_compile::syntax::Task| task.schedule.as_ref().map(|schedule| schedule.runs);
    assert_eq!(runs(tick), Some(Runs::Every(Duration { span: span(3, 11, 3, 13), count: 1, unit: Unit::Hours })));
    assert_eq!(tick.schedule.as_ref().map(|schedule| tree(&schedule.action)).as_deref(), Some("check"));
    assert_eq!(show.when.as_ref().map(tree).as_deref(), Some("(and ready here)"));
    assert_eq!(runs(show), Some(Runs::Change));
    assert_eq!(show.schedule.as_ref().map(|schedule| tree(&schedule.action)).as_deref(), Some("show_offer"));
}

#[test]
fn each_step_of_a_test() {
    let source = "\
test \"she comes back\"
  given who.plan = \"free\"
  given paid[annual] = true
  clock to 09:00
  clock +2d
  event onboarding_completed
  tap \"close\"
  app closes
  app opens
  expect route none
  expect route offer
  expect owed show_offer
  expect held client
  expect ended
";
    let file = clean(source);
    let [test] = file.tests.as_slice() else { panic!() };
    assert_eq!(test.name.text, "she comes back");
    assert_eq!(test.span, span(1, 1, 14, 15));
    let steps: Vec<&Does> = test.steps.iter().map(|step| &step.does).collect();
    let [Does::Given { read, value }, Does::Given { read: paid, .. }, Does::ClockTo(nine), Does::ClockBy(two_days), Does::Heard { event, fields }, Does::Tap { target: tap, twice: false }, Does::AppCloses, Does::AppOpens, Does::ExpectRoute(None), Does::ExpectRoute(Some(offer)), Does::ExpectOwed(owed), Does::ExpectHeld(held), Does::ExpectEnded] =
        steps.as_slice()
    else {
        panic!("{steps:?}")
    };
    assert_eq!((tree(read), tree(value)), ("(. who plan)".to_string(), "\"free\"".to_string()));
    assert_eq!(tree(paid), "(index paid annual)");
    assert_eq!((nine.hour, nine.minute, nine.span), (9, 0, span(4, 12, 4, 17)));
    assert_eq!((two_days.count, two_days.unit, two_days.span), (2, Unit::Days, span(5, 10, 5, 12)));
    assert_eq!((event.text.as_str(), fields.len()), ("onboarding_completed", 0));
    assert_eq!(tap.id.text, "close");
    assert_eq!(offer.text, "offer");
    assert_eq!(owed.text, "show_offer");
    assert_eq!(held.side, Side::Client);
    assert_eq!(test.steps[11].span, span(13, 3, 13, 21));
}

#[test]
fn each_step_of_a_test_the_compiler_does_not_write_yet_is_read() {
    let source = "\
test \"two phones\"
  offline
  online
  purchase answers status=\"completed\"
  purchase fails \"offline\" reason=\"declined\" message=\"Try again.\"
  on tablet
  given headline = \"sleep\"
  expect called notify kind=\"reminder\"
  expect not called notify
  expect sent exposed name=\"headline\"
  expect not sent exposed
";
    let file = clean(source);
    let [test] = file.tests.as_slice() else { panic!() };
    let steps: Vec<&Does> = test.steps.iter().map(|step| &step.does).collect();
    let [Does::Offline, Does::Online, Does::Answers { send: answered, value: None, fields: answer }, Does::Fails { send: failing, code, fields }, Does::On(client), Does::Given { read, value }, Does::ExpectCalled { ext: queued, fields: queued_fields, .. }, Does::ExpectNotCalled(not_called), Does::ExpectSent { send, fields: sent_fields, paths: sent_paths }, Does::ExpectNotSent(not_sent)] =
        steps.as_slice()
    else {
        panic!("{steps:?}")
    };
    assert_eq!((answered.text.as_str(), answer.len(), tree(&answer[0].value)), ("purchase", 1, "\"completed\"".to_string()));
    assert_eq!((failing.text.as_str(), code.as_ref().map(|code| (code.name.text.as_str(), code.quoted))), ("purchase", Some(("offline", true))));
    let fields: Vec<&str> = fields.iter().map(|field| field.name.text.as_str()).collect();
    assert_eq!(fields, ["reason", "message"]);
    assert_eq!(client.text, "tablet");
    assert_eq!((tree(read), tree(value)), ("headline".to_string(), "\"sleep\"".to_string()));
    assert_eq!((queued.text.as_str(), queued_fields.len(), not_called.text.as_str()), ("notify", 1, "notify"));
    assert_eq!((send.text.as_str(), sent_fields.len()), ("exposed", 1));
    assert!(sent_paths.iter().all(Vec::is_empty), "a whole field names no field within it");
    assert_eq!(not_sent.text, "exposed");
}

#[test]
fn library_declarations_inside_a_component_are_read_for_the_checker_to_refuse() {
    let file = clean("component Root\n  resource client r: number\n  send server s(n: number)\n");
    let kinds: Vec<&str> = component(&file)
        .members
        .iter()
        .map(|member| match member {
            Member::Resource(_) => "resource",
            Member::Send(_) => "send",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["resource", "send"]);
}

#[test]
fn a_map_type_and_a_type_named_map_are_told_apart() {
    let file = clean("component Root\n  props\n    a: map(Plan, boolean)[]\n    b: map\n");
    let [Member::Props { fields, .. }] = members(&file) else { panic!() };
    assert_eq!(type_tree(&fields[0].is), "map(Plan, boolean)[]");
    assert_eq!(fields[0].is.span, span(3, 8, 3, 28));
    assert!(matches!(&fields[1].is.kind, TypeKind::Named(name) if name == "map"));
}

// Limits on names and paths, in bytes.

/// The refusals of `source`, each of the kind `id`, as the text each
/// covers, from line and column to line and column.
fn refused_at(source: &str, id: &str) -> Vec<(u32, u32, u32, u32)> {
    common::read_placed(source)
        .refusals
        .into_iter()
        .map(|refused| {
            assert_eq!(refused.id, id, "{refused:?}");
            let (start, end) = (refused.at.start, refused.at.end);
            (start.line, start.column, end.line, end.column)
        })
        .collect()
}

#[test]
fn a_name_is_at_most_its_limit_in_bytes() {
    use primer_compile::limits::MAX_NAME_BYTES;
    let longest = "a".repeat(MAX_NAME_BYTES);
    let id = "limit.name_bytes";
    // Read, declared, and with a hyphen in it: one name, counted whole.
    assert!(refused_at(&format!("derive x = {longest}\n"), id).is_empty());
    assert_eq!(refused_at(&format!("derive x = {longest}b\n"), id), [(1, 12, 1, 141)]);
    assert!(refused_at(&format!("component {longest}\n"), id).is_empty());
    assert_eq!(refused_at(&format!("component {longest}b\n"), id), [(1, 11, 1, 140)]);
    let joined = format!("{}-{}", "a".repeat(MAX_NAME_BYTES / 2), "b".repeat(MAX_NAME_BYTES / 2));
    assert_eq!(refused_at(&format!("derive x = {joined}\n"), id), [(1, 12, 1, 141)]);
    // A field, an argument and an enum's value are names too.
    assert_eq!(refused_at(&format!("derive x = a.{longest}b\n"), id), [(1, 14, 1, 143)]);
    assert_eq!(refused_at(&format!("derive x = f({longest}b=1)\n"), id), [(1, 14, 1, 143)]);
    assert_eq!(refused_at(&format!("component A\n  enum E a {longest}b\n"), id), [(2, 12, 2, 141)]);
    // Bytes, not characters: `é` is two bytes.
    let wide = "é".repeat(MAX_NAME_BYTES / 2);
    assert!(refused_at(&format!("derive x = {wide}\n"), id).is_empty());
    assert_eq!(refused_at(&format!("derive x = {wide}a\n"), id), [(1, 12, 1, 77)]);
}

#[test]
fn a_use_path_is_at_most_its_limit_in_bytes() {
    use primer_compile::limits::MAX_PATH_BYTES;
    let longest = "p".repeat(MAX_PATH_BYTES);
    let id = "limit.use_path_bytes";
    assert!(refused_at(&format!("use x from \"{longest}\"\n"), id).is_empty());
    assert_eq!(refused_at(&format!("use x from \"{longest}q\"\n"), id), [(1, 12, 1, 1039)]);
    let wide = "é".repeat(MAX_PATH_BYTES / 2);
    assert!(refused_at(&format!("use x from \"{wide}\"\n"), id).is_empty());
    assert_eq!(refused_at(&format!("use x from \"{wide}q\"\n"), id), [(1, 12, 1, 527)]);
}

/// A read may write its answer's type after its name, and a source may
/// leave its answer type out, with or without steps beneath it; a `let` in
/// steps may write a type too.
#[test]
fn a_read_writes_its_type_and_a_source_leaves_it_out() {
    let file = clean("source server assigned(name: string)\n");
    let [Declaration::Send(source)] = file.declarations.as_slice() else { panic!() };
    assert!(source.source);
    assert!(source.answer.is_none());

    let file = clean("component App\n  resource headline: Headline = assigned(name=\"headline\")\n  resource plain = assigned(name=\"plain\")\n");
    let [Member::Asked(stated), Member::Asked(plain)] = members(&file) else { panic!("{:?}", members(&file)) };
    assert_eq!(stated.name.text, "headline");
    let is = stated.is.as_ref().expect("the type written");
    assert_eq!(type_tree(is), "Headline");
    assert_eq!(is.span, span(2, 22, 2, 30));
    assert_eq!(tree(&stated.call), tree(&plain.call).replace("plain", "headline"));
    assert!(plain.is.is_none());

    let file = clean("source server find_contact(email: string)\n  let who: Contact = find_contact(email=email)\n  post(text=who.id)\n");
    let [Declaration::Send(source)] = file.declarations.as_slice() else { panic!() };
    assert!(source.answer.is_none());
    let body = source.body.as_ref().expect("steps");
    assert!(body.answer.is_none());
    let Some(Step::Let { name, is: Some(is), .. }) = body.steps.first() else { panic!("{:?}", body.steps) };
    assert_eq!(name.text, "who");
    assert_eq!(type_tree(is), "Contact");
}
