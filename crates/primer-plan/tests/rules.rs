//! What a rule means, by hand: each kind on each type it fits, answered and
//! not, the fixed order of the first rule broken, reading inward through
//! shapes, the formats against `tests/vectors/formats.tsv` and the lengths
//! against `tests/vectors/lengths.tsv`. The oracle
//! is the plan format's "What a rule means" (`specs/experience-plan-format.md`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::path::PathBuf;

use primer_plan::rules::{Broken, broken, format_holds, passes};
use primer_plan::{Builder, FieldId, Format, Plan, Provides, RuleKind, TypeId, TypeKind, Value};

fn num(n: f64) -> Value {
    Value::number(n).unwrap()
}

fn text(s: &str) -> Value {
    Value::text(s)
}

fn some(v: Value) -> Value {
    Value::some(v)
}

fn texts(items: &[&str]) -> Value {
    Value::List(items.iter().map(|s| text(s)).collect())
}

/// A field's type, made in a builder.
#[derive(Clone, Copy, Debug)]
enum Ty {
    Number,
    Text,
    ListText,
    OptText,
    OptNumber,
    OptBool,
}

fn make(b: &mut Builder, ty: Ty) -> TypeId {
    match ty {
        Ty::Number => b.number(),
        Ty::Text => b.text(),
        Ty::ListText => {
            let t = b.text();
            b.list(t)
        }
        Ty::OptText => {
            let t = b.text();
            b.optional(t)
        }
        Ty::OptNumber => {
            let n = b.number();
            b.optional(n)
        }
        Ty::OptBool => {
            let n = b.boolean();
            b.optional(n)
        }
    }
}

/// The first rule `value` breaks of a field of type `ty` holding `rules`,
/// in that row order. The plan loads: every rule here fits its field.
fn judge(ty: Ty, rules: &[RuleKind], value: Value) -> Option<Broken> {
    let mut b = Builder::new("app", "rules", 1);
    let of = make(&mut b, ty);
    let shape = b.shape(&[("f", of)]);
    for rule in rules {
        b.rule(shape, "f", *rule);
    }
    let tables = b.finish();
    let field = tables.fields.iter().position(|f| f.shape == shape).unwrap();
    let field = FieldId(field as u32);
    Plan::load(tables.clone(), &Provides::nothing()).unwrap_or_else(|why| panic!("{ty:?} {rules:?}: {why}"));
    broken(&tables, field, &value)
}

use Broken::{Format as F, Least as Min, Most as Max, Required as Req};
use RuleKind::{Least, Most, Required};

#[test]
fn each_kind_on_each_type_it_fits() {
    let email = RuleKind::Format(Format::Email);
    let url = RuleKind::Format(Format::Url);
    let tel = RuleKind::Format(Format::Tel);
    let table: Vec<(Ty, Vec<RuleKind>, Value, Option<Broken>)> = vec![
        // A text: answered when not blank. A blank text is empty or only
        // whitespace, the list the web's `trim` strips.
        (Ty::Text, vec![Required], text(""), Some(Req)),
        (Ty::Text, vec![Required], text("a"), None),
        (Ty::Text, vec![Required], text(" "), Some(Req)),
        (Ty::Text, vec![Required], text("   "), Some(Req)),
        (Ty::Text, vec![Required], text("\t\n"), Some(Req)),
        (Ty::Text, vec![Required], text("\u{FEFF}"), Some(Req)),
        (Ty::Text, vec![Required], text("\u{3000}\u{A0}"), Some(Req)),
        // U+0085 is not whitespace on that list: alone it is an answer.
        (Ty::Text, vec![Required], text("\u{85}"), None),
        // A letter among spaces is an answer, and nothing is taken off it.
        (Ty::Text, vec![Required], text(" a "), None),
        (Ty::Text, vec![email], text("   "), None),
        (Ty::Text, vec![email], text("\t\n"), None),
        (Ty::Text, vec![email], text("\u{FEFF}"), None),
        (Ty::Text, vec![Least(3.0)], text("   "), None),
        (Ty::Text, vec![Most(1.0)], text("   "), None),
        (Ty::Text, vec![email], text(" a@b.co"), Some(F)),
        (Ty::Text, vec![email], text("a@b.co\u{FEFF}"), Some(F)),
        (Ty::Text, vec![url], text("\u{FEFF}https://nuxie.ai"), Some(F)),
        // U+0085 is answered, and a format refuses it as a control character.
        (Ty::Text, vec![email], text("\u{85}"), Some(F)),
        (Ty::Text, vec![email], text("a@b.co\u{85}"), Some(F)),
        // A length counts the spaces around a letter.
        (Ty::Text, vec![Most(1.0)], text(" a "), Some(Max)),
        (Ty::Text, vec![Least(3.0)], text(" a "), None),
        (Ty::Text, vec![email], text("a"), Some(F)),
        (Ty::Text, vec![email], text("a@b.c"), None),
        (Ty::Text, vec![email], text(""), None),
        (Ty::Text, vec![url], text("nuxie.ai"), Some(F)),
        (Ty::Text, vec![url], text("https://nuxie.ai"), None),
        (Ty::Text, vec![tel], text("12"), Some(F)),
        (Ty::Text, vec![tel], text("+1 555 010 9999"), None),
        (Ty::Text, vec![Least(2.0)], text("a"), Some(Min)),
        (Ty::Text, vec![Least(2.0)], text("ab"), None),
        (Ty::Text, vec![Least(2.0)], text(""), None),
        (Ty::Text, vec![Most(2.0)], text("abc"), Some(Max)),
        (Ty::Text, vec![Most(2.0)], text("ab"), None),
        // Length in UTF-16 code units, as the web's `maxlength` counts it:
        // a letter of the basic plane is 1, an emoji 2, an emoji with a
        // skin tone 4, a letter and its combining accent 2.
        (Ty::Text, vec![Most(1.0)], text("é"), None),
        (Ty::Text, vec![Least(2.0)], text("é"), Some(Min)),
        (Ty::Text, vec![Most(2.0)], text("😀"), None),
        (Ty::Text, vec![Most(1.0)], text("😀"), Some(Max)),
        (Ty::Text, vec![Most(4.0)], text("😀😀"), None),
        (Ty::Text, vec![Most(3.0)], text("😀😀"), Some(Max)),
        (Ty::Text, vec![Most(4.0)], text("👍🏽"), None),
        (Ty::Text, vec![Most(3.0)], text("👍🏽"), Some(Max)),
        (Ty::Text, vec![Least(5.0)], text("👍🏽"), Some(Min)),
        (Ty::Text, vec![Most(2.0)], text("e\u{301}"), None),
        (Ty::Text, vec![Most(1.0)], text("e\u{301}"), Some(Max)),
        // An optional text: `none` and the empty text are not answered.
        (Ty::OptText, vec![Required], Value::None, Some(Req)),
        (Ty::OptText, vec![Required], some(text("")), Some(Req)),
        (Ty::OptText, vec![Required], some(text("a")), None),
        (Ty::OptText, vec![Required], some(text("  ")), Some(Req)),
        (Ty::OptText, vec![url], Value::None, None),
        (Ty::OptText, vec![url], some(text("x")), Some(F)),
        (Ty::OptText, vec![url], some(text("http://a")), None),
        (Ty::OptText, vec![Least(2.0)], some(text("a")), Some(Min)),
        (Ty::OptText, vec![Most(1.0)], some(text("ab")), Some(Max)),
        (Ty::OptText, vec![Least(2.0)], Value::None, None),
        // A number: by its value.
        (Ty::Number, vec![Least(18.0)], num(17.0), Some(Min)),
        (Ty::Number, vec![Least(18.0)], num(18.0), None),
        (Ty::Number, vec![Least(0.5)], num(0.25), Some(Min)),
        (Ty::Number, vec![Least(-1.0)], num(-0.5), None),
        (Ty::Number, vec![Most(120.0)], num(121.0), Some(Max)),
        (Ty::Number, vec![Most(120.0)], num(120.0), None),
        (Ty::Number, vec![Most(0.0)], num(-0.0), None),
        // An optional number.
        (Ty::OptNumber, vec![Required], Value::None, Some(Req)),
        (Ty::OptNumber, vec![Required], some(num(0.0)), None),
        (Ty::OptNumber, vec![Most(1.0)], some(num(2.0)), Some(Max)),
        (Ty::OptNumber, vec![Most(1.0)], Value::None, None),
        (Ty::OptNumber, vec![Least(1.0)], some(num(0.0)), Some(Min)),
        // A list: by its count.
        (Ty::ListText, vec![Required], texts(&[]), Some(Req)),
        (Ty::ListText, vec![Required], texts(&[""]), None),
        (Ty::ListText, vec![Least(2.0)], texts(&["a"]), Some(Min)),
        (Ty::ListText, vec![Least(2.0)], texts(&[]), None),
        (Ty::ListText, vec![Most(1.0)], texts(&["a", "b"]), Some(Max)),
        (Ty::ListText, vec![Most(1.0)], texts(&["a"]), None),
        // Any optional can be required.
        (Ty::OptBool, vec![Required], Value::None, Some(Req)),
        (Ty::OptBool, vec![Required], some(Value::Bool(false)), None),
    ];
    for (ty, rules, value, expected) in table {
        assert_eq!(judge(ty, &rules, value.clone()), expected, "{ty:?} {rules:?} {value:?}");
    }
}

#[test]
fn the_first_rule_broken_is_in_the_fixed_order_whatever_the_rows_order() {
    let email = RuleKind::Format(Format::Email);
    let table: Vec<(Vec<RuleKind>, Value, Option<Broken>)> = vec![
        // A blank required email breaks `required`, not its format.
        (vec![email, Required], text(""), Some(Req)),
        (vec![Required, email], text(""), Some(Req)),
        // A text too short and badly formed breaks its format.
        (vec![Least(5.0), email], text("a@b"), Some(F)),
        (vec![email, Least(5.0)], text("a@b"), Some(F)),
        // Both lengths: the least first.
        (vec![Most(3.0), Least(2.0)], text("a"), Some(Min)),
        (vec![Most(3.0), Least(2.0)], text("abcd"), Some(Max)),
        (vec![Most(3.0), Least(2.0), email, Required], text("abcd"), Some(F)),
        (vec![Most(30.0), Least(2.0), email, Required], text("a@b.c"), None),
        // A blank passes every rule but `required`.
        (vec![Most(3.0), Least(2.0), email], text(""), None),
        (vec![Most(9.0), Least(4.0), email], text("   "), None),
        (vec![Most(9.0), Least(4.0), email, Required], text("   "), Some(Req)),
    ];
    for (rules, value, expected) in table {
        assert_eq!(judge(Ty::Text, &rules, value.clone()), expected, "{rules:?} {value:?}");
    }
}

#[test]
fn the_words_are_fixed() {
    let words: Vec<&str> = [Req, F, Min, Max].iter().map(|b| b.word()).collect();
    assert_eq!(words, ["required", "format", "min", "max"]);
}

/// `form` holds a name, one contact, an optional contact and a list of
/// contacts; a contact holds an email held to its format.
struct Forms {
    tables: primer_plan::Tables,
    form: TypeId,
}

fn forms() -> Forms {
    let mut b = Builder::new("app", "rules", 1);
    let t = b.text();
    let contact = b.shape(&[("email", t)]);
    let maybe = b.optional(contact);
    let many = b.list(contact);
    let form = b.shape(&[("name", t), ("one", contact), ("maybe", maybe), ("many", many)]);
    b.rule(form, "name", Required);
    b.rule(contact, "email", RuleKind::Format(Format::Email));
    let tables = b.finish();
    Plan::load(tables.clone(), &Provides::nothing()).unwrap();
    Forms { tables, form }
}

fn contact(email: &str) -> Value {
    Value::Record(vec![text(email)])
}

fn form(name: &str, one: Value, maybe: Value, many: Vec<Value>) -> Value {
    Value::Record(vec![text(name), one, maybe, Value::List(many)])
}

#[test]
fn a_shape_passes_reading_inward() {
    let f = forms();
    let good = || contact("a@b.c");
    let bad = || contact("a@b");
    let table: Vec<(Value, bool)> = vec![
        (form("Ada", good(), Value::None, vec![]), true),
        (form("Ada", good(), some(good()), vec![good(), good()]), true),
        (form("", good(), Value::None, vec![]), false),
        // A nested shape.
        (form("Ada", bad(), Value::None, vec![]), false),
        // An optional shape: `none` passes, a held shape is read.
        (form("Ada", good(), some(bad()), vec![]), false),
        // A list of shapes: each item is read.
        (form("Ada", good(), Value::None, vec![good(), bad()]), false),
        // A blank email passes its format.
        (form("Ada", contact(""), Value::None, vec![contact("")]), true),
        (form("Ada", contact("  "), Value::None, vec![contact("\t")]), true),
        // A name of only spaces is not an answer.
        (form("   ", good(), Value::None, vec![]), false),
        // A value that is not a record passes.
        (num(1.0), true),
    ];
    for (value, expected) in table {
        assert_eq!(passes(&f.tables, f.form, &value), expected, "{value:?}");
    }
}

#[test]
fn reading_inward_goes_no_deeper_than_the_value_on_a_type_that_holds_itself() {
    let mut b = Builder::new("app", "rules", 1);
    let t = b.text();
    // `node` is the row after its optional, which names it.
    let next = b.ty(TypeKind::Optional(TypeId(2)));
    let node = b.shape(&[("label", t), ("next", next)]);
    assert_eq!(node, TypeId(2));
    b.rule(node, "label", Required);
    let tables = b.finish();
    assert!(matches!(
        Plan::load(tables.clone(), &Provides::nothing()),
        Err(primer_plan::LoadError::Malformed(m)) if m.table == primer_plan::Table::Types && m.problem == primer_plan::Problem::Recursive
    ));
    let chain = |last: &str| {
        let third = Value::Record(vec![text(last), Value::None]);
        let second = Value::Record(vec![text("b"), some(third)]);
        Value::Record(vec![text("a"), some(second)])
    };
    assert!(passes(&tables, node, &chain("c")));
    assert!(!passes(&tables, node, &chain("")));
}

/// A text of the formats or lengths list: `\\` a backslash, `\u{hex}` that
/// character.
fn unescape(written: &str) -> String {
    let mut out = String::new();
    let mut rest = written;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('\\') {
            out.push('\\');
            rest = after;
        } else if let Some(after) = rest.strip_prefix("u{") {
            let end = after.find('}').expect("a closed escape");
            let code = u32::from_str_radix(&after[..end], 16).expect("a hex escape");
            out.push(char::from_u32(code).expect("a character"));
            rest = &after[end + 1..];
        } else {
            panic!("an escape the list does not use in {written:?}");
        }
    }
    out.push_str(rest);
    out
}

#[test]
fn the_formats_are_judged_as_the_list_says() {
    let path = PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR"))).join("tests/vectors/formats.tsv");
    let list = std::fs::read_to_string(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
    let mut rows = [0usize; 3];
    for line in list.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [kind, written, said] = fields[..] else {
            panic!("a row of three fields: {line:?}");
        };
        let (format, count) = match kind {
            "email" => (Format::Email, &mut rows[0]),
            "url" => (Format::Url, &mut rows[1]),
            "tel" => (Format::Tel, &mut rows[2]),
            other => panic!("no format {other:?}"),
        };
        *count += 1;
        let yes = match said {
            "yes" => true,
            "no" => false,
            other => panic!("yes or no, not {other:?}"),
        };
        assert_eq!(format_holds(format, &unescape(written)), yes, "{kind} {written:?}");
    }
    assert!(rows.iter().all(|n| *n >= 20), "at least twenty rows of each format: {rows:?}");
}

/// Each text of the lengths list is as long as the list says: a rule of its
/// length passes it, one less breaks `max` and one more breaks `min`. A
/// text rule's number is at least 1, and the empty text is blank, which
/// passes every rule but `required`.
#[test]
fn the_lengths_are_measured_as_the_list_says() {
    let path = PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR"))).join("tests/vectors/lengths.tsv");
    let list = std::fs::read_to_string(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
    let mut rows = 0;
    for line in list.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [written, _, _, length] = fields[..] else {
            panic!("a row of four fields: {line:?}");
        };
        rows += 1;
        let written = unescape(written);
        let length: f64 = length.parse().expect("a length");
        let value = text(&written);
        if length >= 1.0 {
            assert_eq!(judge(Ty::Text, &[Most(length)], value.clone()), None, "{written:?}");
        }
        if length >= 2.0 {
            assert_eq!(judge(Ty::Text, &[Most(length - 1.0)], value.clone()), Some(Max), "{written:?}");
        }
        let longer = if written.is_empty() { None } else { Some(Min) };
        assert_eq!(judge(Ty::Text, &[Least(length + 1.0)], value), longer, "{written:?}");
    }
    assert!(rows >= 19, "the list's rows: {rows}");
}
