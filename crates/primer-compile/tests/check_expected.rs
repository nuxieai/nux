//! Where a value takes its type from, generated. Every form with parts
//! hands the type its place needs on to its parts, by one table
//! (`Checker::typed`). The leaves that take their type from their place
//! (quoted text that is a value of the enum its place wants, `none`, an
//! empty list) are written inside each form nested in each other, two
//! deep, in a place whose type is known: each checks clean, and the leaf
//! has the type the place gives it. With no type known anywhere, `none`
//! and an empty list are each refused.

mod support;

use primer_compile::checked::{Call, Checked, EnumId, Expr, ExprKind, Key, Part, Read, Step, Ty};

/// The enum every place here wants, written in place.
const PLAN: &str = "enum<\"standard\", \"premium\">";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaf {
    /// `"standard"`, a value of [`PLAN`] where it is wanted.
    Member,
    None,
    /// `[]`.
    Empty,
}

const LEAVES: [Leaf; 3] = [Leaf::Member, Leaf::None, Leaf::Empty];

impl Leaf {
    fn text(self) -> &'static str {
        match self {
            Leaf::Member => "\"standard\"",
            Leaf::None => "none",
            Leaf::Empty => "[]",
        }
    }

    /// The type its place gives it here.
    fn ty(self) -> String {
        match self {
            Leaf::Member => PLAN.to_string(),
            Leaf::None => format!("option<{PLAN}>"),
            Leaf::Empty => format!("{PLAN}[]"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    List,
    If,
    /// `match other { case some(v) => v, case none => x }`.
    Otherwise,
    /// A shape written out: `W(v=x)`.
    Shape,
    /// A function's argument: `f(x)`.
    Argument,
    /// `x == other`.
    CompareLeft,
    /// `other == x`.
    CompareRight,
    /// `match`, written on its own lines, so only ever the outermost form.
    Match,
}

/// The forms one can be written inside another.
const INNER: [Form; 7] = [Form::List, Form::If, Form::Otherwise, Form::Shape, Form::Argument, Form::CompareLeft, Form::CompareRight];

/// What a program is built from: declarations at the top of the file, and
/// the parameters of the function whose body is the place.
#[derive(Default)]
struct Built {
    top: Vec<String>,
    parameters: Vec<String>,
}

impl Built {
    /// A parameter of type `ty`, which may be `none`.
    fn optional(&mut self, ty: &str) -> String {
        self.of(&support::optional_type(ty))
    }

    /// A parameter of type `ty`.
    fn of(&mut self, ty: &str) -> String {
        let name = format!("p{}", self.parameters.len());
        self.parameters.push(format!("{name}: {ty}"));
        name
    }
}

/// `form` around `inner`, of type `ty`: what it is written and its type.
fn wrap(form: Form, inner: &str, ty: &str, built: &mut Built) -> (String, String) {
    let n = built.top.len();
    match form {
        Form::List => (format!("[({inner})]"), format!("{ty}[]")),
        Form::If => (format!("flag ? ({inner}) : ({inner})"), ty.to_string()),
        Form::Otherwise => {
            // The value the option holds, as an option again where the
            // place wants one.
            let other = built.optional(ty);
            let held = if support::is_option(ty) { "some(v)" } else { "v" };
            (format!("match {other} {{ case some(v) => {held}, case none => ({inner}) }}"), ty.to_string())
        }
        Form::Shape => {
            built.top.push(format!("shape W{n}\n  v: {ty}\n"));
            (format!("W{n}(v=({inner}))"), format!("W{n}"))
        }
        Form::Argument => {
            built.top.push(format!("fn f{n}(x: {ty}): boolean = true\n"));
            (format!("f{n}(({inner}))"), "boolean".to_string())
        }
        // Compared with a value of its own type: an option is compared
        // only with an option.
        Form::CompareLeft => {
            let other = built.of(ty);
            (format!("({inner}) == {other}"), "boolean".to_string())
        }
        Form::CompareRight => {
            let other = built.of(ty);
            (format!("{other} == ({inner})"), "boolean".to_string())
        }
        Form::Match => unreachable!("a match is written on its own lines"),
    }
}

/// `forms`, innermost first, around `leaf`, as the body of a function
/// whose return type is the type the outermost form gives.
fn program(leaf: Leaf, forms: &[Form]) -> String {
    let mut built = Built::default();
    let (mut expr, mut ty) = (leaf.text().to_string(), leaf.ty());
    let mut body = None;
    for &form in forms {
        if form == Form::Match {
            body = Some(format!("\n  match count {{ case none => {expr}, case some(c) => {expr} }}\n"));
            continue;
        }
        (expr, ty) = wrap(form, &expr, &ty, &mut built);
    }
    let body = body.unwrap_or_else(|| format!(" {expr}\n"));
    let mut parameters = vec!["flag: boolean".to_string(), "count: option<number>".to_string()];
    parameters.extend(built.parameters);
    format!("{}fn probe({}): {ty} ={body}component App\n", built.top.concat(), parameters.join(", "))
}

/// Every expression in `expr`, itself first.
fn walk<'e>(expr: &'e Expr, out: &mut Vec<&'e Expr>) {
    out.push(expr);
    match &expr.kind {
        ExprKind::Number(_)
        | ExprKind::Boolean(_)
        | ExprKind::Text(_)
        | ExprKind::None
        | ExprKind::Duration(_)
        | ExprKind::Read(_)
        | ExprKind::Refused => {}
        ExprKind::Template(parts) => {
            for part in parts {
                if let Part::Value(value) = part {
                    walk(value, out);
                }
            }
        }
        ExprKind::List(items) => items.iter().for_each(|item| walk(item, out)),
        ExprKind::Field { of, .. } | ExprKind::Unwrap(of) | ExprKind::Not(of) | ExprKind::Negative(of) | ExprKind::As(of) | ExprKind::Given { value: of, .. } => walk(of, out),
        ExprKind::Index { of, index } => {
            walk(of, out);
            walk(index, out);
        }
        ExprKind::Call(Call::Function { arguments, .. }) => arguments.iter().for_each(|argument| walk(&argument.value, out)),
        ExprKind::Call(Call::Shape { spread, fields, .. }) => {
            if let Some(base) = spread.as_deref() {
                walk(base, out);
            }
            fields
                .iter()
                .filter_map(primer_compile::checked::ShapeField::explicit)
                .for_each(|field| walk(field, out));
        }
        ExprKind::Call(
            Call::Env(_) | Call::HasSlot(_) | Call::Pending(_) | Call::Failed(_) | Call::Failure(_) | Call::ReadPending(_) | Call::ReadFailed(_) | Call::ReadFailure(_) | Call::Current(_),
        ) => {}
        ExprKind::Call(
            Call::Since(of)
            | Call::Valid { of, .. }
            | Call::Problem { of, .. }
            | Call::BuiltinLength(of)
            | Call::BuiltinAbs(of)
            | Call::BuiltinParseInt(of)
            | Call::BuiltinParseNumber(of)
            | Call::BuiltinRound { value: of, .. }
            | Call::BuiltinSum { list: of, .. }
            | Call::BuiltinSortBy { list: of, .. },
        ) => walk(of, out),
        ExprKind::Call(Call::BuiltinParseDigits { text, width }) => {
            walk(text, out);
            walk(width, out);
        }
        ExprKind::Call(
            Call::BuiltinMap { list, body, .. }
            | Call::BuiltinFilter { list, body, .. }
            | Call::BuiltinFind { list, body, .. }
            | Call::BuiltinAny { list, body, .. }
            | Call::BuiltinAll { list, body, .. }
            | Call::BuiltinCount { list, body, .. },
        ) => {
            walk(list, out);
            walk(body, out);
        }
        ExprKind::Call(Call::TaggedVariant { arguments, .. }) => arguments.iter().for_each(|arg| walk(arg, out)),
        ExprKind::Call(
            Call::BuiltinContains { list, value }
            | Call::BuiltinRemove { list, value }
            | Call::BuiltinAppend { list, value }
            | Call::BuiltinToggle { list, value },
        ) => {
            walk(list, out);
            walk(value, out);
        }
        ExprKind::Call(Call::Router(router)) => match router {
            primer_compile::checked::RouterCall::Path { values, .. } => values.iter().for_each(|value| walk(value, out)),
            primer_compile::checked::RouterCall::Change { router, place, .. } => {
                walk(router, out);
                if let Some(place) = place {
                    walk(place, out);
                }
            }
            primer_compile::checked::RouterCall::Top { router } | primer_compile::checked::RouterCall::Depth { router } => walk(router, out),
            primer_compile::checked::RouterCall::Query { entry, .. } => walk(entry, out),
            primer_compile::checked::RouterCall::New => {}
        },
        ExprKind::IsVariant { value, .. } => walk(value, out),
        ExprKind::Binary { left, right, .. } => {
            walk(left, out);
            walk(right, out);
        }
        ExprKind::If { condition, then, otherwise } => {
            walk(condition, out);
            walk(then, out);
            walk(otherwise, out);
        }
        ExprKind::Match { value, cases } => {
            walk(value, out);
            cases.iter().for_each(|case| walk(&case.value, out));
        }
    }
}

/// The leaves of `leaf`'s kind in `expr`, each with the type its place
/// gave it: at least one, and every one [`PLAN`]'s.
fn leaves_typed(program: &Checked, expr: &Expr, leaf: Leaf) -> Result<usize, String> {
    let plan = program.enum_written(&["standard", "premium"]).expect("the enum");
    let plan_ty = Ty::Enum(plan);
    let mut all = Vec::new();
    walk(expr, &mut all);
    let mut found = 0;
    for expr in all {
        let right = match (&expr.kind, leaf) {
            (ExprKind::Read(Read::Value { of, .. }), Leaf::Member) => of.written == plan.written && expr.ty == plan_ty,
            (ExprKind::None, Leaf::None) => expr.ty == Ty::Optional(Box::new(plan_ty.clone())),
            (ExprKind::List(items), Leaf::Empty) if items.is_empty() => expr.ty == Ty::List(Box::new(plan_ty.clone())),
            _ => continue,
        };
        if !right {
            return Err(format!("a leaf is typed {:?}", expr.ty));
        }
        found += 1;
    }
    if found == 0 { Err("no leaf found".to_string()) } else { Ok(found) }
}

fn files(main: &str) -> [(&str, &str); 1] {
    [("main.pr", main)]
}

/// Every form, alone and inside every other form, around every leaf, in a
/// function's body: its return type is the type the place needs.
#[test]
fn every_form_hands_its_place_s_type_to_its_parts() {
    let outer: Vec<Form> = INNER.iter().copied().chain([Form::Match]).collect();
    let mut shapes: Vec<Vec<Form>> = outer.iter().map(|&form| vec![form]).collect();
    for &inner in &INNER {
        for &form in &outer {
            shapes.push(vec![inner, form]);
        }
    }
    let mut failures = Vec::new();
    let mut checked = 0;
    for leaf in LEAVES {
        for forms in &shapes {
            let main = program(leaf, forms);
            checked += 1;
            let result = match support::checked(&files(&main), "main") {
                Ok(program) => {
                    let body = program.functions.iter().find(|function| function.name.text == "probe").map(|function| &function.body);
                    match body {
                        Some(body) => leaves_typed(&program, body, leaf).map(|_| ()),
                        None => Err("no body".to_string()),
                    }
                }
                Err(refused) => Err(format!("refused: {:?}", refused.refusals.iter().map(|refusal| (refusal.id, &refusal.message)).collect::<Vec<_>>())),
            };
            if let Err(why) = result {
                failures.push(format!("{leaf:?} in {forms:?}: {why}\n{main}"));
            }
        }
    }
    assert_eq!(checked, 3 * (8 + 7 * 8));
    assert!(failures.is_empty(), "{} of {checked} differ:\n\n{}", failures.len(), failures.join("\n\n"));
}

/// `none` and an empty list, in forms that only hand a type on, where no
/// type is known anywhere: each is refused. Quoted text there is text, so
/// it is not among them.
#[test]
fn with_no_type_known_anywhere_each_is_refused() {
    let wraps = |form: Form, inner: &str| match form {
        Form::List => format!("[({inner})]"),
        Form::If => format!("flag ? ({inner}) : ({inner})"),
        _ => unreachable!(),
    };
    let mut failures = Vec::new();
    let mut checked = 0;
    for leaf in [Leaf::None, Leaf::Empty] {
        for inner in [None, Some(Form::List), Some(Form::If)] {
            for outer in [Form::List, Form::If, Form::Match] {
                let expr = inner.map_or_else(|| leaf.text().to_string(), |inner| wraps(inner, leaf.text()));
                let value = match outer {
                    Form::Match => format!("\n    match count {{ case none => {expr}, case some(c) => {expr} }}\n"),
                    form => format!(" {}\n", wraps(form, &expr)),
                };
                let main = format!("component App\n  state flag = true\n  state count: option<number> = none\n  derive d ={value}");
                checked += 1;
                // `none` and `[]` need a type to have any.
                match support::checked(&files(&main), "main") {
                    Ok(_) => failures.push(format!("{leaf:?} in {inner:?} in {outer:?}: checked clean\n{main}")),
                    Err(refused) if refused.refusals.iter().all(|refusal| refusal.id == "type.needed") => {}
                    Err(refused) => failures.push(format!("{leaf:?} in {inner:?} in {outer:?}: {refused:#?}")),
                }
            }
        }
    }
    assert_eq!(checked, 18);
    assert!(failures.is_empty(), "{} of {checked} differ:\n\n{}", failures.len(), failures.join("\n\n"));
}

/// The reviewer's program: the option matched gives the list's type, so
/// `"standard"` is a value of its enum. And a map's key takes the map's
/// enum.
#[test]
fn the_option_matched_types_a_list_of_quoted_values() {
    let main = format!("resource m: map({PLAN}, number)  needs client\ncomponent App\n  state choices: option<{PLAN}[]> = none\n  derive shown = match choices {{ case some(c) => c, case none => [\"standard\"] }}\n  derive price = m[\"standard\"]\n");
    let program = support::clean(&files(&main), "main");
    let app = &program.components[program.root.0];
    for name in ["shown", "price"] {
        let derive = app.derives.iter().find(|derive| derive.name.text == name).expect("the derive");
        assert_eq!(leaves_typed(&program, &derive.value, Leaf::Member), Ok(1), "{name}");
    }
}

/// The values of each enum type of a plan, in the plan's order.
fn plan_enums(plan: &primer_plan::Plan) -> Vec<Vec<String>> {
    let tables = plan.tables();
    let mut by_type = std::collections::BTreeMap::new();
    for value in &tables.enum_values {
        by_type.entry(value.of).or_insert_with(Vec::new).push(tables.string(value.name).unwrap_or_default().to_string());
    }
    by_type.into_values().collect()
}

/// The enum types of a plan that hold `values`, in any order, each as
/// the plan orders it, sorted; and no two enum types of the plan hold one
/// list in one order.
fn types_of_set(plan: &primer_plan::Plan, values: &[&str]) -> Vec<Vec<String>> {
    let enums = plan_enums(plan);
    let sorted = |values: &[String]| {
        let mut values = values.to_vec();
        values.sort();
        values
    };
    for (index, one) in enums.iter().enumerate() {
        for other in enums.iter().skip(index + 1) {
            assert_ne!(one, other, "two enum types of one plan hold one list: {one:?}\n{}", plan.dump());
        }
    }
    let wanted = sorted(&values.iter().map(|value| value.to_string()).collect::<Vec<_>>());
    let mut held: Vec<Vec<String>> = enums.into_iter().filter(|held| sorted(held) == wanted).collect();
    held.sort();
    held
}

/// Whether the plan holds a type for the set of `values`, and each is a
/// list of them the program writes, in the order written: one plan type
/// for each list, its first value first.
fn each_type_is_written(plan: &primer_plan::Plan, checked: &Checked, values: &[&str]) -> bool {
    let held = types_of_set(plan, values);
    !held.is_empty() && held.iter().all(|list| checked.enums.iter().any(|declared| &declared.values == list))
}

/// The empty value of a place that writes the enum as `values`, in this
/// order: the first value written there.
fn empty_at(checked: &Checked, values: &[&str]) -> Option<String> {
    let of = checked.enum_written(values)?;
    checked.written(of).first().cloned()
}

/// Each value turned to its own type, in a derive or on a line of an
/// action: what two orders of one set would be, were they two types.
fn turned_to_itself(checked: &Checked) -> Vec<String> {
    let mut all = Vec::new();
    for component in &checked.components {
        for derive in &component.derives {
            walk(&derive.value, &mut all);
        }
        for action in &component.actions {
            for step in &action.steps {
                if let Step::Assign { value, .. } = step {
                    walk(value, &mut all);
                }
            }
        }
    }
    all.iter().filter(|expr| matches!(&expr.kind, ExprKind::As(inner) if inner.ty == expr.ty)).map(|expr| format!("{:?}", expr.span)).collect()
}

/// Two orders of the same members are one type: a value of either is
/// written where the other is wanted, with nothing turned, the program
/// checks clean, and its plan holds a type for each list, in the order
/// written, a value of either held as its word. Each place keeps its own
/// first value as its empty value, and each prints as it is written. An enum with a member the first lacks does not fit it, and a
/// value of it written there is refused (`type.mismatch`).
#[test]
fn two_orders_of_the_same_members_are_one_type() {
    let program = |more: &str| {
        format!("component App\n  state a: enum<\"x\", \"y\"> = \"x\"\n  state b: enum<\"y\", \"x\"> = \"y\"\n{more}  action swap\n    a = b\n    b = a\n")
    };
    let same = program("");
    let checked = support::clean(&files(&same), "main");
    let app = &checked.components[checked.root.0];
    assert_eq!(app.states[0].ty, app.states[1].ty, "two orders of one set are one type");
    assert_eq!(turned_to_itself(&checked), Vec::<String>::new(), "nothing is turned between two orders");
    let written = |ty: &Ty| match ty {
        Ty::Enum(of) => checked.written(*of).to_vec(),
        other => panic!("{other:?}"),
    };
    assert_eq!((written(&app.states[0].ty), written(&app.states[1].ty)), (vec!["x".to_string(), "y".to_string()], vec!["y".to_string(), "x".to_string()]));
    assert_eq!((empty_at(&checked, &["x", "y"]), empty_at(&checked, &["y", "x"])), (Some("x".to_string()), Some("y".to_string())));
    let plan = primer_compile::compile(&files(&same), "main", &primer_compile::Header { app: "app", experience: "orders", version: 1 }).unwrap_or_else(|refused| panic!("{refused:?}"));
    assert_eq!(types_of_set(&plan, &["x", "y"]), [["x", "y"], ["y", "x"]], "one plan type for each list, in the order written");
    let other = program("  state c: enum<\"x\", \"z\"> = \"x\"\n  action take\n    a = c\n");
    let refusals = support::refused(&files(&other), "main");
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["type.mismatch"], "{refusals:#?}");
}

/// Two enums that share a value: `enum<"calm", "sleep">` and
/// `enum<"warm", "sleep">`. `"sleep"` is a value of each, read as the value
/// of the enum its place wants; `"calm"` where the second is wanted is no
/// value of it (`enum.not_member`). Neither enum holds the other's values,
/// so where two values must agree they give their union, the first's
/// values in order and then each of the second's the first lacks
/// (`Checker::join_value`): `a == b` compares both sides as
/// `enum<"calm", "sleep", "warm">`, `flag ? a : b` is that enum, and
/// `flag ? b : a` is `enum<"warm", "sleep", "calm">`: the same set, so one
/// type, which prints in each order, the plan holding a type for each
/// order it writes. A value of the first compared with `"sleep"` reads the
/// text as the first's value.
#[test]
fn two_enums_sharing_a_value() {
    let calm = "enum<\"calm\", \"sleep\">";
    let warm = "enum<\"warm\", \"sleep\">";
    let main = format!(
        "component App\n  state flag = true\n  state a: {calm} = \"sleep\"\n  state b: {warm} = \"sleep\"\n  derive same = a == b\n  derive slept = a == \"sleep\"\n  derive either = flag ? a : b\n  derive other = flag ? b : a\n"
    );
    let program = support::clean(&files(&main), "main");
    let enum_of = |values: &[&str]| Ty::Enum(program.enum_written(values).unwrap_or_else(|| panic!("no enum {values:?}")));
    let (first, second) = (enum_of(&["calm", "sleep"]), enum_of(&["warm", "sleep"]));
    let app = &program.components[program.root.0];
    // `"sleep"` is the value of each state's own enum.
    for (name, ty) in [("a", &first), ("b", &second)] {
        let state = app.states.iter().find(|state| state.name.text == name).expect("the state");
        let ExprKind::Read(Read::Value { of, value }) = &state.value.kind else { panic!("{:?}", state.value.kind) };
        assert_eq!((&Ty::Enum(*of), &state.value.ty, *value), (ty, ty, 1), "{name}");
    }
    let derive = |name: &str| app.derives.iter().find(|derive| derive.name.text == name).unwrap_or_else(|| panic!("no derive {name}"));
    let union = enum_of(&["calm", "sleep", "warm"]);
    let ExprKind::Binary { left, right, .. } = &derive("same").value.kind else { panic!("{:?}", derive("same").value.kind) };
    assert_eq!((&left.ty, &right.ty), (&union, &union), "both sides of `a == b` are the union");
    assert_eq!(derive("same").ty, Ty::Boolean);
    let ExprKind::Binary { right, .. } = &derive("slept").value.kind else { panic!("{:?}", derive("slept").value.kind) };
    assert_eq!(right.ty, first, "`\"sleep\"` beside `a` is the first's value");
    assert_eq!(derive("either").ty, union);
    assert_eq!(derive("other").ty, enum_of(&["warm", "sleep", "calm"]));
    assert_eq!(derive("other").ty, union, "the two orders of the union are one type");
    let shown = |name: &str| match &derive(name).ty {
        Ty::Enum(of) => program.written(*of).join(" "),
        other => panic!("{other:?}"),
    };
    assert_eq!((shown("either"), shown("other")), ("calm sleep warm".to_string(), "warm sleep calm".to_string()), "each prints as its place has it");
    let plan = primer_compile::compile(&files(&main), "main", &primer_compile::Header { app: "app", experience: "orders", version: 1 }).unwrap_or_else(|refused| panic!("{refused:?}"));
    assert!(each_type_is_written(&plan, &program, &["calm", "sleep", "warm"]), "{}", plan.dump());
    let calm_in_warm = main.replace(&format!("state b: {warm} = \"sleep\""), &format!("state b: {warm} = \"calm\""));
    assert_ne!(calm_in_warm, main);
    let refusals = support::refused(&files(&calm_in_warm), "main");
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["enum.not_member"], "{refusals:#?}");
}

/// The order an enum's values are wanted in, and the other order: the two
/// meet inside each kind of type ([`Nesting`]).
const WANTED: &str = "enum<\"annual\", \"monthly\">";
const HANDED: &str = "enum<\"monthly\", \"annual\">";

/// A place inside a type where an enum sits, and the other order of its
/// values may be handed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nesting {
    /// A shape's field: `Offer(plan=p)`.
    ShapeField,
    /// A shape's field that is a list: `Offer(plans=ps)`.
    ShapeFieldList,
    /// Each item of a list.
    ListItem,
    /// What an optional holds.
    Optional,
    /// A map's key.
    MapKey,
    /// Each value of a map.
    MapValue,
    /// The one value an action prop hands an action.
    ActionOne,
    /// The value an action prop hands an action that takes another value
    /// first, written where the prop is given.
    ActionSeveral,
    /// The value an action prop hands another action prop, passed on.
    ActionPassedOn,
}

const NESTINGS: [Nesting; 9] = [
    Nesting::ShapeField,
    Nesting::ShapeFieldList,
    Nesting::ListItem,
    Nesting::Optional,
    Nesting::MapKey,
    Nesting::MapValue,
    Nesting::ActionOne,
    Nesting::ActionSeveral,
    Nesting::ActionPassedOn,
];

/// How many kinds of type [`kind`] tells apart.
const KINDS: usize = 18;

/// Each kind of type, by a match with an arm for each and none for the
/// rest, so a new kind does not build until it is placed: its position
/// among [`KINDS`], and the places inside it where an enum sits.
fn kind(ty: &Ty) -> (usize, &'static [Nesting]) {
    match ty {
        Ty::Number => (0, &[]),
        Ty::Boolean => (1, &[]),
        Ty::Text => (2, &[]),
        Ty::Duration => (3, &[]),
        Ty::Moment => (4, &[]),
        // An enum's value at the top ([`two_orders_of_the_same_members_are_one_type`]).
        Ty::Enum(_) => (5, &[]),
        Ty::Shape(_) => (6, &[Nesting::ShapeField, Nesting::ShapeFieldList]),
        Ty::TaggedEnum(_) => (7, &[]),
        Ty::List(_) => (8, &[Nesting::ListItem]),
        Ty::Optional(_) => (9, &[Nesting::Optional]),
        Ty::Map { key: Key::Enum(_), .. } => (10, &[Nesting::MapKey, Nesting::MapValue]),
        Ty::Action(_) => (11, &[Nesting::ActionOne, Nesting::ActionSeveral, Nesting::ActionPassedOn]),
        // Made by the router, and holding no enum an author writes.
        Ty::Router => (12, &[]),
        Ty::Place => (13, &[]),
        Ty::Entry => (14, &[]),
        Ty::Params => (15, &[]),
        // What each call states, and what was refused: never a value's
        // type in a program that checks.
        Ty::Stated => (16, &[]),
        Ty::Refused => (17, &[]),
    }
}

/// One type of each kind.
fn one_of_each() -> Vec<Ty> {
    let some = EnumId { set: 0, written: 0 };
    vec![
        Ty::Number,
        Ty::Boolean,
        Ty::Text,
        Ty::Duration,
        Ty::Moment,
        Ty::Enum(some),
        Ty::Shape(primer_compile::checked::ShapeId(0)),
        Ty::TaggedEnum(primer_compile::checked::TaggedEnumId(0)),
        Ty::List(Box::new(Ty::Number)),
        Ty::Optional(Box::new(Ty::Number)),
        Ty::Map { key: Key::Enum(some), value: Box::new(Ty::Number) },
        Ty::Action(Vec::new()),
        Ty::Router,
        Ty::Place,
        Ty::Entry,
        Ty::Params,
        Ty::Stated,
        Ty::Refused,
    ]
}

/// A root whose view shows `Home`, from a table: what a view of a
/// component that uses another needs.
fn routed(rest: &str) -> String {
    format!("routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\n\n{rest}")
}

/// A component `Picker` whose `pick` hands `HANDED`'s first value.
fn picker() -> String {
    format!("component Picker\n  props\n    pick: action({HANDED})\n  action go\n    pick(\"monthly\")\n  view\n    button press=go\n      text \"Monthly\"\n")
}

/// The program of each nesting.
fn nested(nesting: Nesting) -> String {
    let home = |takes: &str, uses: &str| {
        format!("component Home\n  state plan: {WANTED} = \"annual\"\n  state count = 0\n  action select({takes}p: {WANTED})\n    plan = p\n  view\n    column\n      text plan\n      {uses}\n\n")
    };
    match nesting {
        Nesting::ShapeField => format!("shape Offer\n  plan: {WANTED}\ncomponent App\n  state p: {HANDED} = \"monthly\"\n  derive d = Offer(plan=p)\n"),
        Nesting::ShapeFieldList => format!("shape Offer\n  plans: {WANTED}[]\ncomponent App\n  state ps: {HANDED}[] = [\"monthly\"]\n  derive d = Offer(plans=ps)\n"),
        Nesting::ListItem => format!("fn take(v: {WANTED}[]): {WANTED}[] = v\ncomponent App\n  state xs: {HANDED}[] = [\"monthly\"]\n  derive d = take(xs)\n"),
        Nesting::Optional => format!("fn take(v: option<{WANTED}>): option<{WANTED}> = v\ncomponent App\n  state x: option<{HANDED}> = none\n  derive d = take(x)\n"),
        Nesting::MapValue => format!(
            "resource m: map(enum<\"x\", \"y\">, {HANDED})  needs client\nfn take(v: map(enum<\"x\", \"y\">, {WANTED})): map(enum<\"x\", \"y\">, {WANTED}) = v\ncomponent App\n  derive d = take(m)\n"
        ),
        Nesting::MapKey => {
            format!("resource prices: map({WANTED}, number)  needs client\nfn cheapest(m: map({HANDED}, number)): number = m[\"monthly\"]\ncomponent App\n  derive d = cheapest(prices)\n")
        }
        Nesting::ActionOne => routed(&format!("{}{}", home("", "Picker(pick=select)"), picker())),
        Nesting::ActionSeveral => {
            routed(&format!("{}{}", home("n: number, ", "Picker(pick=select(1))"), picker()).replace("    plan = p\n", "    plan = p\n    count = n\n"))
        }
        Nesting::ActionPassedOn => routed(&format!(
            "{}component Middle\n  props\n    choose: action({WANTED})\n  view\n    Picker(pick=choose)\n\n{}",
            home("", "Middle(choose=select)"),
            picker()
        )),
    }
}

/// One value handed in the other order, inside each kind of type that
/// holds a value: a shape's field, each item of a list, what an optional
/// holds, a map's key and each of its values, and an action's values,
/// one, after another written where the prop is given, and passed on. In
/// each the program checks clean with nothing turned from one order to
/// the other, it compiles to a plan with a type for each list of the set
/// it writes, and each place keeps the first value written there as its
/// empty value.
/// Every kind of type is placed ([`kind`]), and every place inside one
/// has its program.
#[test]
fn each_kind_of_type_takes_another_order() {
    let mut placed: Vec<usize> = one_of_each().iter().map(|ty| kind(ty).0).collect();
    placed.sort_unstable();
    assert_eq!(placed, (0..KINDS).collect::<Vec<_>>(), "one type of each kind, each placed once");
    let reached: Vec<Nesting> = one_of_each().iter().flat_map(|ty| kind(ty).1.iter().copied()).collect();
    assert_eq!(reached, NESTINGS, "every nesting is reached by a kind, once");
    let header = primer_compile::Header { app: "app", experience: "orders", version: 1 };
    let mut failures = Vec::new();
    for nesting in NESTINGS {
        let program = nested(nesting);
        let sources = files(&program);
        let checked = match support::checked(&sources, "main") {
            Ok(checked) => checked,
            Err(refused) => {
                failures.push(format!("{nesting:?}: refused: {:#?}", refused.refusals));
                continue;
            }
        };
        let turned = turned_to_itself(&checked);
        if !turned.is_empty() {
            failures.push(format!("{nesting:?}: turned from one order to the other at {turned:?}"));
        }
        let empty = (empty_at(&checked, &["annual", "monthly"]), empty_at(&checked, &["monthly", "annual"]));
        if empty != (Some("annual".to_string()), Some("monthly".to_string())) {
            failures.push(format!("{nesting:?}: each place's empty value is not its own first: {empty:?}"));
        }
        match primer_compile::compile(&sources, "main", &header) {
            Ok(plan) => {
                if !each_type_is_written(&plan, &checked, &["annual", "monthly"]) {
                    failures.push(format!("{nesting:?}: the plan holds {:?} for the set", types_of_set(&plan, &["annual", "monthly"])));
                }
            }
            Err(refused) => failures.push(format!("{nesting:?}: checks clean and does not compile: {refused:?}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Where nothing turns a value, a map's key and an action's values, an
/// enum of fewer values than the one wanted does not fit it, in either
/// order: each is refused (`type.mismatch`), as one of another set is.
/// Fitting by set there is UNIV-7729.
#[test]
fn a_narrower_set_at_a_maps_key_or_an_actions_values_is_refused() {
    let map = "resource prices: map(enum<\"monthly\">, number)  needs client\nfn cheapest(m: map(enum<\"annual\", \"monthly\">, number)): number = m[\"monthly\"]\ncomponent App\n  derive d = cheapest(prices)\n";
    let action = routed(&format!(
        "component Home\n  state plan: {WANTED} = \"annual\"\n  action select(p: {WANTED})\n    plan = p\n  view\n    column\n      text plan\n      Picker(pick=select)\n\ncomponent Picker\n  props\n    pick: action(enum<\"monthly\">)\n  action go\n    pick(\"monthly\")\n  view\n    button press=go\n      text \"Monthly\"\n"
    ));
    for program in [map.to_string(), action] {
        let refusals = support::refused(&files(&program), "main");
        assert!(!refusals.is_empty() && refusals.iter().all(|refusal| refusal.id == "type.mismatch"), "{refusals:#?}");
    }
}

/// The values an enum type is written with, for a type that is an enum.
fn written_list(checked: &Checked, ty: &Ty) -> Vec<String> {
    match ty {
        Ty::Enum(of) => checked.written(*of).to_vec(),
        other => panic!("not an enum: {other:?}"),
    }
}

/// The places that hold a value to its type exactly, with nothing
/// turned, take another order of the same values: an event's value
/// handed to an action's parameter (`on.action`), and a source's answer
/// read into a resource that writes its type (`resource.shape_differs`).
/// Each checks clean and compiles. The parameter keeps the order it
/// writes, and the resource keeps the type it writes, so its empty value,
/// before any answer, is its own first value, `"late"`, where the
/// source's first is `"ok"`.
#[test]
fn exact_places_take_another_order() {
    let header = primer_compile::Header { app: "app", experience: "orders", version: 1 };
    let event = "event client signed_up(plan: enum<\"monthly\", \"annual\">)\n\ncomponent App\n  state chosen: enum<\"annual\", \"monthly\"> = \"annual\"\n  on signed_up\n    begin\n  action begin(plan: enum<\"annual\", \"monthly\">)\n    chosen = plan\n";
    let checked = support::clean(&files(event), "main");
    let app = &checked.components[checked.root.0];
    let begin = app.actions.iter().find(|action| action.name.text == "begin").expect("begin");
    assert_eq!(written_list(&checked, &begin.receives[0].ty), ["annual", "monthly"]);
    assert_eq!(turned_to_itself(&checked), Vec::<String>::new());
    let plan = primer_compile::compile(&files(event), "main", &header).unwrap_or_else(|refused| panic!("{refused:?}"));
    assert!(each_type_is_written(&plan, &checked, &["annual", "monthly"]), "{}", plan.dump());
    let read = "source status(): enum<\"ok\", \"late\">  needs client\n\ncomponent App\n  resource now: enum<\"late\", \"ok\"> = status()\n";
    let checked = support::clean(&files(read), "main");
    let app = &checked.components[checked.root.0];
    assert_eq!(written_list(&checked, &app.reads[0].ty), ["late", "ok"], "the resource keeps the type it writes");
    assert_eq!((empty_at(&checked, &["late", "ok"]), empty_at(&checked, &["ok", "late"])), (Some("late".to_string()), Some("ok".to_string())));
    let plan = primer_compile::compile(&files(read), "main", &header).unwrap_or_else(|refused| panic!("{refused:?}"));
    assert!(each_type_is_written(&plan, &checked, &["late", "ok"]), "{}", plan.dump());
}

/// A value whose type is written on no line of its own, a `derive` that
/// writes none, handed where a map's key lists its values in another
/// order: it checks clean and compiles, and the derive's type is the one
/// it reads, written as the resource writes it.
#[test]
fn a_derive_with_no_type_of_its_own_takes_another_order() {
    let program = format!(
        "resource prices: map({WANTED}, number)  needs client\nfn cheapest(m: map({HANDED}, number)): number = m[\"monthly\"]\ncomponent App\n  derive local = prices\n  derive d = cheapest(local)\n"
    );
    let checked = support::clean(&files(&program), "main");
    let app = &checked.components[checked.root.0];
    let local = app.derives.iter().find(|derive| derive.name.text == "local").expect("local");
    let Ty::Map { key: Key::Enum(key), .. } = &local.ty else { panic!("{:?}", local.ty) };
    assert_eq!(checked.written(*key), ["annual", "monthly"]);
    assert_eq!(turned_to_itself(&checked), Vec::<String>::new());
    let plan = primer_compile::compile(&files(&program), "main", &primer_compile::Header { app: "app", experience: "orders", version: 1 })
        .unwrap_or_else(|refused| panic!("{refused:?}"));
    assert!(each_type_is_written(&plan, &checked, &["annual", "monthly"]), "{}", plan.dump());
}

/// A send answers a shape and a mutation holds one, so an enum never
/// reaches `mutation.type` or `steps.answer`, in either order: the enum
/// answer itself is refused (`send.answer_type`).
#[test]
fn a_send_answers_no_enum_in_either_order() {
    let cases: [(&str, &str); 2] = [
        ("send ping(): enum<\"ok\", \"late\">  needs client\n\ncomponent App\n  mutation sent: enum<\"late\", \"ok\">\n  action check\n    send sent = ping()\n", "send.answer_type"),
        ("send check(s: enum<\"late\", \"ok\">): enum<\"ok\", \"late\">  needs server\n  s\n\ncomponent App\n  derive shown = 1\n", "send.answer_type"),
    ];
    for (program, first) in cases {
        let refusals = support::refused(&files(program), "main");
        assert!(refusals.iter().any(|refusal| refusal.id == first), "{refusals:#?}");
    }
}

/// A set written in three orders, and the union of two other sets that
/// holds the same values, is one type, which the plan holds once for each
/// order written; each place keeps its own first value as its empty
/// value.
#[test]
fn every_order_of_a_set_and_a_union_equal_to_it_are_one_plan_type() {
    let main = "component App\n  state flag = true\n  state a: enum<\"x\", \"y\", \"z\"> = \"x\"\n  state b: enum<\"z\", \"y\", \"x\"> = \"z\"\n  state c: enum<\"y\", \"x\", \"z\"> = \"y\"\n  state p: enum<\"x\", \"y\"> = \"x\"\n  state q: enum<\"z\", \"y\"> = \"z\"\n  derive joined = flag ? p : q\n  action mix\n    a = b\n    b = c\n    c = joined\n";
    let checked = support::clean(&files(main), "main");
    let app = &checked.components[checked.root.0];
    let joined = app.derives.iter().find(|derive| derive.name.text == "joined").expect("joined");
    assert_eq!(written_list(&checked, &joined.ty), ["x", "y", "z"]);
    assert!(app.states.iter().filter(|state| state.name.text != "flag" && state.name.text != "p" && state.name.text != "q").all(|state| state.ty == joined.ty));
    assert_eq!(turned_to_itself(&checked), Vec::<String>::new());
    for (values, first) in [(["x", "y", "z"], "x"), (["z", "y", "x"], "z"), (["y", "x", "z"], "y")] {
        assert_eq!(empty_at(&checked, &values), Some(first.to_string()), "{values:?}");
    }
    let plan = primer_compile::compile(&files(main), "main", &primer_compile::Header { app: "app", experience: "orders", version: 1 }).unwrap_or_else(|refused| panic!("{refused:?}"));
    assert_eq!(types_of_set(&plan, &["x", "y", "z"]), [["x", "y", "z"], ["y", "x", "z"], ["z", "y", "x"]], "{}", plan.dump());
}

/// A program that writes the failure codes and the roles in another order
/// keeps that order: each place's first value is its empty value, and the
/// plan holds the list as written, its values held as their words, which
/// the machine and the views read whatever order a list has.
#[test]
fn the_failure_codes_and_the_roles_keep_the_order_written() {
    let main = "component App\n  state code: enum<\"error\", \"shape\", \"refused\", \"timeout\", \"offline\"> = \"timeout\"\n  state shown_as: enum<\"radio\", \"button\", \"radiogroup\", \"group\", \"image\"> = \"group\"\n";
    let checked = support::clean(&files(main), "main");
    let app = &checked.components[checked.root.0];
    let word = |name: &str| {
        let state = app.states.iter().find(|state| state.name.text == name).expect("the state");
        let ExprKind::Read(Read::Value { of, value }) = &state.value.kind else { panic!("{:?}", state.value.kind) };
        checked.members(*of).get(*value).cloned()
    };
    assert_eq!((word("code"), word("shown_as")), (Some("timeout".to_string()), Some("group".to_string())));
    assert_eq!((empty_at(&checked, &["error", "shape", "refused", "timeout", "offline"]), empty_at(&checked, &["radio", "button", "radiogroup", "group", "image"])), (Some("error".to_string()), Some("radio".to_string())));
    let plan = primer_compile::compile(&files(main), "main", &primer_compile::Header { app: "app", experience: "orders", version: 1 }).unwrap_or_else(|refused| panic!("{refused:?}"));
    assert_eq!(types_of_set(&plan, &["offline", "timeout", "refused", "shape", "error"]), [["error", "shape", "refused", "timeout", "offline"]], "{}", plan.dump());
    assert_eq!(types_of_set(&plan, &["image", "group", "radiogroup", "button", "radio"]), [["radio", "button", "radiogroup", "group", "image"]], "{}", plan.dump());
}
