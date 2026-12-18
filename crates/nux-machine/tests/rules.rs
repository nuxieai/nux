//! `valid` and `problem` run in an action: a form's rules judge what was
//! typed, and the action stores whether the form is valid and the word for
//! each field's first broken rule, or none.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_machine::{State, run_action};
use primer_plan::{ActionId, Builder, Format, Plan, Provides, RuleKind, SlotId, Value};

fn number(n: f64) -> Value {
    Value::number(n).unwrap()
}

struct Form {
    plan: Plan,
    check: ActionId,
    valid: SlotId,
    /// The problem slots of the name, the age, the contact's email and the
    /// tags.
    problems: [SlotId; 4],
}

/// A form of a name, an optional age, a contact shape with an email and a
/// list of tags. The name is required and 2 to 10 characters; the age, when
/// there is one, 18 to 120; the email required and of the email form; at
/// most 2 tags.
fn form() -> Form {
    let mut b = Builder::new("app", "form", 1);
    let text = b.text();
    let num = b.number();
    let boolean = b.boolean();
    let age = b.optional(num);
    let tags = b.list(text);
    let maybe = b.optional(text);
    let contact = b.shape(&[("email", text)]);
    let form = b.shape(&[("name", text), ("age", age), ("contact", contact), ("tags", tags)]);
    b.rule(form, "name", RuleKind::Required)
        .rule(form, "name", RuleKind::Least(2.0))
        .rule(form, "name", RuleKind::Most(10.0))
        .rule(form, "age", RuleKind::Least(18.0))
        .rule(form, "age", RuleKind::Most(120.0))
        .rule(contact, "email", RuleKind::Format(Format::Email))
        .rule(contact, "email", RuleKind::Required)
        .rule(form, "tags", RuleKind::Most(2.0));
    let fields = [b.field_of(form, "name"), b.field_of(form, "age"), b.field_of(contact, "email"), b.field_of(form, "tags")];
    let valid = b.slot("valid", boolean, |e| {
        e.boolean(false);
    });
    let problems = ["name", "age", "email", "tags"].map(|name| {
        b.slot(&format!("{name}_problem"), maybe, |e| {
            e.text("not judged yet").some();
        })
    });
    let check = b.action("check", &[("form", form)], &[valid, problems[0], problems[1], problems[2], problems[3]], |e| {
        e.param(0).valid(form).store(valid);
        e.param(0).field(0).problem(fields[0]).store(problems[0]);
        e.param(0).field(1).problem(fields[1]).store(problems[1]);
        e.param(0).field(2).field(0).problem(fields[2]).store(problems[2]);
        e.param(0).field(3).problem(fields[3]).store(problems[3]);
    });
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap_or_else(|why| panic!("{why}"));
    Form { plan, check, valid, problems }
}

fn typed(name: &str, age: Option<f64>, email: &str, tags: &[&str]) -> Value {
    Value::Record(vec![
        Value::text(name),
        age.map_or(Value::None, |age| Value::some(number(age))),
        Value::Record(vec![Value::text(email)]),
        Value::List(tags.iter().map(|tag| Value::text(*tag)).collect()),
    ])
}

/// What the action stored: whether the form is valid, and each problem.
fn checked(form: &Form, typed: Value) -> (bool, [Option<String>; 4]) {
    let mut state = State::new(&form.plan).unwrap();
    run_action(&form.plan, &mut state, form.check, vec![typed]).unwrap();
    let valid = match state.slot(form.valid) {
        Some(Value::Bool(valid)) => *valid,
        other => panic!("valid holds {other:?}"),
    };
    let problems = form.problems.map(|slot| match state.slot(slot) {
        Some(Value::None) => None,
        Some(Value::Some(inner)) => match inner.as_ref() {
            Value::Text(word) => Some(word.to_string()),
            other => panic!("a problem holds {other:?}"),
        },
        other => panic!("a problem holds {other:?}"),
    });
    (valid, problems)
}

fn words(problems: [Option<&str>; 4]) -> [Option<String>; 4] {
    problems.map(|word| word.map(str::to_owned))
}

#[test]
fn an_action_stores_whether_the_form_is_valid_and_each_fields_problem() {
    let form = form();
    let cases: [(Value, bool, [Option<&str>; 4]); 13] = [
        (typed("Ada", Some(30.0), "ada@example.com", &[]), true, [None; 4]),
        (typed("Ada", None, "ada@example.com", &["a", "b"]), true, [None; 4]),
        (typed("", Some(30.0), "ada@example.com", &[]), false, [Some("required"), None, None, None]),
        // A name of only spaces is not an answer.
        (typed("   ", Some(30.0), "ada@example.com", &[]), false, [Some("required"), None, None, None]),
        (typed("A", Some(30.0), "ada@example.com", &[]), false, [Some("min"), None, None, None]),
        (typed("Abcdefghijk", Some(30.0), "ada@example.com", &[]), false, [Some("max"), None, None, None]),
        (typed("Ada", Some(17.0), "ada@example.com", &[]), false, [None, Some("min"), None, None]),
        (typed("Ada", Some(120.5), "ada@example.com", &[]), false, [None, Some("max"), None, None]),
        (typed("Ada", Some(30.0), "ada", &[]), false, [None, None, Some("format"), None]),
        // Required comes before the form, whatever the rows' order.
        (typed("Ada", Some(30.0), "", &[]), false, [None, None, Some("required"), None]),
        (typed("Ada", Some(30.0), "ada@example.com", &["a", "b", "c"]), false, [None, None, None, Some("max")]),
        // Ten characters, each one Unicode scalar value.
        (typed("éééééééééé", Some(18.0), "é@ü.de", &[]), true, [None; 4]),
        (typed("", Some(1.0), "a b@c.d", &["a", "b", "c"]), false, [Some("required"), Some("min"), Some("format"), Some("max")]),
    ];
    for (n, (value, valid, problems)) in cases.into_iter().enumerate() {
        assert_eq!(checked(&form, value), (valid, words(problems)), "case {n}");
    }
}
