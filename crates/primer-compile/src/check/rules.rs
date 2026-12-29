//! The rules on a shape's fields, `email: string  required  format="email"`,
//! and the two reads that check them, `valid(intake)` and
//! `problem(intake.email)`.
//!
//! **The rules.** After a field's type come `required`, `min=`, `max=`
//! and `format=`, each at most once, in any order, as the reader keeps
//! them ([`syn::Rule`]). Each is judged against the field's type with one
//! `?` taken off, as the plan's `rules` table holds them
//! ([`primer_plan::RuleKind`]): a text takes all four, `min=` and `max=` its
//! length; a number takes `min=` and `max=`, any number written out; a
//! list takes `required`, `min=` and `max=`, its count; and an optional
//! field of any type takes `required`. A length or a count is a whole
//! number of at least 1; a `min` is not above its `max`; `format=` takes
//! `email`, `url` or `tel`; and a value is written out, never read. What
//! fits is kept on the field ([`out::FieldDecl::rules`]), and what does
//! not is refused (`shape.rule_type`, `shape.rule_value`), as is any
//! other word there and any word on a shape's own line
//! (`shape.attribute`).
//!
//! **The reads.** `valid` takes one value of a shape that has a rule on a
//! field, itself or inward through a field that holds a shape, an
//! optional shape or a list of shapes, as the plan's loader judges it.
//! `problem` takes one written path ending in a field with a rule. A
//! comparison of `problem(…)` with a written text is held to that field's
//! rules (`problem.rule`). A `submit` of a value reads its shape's rules
//! as `valid` does. A shape with rules that no `valid`, `problem` or
//! `submit` reads, directly or inward, is refused once, at its first rule,
//! when nothing else is (`shape.rules_unread`).
//!
//! **The work.** A program with no rule spends nothing here: each walk
//! starts from the rules written, and the fields each looks at were
//! charged when their types were resolved.

use crate::hashed::HashSet;

use super::expected::spelled;
use super::expr::{NoWord, NotMember};
use super::near;
use super::scope::Cx;
use super::types::is_poison;
use super::Checker;
use crate::checked::{self as out, Call, Expr, ExprKind, ShapeId, Ty};
use crate::refusals::{self as ids, Kind};
use crate::syntax::{self as syn, Span};
use crate::words;
use primer_plan::RuleKind;

/// What the checker has learned of rules, kept across its phases.
#[derive(Default)]
pub(super) struct Rules {
    /// Each shape with a rule written after a field's type, in the order
    /// shapes are resolved: the shape, its file, and its first rule.
    ruled: Vec<(usize, usize, Span)>,
    /// The shapes on which a rule written was refused: what `valid` and
    /// `problem` would conclude of their rules is not said.
    refused: HashSet<usize>,
    /// The shapes with a rule on a field they read inward.
    judged: HashSet<usize>,
    /// The shapes a `valid` or a `submit` reads: each, and every shape it holds
    /// inward, has its rules read.
    read: Vec<usize>,
    /// The shapes a `problem` names one of its own ruled fields of: only
    /// that shape's rules are read, never a shape it holds.
    named: Vec<usize>,
}

impl Rules {
    /// Whether `shape` has a rule on a field it reads inward, as `valid`
    /// and the plan's loader judge it.
    pub(super) fn ruled(&self, shape: usize) -> bool {
        self.judged.contains(&shape)
    }

    /// A `submit` of a value of `shape`: it reads the whole shape's rules,
    /// and those of every shape it holds, as a `valid` of it does.
    pub(super) fn submitted(&mut self, shape: usize) {
        self.read.push(shape);
    }
}

/// What `min=` and `max=` measure of a field's type, one `?` taken off.
#[derive(Clone, Copy, PartialEq)]
enum Measure {
    Value,
    Length,
    Count,
    Nothing,
}

fn measure(ty: &Ty) -> Measure {
    match ty {
        Ty::Number => Measure::Value,
        Ty::Text => Measure::Length,
        Ty::List(_) => Measure::Count,
        _ => Measure::Nothing,
    }
}

/// The shape a field of type `ty` holds that a rule is read inward
/// through: a shape, an optional shape or a list of shapes.
fn held(ty: &Ty) -> Option<usize> {
    match ty {
        Ty::Shape(shape) => Some(shape.0),
        Ty::Optional(inner) | Ty::List(inner) => match &**inner {
            Ty::Shape(shape) => Some(shape.0),
            _ => None,
        },
        _ => None,
    }
}

/// The word `problem` gives for a rule that is broken.
fn rule_word(kind: RuleKind) -> &'static str {
    match kind {
        RuleKind::Required => words::REQUIRED,
        RuleKind::Format(_) => words::FORMAT,
        RuleKind::Least(_) => words::MIN,
        RuleKind::Most(_) => words::MAX,
    }
}

/// The order `problem` looks for a broken rule in.
const ORDER: [&str; 4] = [words::REQUIRED, words::FORMAT, words::MIN, words::MAX];

/// A name in lower case at its start: `Intake` as `intake`.
fn lowered(name: &str) -> String {
    let mut chars = name.chars(); // unmetered: one name
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(), // unmetered: one name
        None => String::new(),
    }
}

impl<'a> Checker<'a> {
    /// The rules of one shape, once its fields' types are resolved: each
    /// field's rules judged and kept on it, and any word on the shape's
    /// own line refused.
    pub(super) fn shape_rules(&mut self, shape: usize) {
        let Some((file, syntax)) = self.shapes.get(shape).map(|info| (info.file, info.syntax)) else { return };
        if !syntax.rules.is_empty() {
            let mut seen_label = false;
            let mut label_value: Option<String> = None;
            for rule in self.meter.each(&syntax.rules) {
                let word = rule.name.text.as_str();
                if word == words::LABEL {
                    if seen_label {
                        let message = format!("`{word}` is written twice on `{}`", syntax.name.text);
                        self.refuse(file, rule.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                        continue;
                    }
                    seen_label = true;
                    match rule.value.as_ref().map(|v| &v.kind) {
                        Some(syn::ExprKind::Text(text)) => {
                            self.meter.charge(text.len());
                            label_value = Some(text.clone());
                        }
                        _ => {
                            let message = format!("`{word}=` takes quoted text, such as `{word}=\"Profile\"`.");
                            self.refuse(file, rule.span, ids::SHAPE_RULE_VALUE, message, ids::SHAPE_RULE_VALUE.remedy());
                        }
                    }
                } else {
                    let message = format!(
                        "`{word}` is not written on a shape's line: write `{}=\"Title\"` there, or rules after a field's type, such as `email: string  {}`.",
                        words::LABEL,
                        words::REQUIRED
                    );
                    self.refuse(file, rule.span, ids::SHAPE_ATTRIBUTE, message, ids::SHAPE_ATTRIBUTE.remedy());
                    self.rules.refused.insert(shape);
                }
            }
            if let Some(info) = self.shapes.get_mut(shape) {
                info.label = label_value;
            }
        }
        let mut first = None;
        // unmetered: the shape's fields, each charged when its type was resolved
        for (index, field) in syntax.fields.iter().enumerate() {
            if field.rules.is_empty() {
                continue;
            }
            let (kept, field_label) = self.field_rules(file, shape, index, field);
            if let Some(first_rule) = kept.first() {
                first = first.or(Some(first_rule.span));
            }
            if let Some(decl) = self.shapes.get_mut(shape).and_then(|info| info.fields.get_mut(index)) {
                decl.rules = kept;
                decl.label = field_label;
            }
        }
        if let Some(at) = first {
            self.rules.ruled.push((shape, file, at));
        }
    }

    /// The rules and optional `label=` written after one field's type, judged:
    /// those that fit, in the order written.
    fn field_rules(&mut self, file: usize, shape: usize, index: usize, field: &'a syn::Field) -> (Vec<out::Rule>, Option<String>) {
        let Some(ty) = self.shapes.get(shape).and_then(|info| info.fields.get(index)).map(|decl| decl.ty.clone()) else {
            return (Vec::new(), None);
        };
        if is_poison(&ty) {
            // The type was refused, and what its rules fit is not known.
            self.rules.refused.insert(shape);
            return (Vec::new(), None);
        }
        let optional = matches!(ty, Ty::Optional(_));
        let base = match &ty {
            Ty::Optional(inner) => (**inner).clone(),
            other => other.clone(),
        };
        let name = field.name.text.as_str();
        let shown = self.show(&ty);
        let mut kept = Vec::new();
        let mut field_label: Option<String> = None;
        let mut seen_label = false;
        let mut seen: Vec<&str> = Vec::new();
        let mut least: Option<(f64, Span)> = None;
        let mut most: Option<(f64, Span)> = None;
        for rule in self.meter.each(&field.rules) {
            let word = rule.name.text.as_str();
            if word == words::LABEL {
                if seen_label {
                    let message = format!("`{word}` is written twice on `{name}`");
                    self.refuse_rule(file, shape, rule.name.span, ids::ATTRIBUTE_TWICE, message);
                    continue;
                }
                seen_label = true;
                match rule.value.as_ref().map(|v| &v.kind) {
                    Some(syn::ExprKind::Text(text)) => {
                        self.meter.charge(text.len());
                        field_label = Some(text.clone());
                    }
                    _ => {
                        let message = format!("`{word}=` takes quoted text, such as `{word}=\"Email\"`.");
                        self.refuse_rule(file, shape, rule.span, ids::SHAPE_RULE_VALUE, message);
                    }
                }
                continue;
            }
            let Some(&known) = ORDER.iter().find(|&&known| known == word) else { // unmetered: the four rules
                let message = self.not_a_rule(rule, name, &base, shape);
                self.refuse_rule(file, shape, rule.span, ids::SHAPE_ATTRIBUTE, message);
                continue;
            };
            if seen.contains(&known) {
                let message = format!("`{word}` is written twice on `{name}`");
                self.refuse_rule(file, shape, rule.name.span, ids::ATTRIBUTE_TWICE, message);
                continue;
            }
            seen.push(known);
            let written = |checker: &Self| rule.value.as_ref().and_then(|value| checker.written_at(file, value.span)).unwrap_or_default();
            match known {
                words::REQUIRED => {
                    if rule.value.is_some() {
                        let message = format!("`{word}` is written alone, with no value: `{name}: {shown}  {word}`.");
                        self.refuse_rule(file, shape, rule.span, ids::SHAPE_RULE_VALUE, message);
                    } else if !optional && !matches!(base, Ty::Text | Ty::List(_)) {
                        let message = format!(
                            "`{name}: {shown}  {word}`: {a} `{shown}` always has a value, so `{word}` can never fail. Write `{name}: {}<{shown}>  {word}` to make the person answer, or remove `{word}`.",
                            words::OPTION,
                            a = super::article(&shown)
                        );
                        self.refuse_rule(file, shape, rule.span, ids::SHAPE_RULE_TYPE, message);
                    } else {
                        kept.push(out::Rule { span: rule.span, kind: RuleKind::Required });
                    }
                }
                words::FORMAT => {
                    let value = written(self);
                    if !matches!(base, Ty::Text) {
                        let message = format!(
                            "`{word}=` checks a text, and `{name}` is {a} `{shown}`. Remove `{word}={value}`, or make the field a `{}`.",
                            words::STRING,
                            a = super::article(&shown)
                        );
                        self.refuse_rule(file, shape, rule.span, ids::SHAPE_RULE_TYPE, message);
                        continue;
                    }
                    let worded = words::FORMAT_WORDS;
                    // A rule reads no name, so a bare word is a word written
                    // without its quotes. A phone number is `"tel"`.
                    let form = match rule.value.as_ref() {
                        Some(given) => match &given.kind {
                            syn::ExprKind::Name(phone) | syn::ExprKind::Text(phone) if phone == words::PHONE_WORD => {
                                let written = if matches!(given.kind, syn::ExprKind::Name(_)) { NotMember::Bare(phone) } else { NotMember::Quoted(phone) };
                                self.attribute_not_member(file, given.span, worded, written, Some(words::TEL), true);
                                Err(NoWord::Refused)
                            }
                            _ => self.attribute_word(file, None, worded, given),
                        },
                        None => Err(NoWord::WorkedOut),
                    };
                    match form {
                        Ok(form) => {
                            let form = match form {
                                words::EMAIL => primer_plan::Format::Email,
                                words::URL => primer_plan::Format::Url,
                                // The last of its three words.
                                _ => primer_plan::Format::Tel,
                            };
                            kept.push(out::Rule { span: rule.span, kind: RuleKind::Format(form) });
                        }
                        Err(NoWord::Refused) => {
                            self.rules.refused.insert(shape);
                        }
                        Err(NoWord::WorkedOut) => {
                            let message = format!("`{word}={value}`: `{word}=` is fixed when the plan is made, and takes {}, written out in quotes.", worded.listed("or"));
                            self.refuse_rule(file, shape, rule.span, ids::SHAPE_RULE_VALUE, message);
                        }
                    }
                }
                _ => {
                    let measured = measure(&base);
                    if measured == Measure::Nothing {
                        let message = format!(
                            "`{word}=` checks a number's value, a text's length or a list's count, and `{name}` is {a} `{shown}`. Remove it.",
                            a = super::article(&shown)
                        );
                        self.refuse_rule(file, shape, rule.span, ids::SHAPE_RULE_TYPE, message);
                        continue;
                    }
                    let example = if known == words::MIN { "1" } else { "40" };
                    let value = written(self);
                    let number = match rule.value.as_ref().map(|value| &value.kind) {
                        Some(syn::ExprKind::Number(n)) => Ok(*n),
                        Some(syn::ExprKind::Negative(of)) => match of.kind {
                            syn::ExprKind::Number(n) => Ok(-n),
                            _ => Err(true),
                        },
                        Some(
                            syn::ExprKind::Name(_)
                            | syn::ExprKind::Field { .. }
                            | syn::ExprKind::Index { .. }
                            | syn::ExprKind::Call { .. }
                            | syn::ExprKind::Binary { .. }
                            | syn::ExprKind::Not(_)
                            | syn::ExprKind::If { .. }
                            | syn::ExprKind::Match { .. },
                        ) => Err(true),
                        _ => Err(false),
                    };
                    let n = match number {
                        Ok(n) => n,
                        Err(read) => {
                            let message = if read {
                                format!("`{word}={value}`: a rule's value is written out, not read. Write the number, such as `{word}={example}`.")
                            } else {
                                format!("`{word}={value}`: `{word}=` takes a number written out, such as `{word}={example}`.")
                            };
                            self.refuse_rule(file, shape, rule.span, ids::SHAPE_RULE_VALUE, message);
                            continue;
                        }
                    };
                    if measured != Measure::Value && (n.fract() != 0.0 || n < 1.0) {
                        let counts = if measured == Measure::Length { "a length in UTF-16 code units" } else { "items" };
                        let message = format!("`{word}={value}` on a `{shown}` counts {counts}, so it is a whole number of at least 1.");
                        self.refuse_rule(file, shape, rule.span, ids::SHAPE_RULE_VALUE, message);
                        continue;
                    }
                    if known == words::MIN {
                        least = Some((n, rule.span));
                        kept.push(out::Rule { span: rule.span, kind: RuleKind::Least(n) });
                    } else {
                        most = Some((n, rule.span));
                        kept.push(out::Rule { span: rule.span, kind: RuleKind::Most(n) });
                    }
                }
            }
        }
        if let (Some((low, low_at)), Some((high, high_at))) = (least, most) {
            if low > high {
                let at = Span { start: low_at.start.min(high_at.start), end: low_at.end.max(high_at.end) };
                let written = |at: Span| self.written_at(file, at).and_then(|pair| pair.split_once('=')).map(|(_, value)| value.to_string());
                let (a, b) = (written(low_at).unwrap_or_else(|| low.to_string()), written(high_at).unwrap_or_else(|| high.to_string()));
                let message = format!(
                    "`{}={a}  {}={b}`: no value is at least {a} and at most {b}. Swap them.",
                    words::MIN,
                    words::MAX
                );
                self.refuse_rule(file, shape, at, ids::SHAPE_RULE_VALUE, message);
                // unmetered: at most the two rules kept above
                kept.retain(|rule| !matches!(rule.kind, RuleKind::Least(_) | RuleKind::Most(_)));
            }
        }
        (kept, field_label)
    }

    /// What is said of a word after a field's type that is not one of
    /// the four rules (`shape.attribute`).
    fn not_a_rule(&self, rule: &syn::Rule, name: &str, base: &Ty, shape: usize) -> String {
        let word = rule.name.text.as_str();
        let rules = format!(
            "A field takes `{}`, `{}=`, `{}=` and `{}=`.",
            words::REQUIRED,
            words::MIN,
            words::MAX,
            words::FORMAT
        );
        let value = match rule.value.as_ref().map(|value| &value.kind) {
            Some(syn::ExprKind::Name(value) | syn::ExprKind::Text(value)) => Some(value.as_str()),
            _ => None,
        };
        match word {
            words::PLACEHOLDER => format!("`{word}=` goes on the `{}` that shows the field. {rules}", words::INPUT),
            words::MAXLENGTH | words::MINLENGTH => {
                let (rule_word, example) = if word == words::MAXLENGTH { (words::MAX, "40") } else { (words::MIN, "1") };
                let n = match rule.value.as_ref().map(|value| &value.kind) {
                    Some(syn::ExprKind::Number(n)) if n.fract() == 0.0 && *n >= 1.0 => n.to_string(),
                    _ => example.to_string(),
                };
                format!(
                    "On a field write `{}=` and `{}=`: `{name}: {}  {rule_word}={n}`. `{word}=` is the word on an `{}`.",
                    words::MAX,
                    words::MIN,
                    words::STRING,
                    words::INPUT
                )
            }
            words::TYPE if value.is_some_and(|value| words::FORMAT_WORDS.position(value).is_some()) => {
                format!("On a field write `{}`. `{word}=` is the word on an `{}`.", words::FORMAT_WORDS.written(value.unwrap_or_default()), words::INPUT)
            }
            words::OPTIONAL_WORD => format!("Write the type as an option: `{name}: {}<{}>`.", words::OPTION, self.show(base)),
            words::DEFAULT_WORD => {
                let shape_name = self.shapes.get(shape).map_or("", |info| info.syntax.name.text.as_str());
                format!(
                    "A field has no default. Give the state its starting value: `{} {}: {shape_name} = {shape_name}(…)`.",
                    words::STATE,
                    lowered(shape_name)
                )
            }
            words::LABEL | words::TITLE_WORD => format!("A field takes no label. {rules}"),
            _ => format!("`{word}` is not a rule. {rules}"),
        }
    }

    /// Refuses a rule written on `shape`'s field, with its kind's remedy,
    /// and keeps that the shape's rules were refused.
    fn refuse_rule(&mut self, file: usize, shape: usize, at: Span, kind: Kind, message: String) {
        self.refuse(file, at, kind, message, kind.remedy());
        self.rules.refused.insert(shape);
    }

    /// Once every shape's rules are known: the shapes with a rule on a
    /// field they read inward, as the plan's loader judges them, each
    /// holder of a judged shape judged in turn.
    pub(super) fn judge_shapes(&mut self) {
        if self.rules.ruled.is_empty() {
            return;
        }
        let mut holders: Vec<Vec<usize>> = Vec::new();
        holders.resize_with(self.shapes.len(), Vec::new); // unmetered: one for each shape, charged below
        self.meter.charge(self.shapes.len());
        for (holder, info) in self.meter.each(self.shapes.iter().enumerate()) {
            for field in self.meter.each(&info.fields) {
                if let Some(list) = held(&field.ty).and_then(|shape| holders.get_mut(shape)) {
                    list.push(holder);
                }
            }
        }
        let mut pending = Vec::new();
        for &(shape, _, _) in self.meter.each(&self.rules.ruled) {
            let ruled = self.shapes.get(shape).is_some_and(|info| info.fields.iter().any(|field| !field.rules.is_empty())); // unmetered: the fields charged above
            if ruled && self.rules.judged.insert(shape) {
                pending.push(shape);
            }
        }
        while let Some(shape) = pending.pop() {
            self.meter.charge(1);
            for &holder in self.meter.each(holders.get(shape).map_or(&[][..], Vec::as_slice)) {
                if self.rules.judged.insert(holder) {
                    pending.push(holder);
                }
            }
        }
    }

    /// `valid(<value>)`: whether a value of a shape with rules passes
    /// them.
    pub(super) fn valid(&mut self, cx: &mut Cx<'a>, span: Span, arguments: &'a [syn::Argument]) -> Expr {
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{}`", words::VALID)) {
            return super::poisoned(span);
        }
        let general = format!(
            "`{}` takes one value of a shape, such as `{}(intake)` where `{} intake: Intake`.",
            words::VALID,
            words::VALID,
            words::STATE
        );
        let [only] = arguments else { return self.refuse_read(cx, span, ids::VALID_ARGUMENT, general) };
        if only.name.is_some() {
            return self.refuse_read(cx, span, ids::VALID_ARGUMENT, general);
        }
        let value = self.expr(cx, &only.value, None);
        if is_poison(&value.ty) {
            return super::poisoned(span);
        }
        let written = self.written_at(cx.file(), only.value.span).unwrap_or_default();
        match &value.ty {
            Ty::Shape(shape) => {
                let shape = *shape;
                self.rules.read.push(shape.0);
                if self.rules.judged.contains(&shape.0) {
                    return Expr { span, ty: Ty::Boolean, kind: ExprKind::Call(Call::Valid { shape, of: Box::new(value) }) };
                }
                if self.rules.refused.contains(&shape.0) || self.incomplete_shape(shape.0) {
                    return super::poisoned(span);
                }
                let shape_name = self.shapes.get(shape.0).map_or("", |info| info.syntax.name.text.as_str());
                // The search below looks at each of the shape's fields once.
                self.meter.charge(self.shapes.get(shape.0).map_or(0, |info| info.fields.len()));
                let example = self.shapes.get(shape.0).and_then(|info| {
                    // unmetered: the shape's fields, charged above
                    let field = info.fields.iter().find(|field| matches!(field.ty, Ty::Text | Ty::List(_) | Ty::Optional(_))).or(info.fields.first())?;
                    let shown = self.show(&field.ty);
                    let shown = if matches!(field.ty, Ty::Text | Ty::List(_) | Ty::Optional(_)) {
                        shown
                    } else {
                        format!("{}{}{shown}{}", words::OPTION, words::ENUM_OPEN, words::ENUM_CLOSE)
                    };
                    Some((field.name.text.clone(), shown))
                });
                let (field, shown) = example.unwrap_or_else(|| ("name".to_string(), words::STRING.to_string()));
                let message = format!(
                    "`{}({written})`: `{shape_name}` has no rules, so this is always true. Add a rule after a field's type, such as `{field}: {shown}  {}`, or remove `{}({written})`.",
                    words::VALID,
                    words::REQUIRED,
                    words::VALID
                );
                self.refuse_read(cx, span, ids::VALID_ARGUMENT, message)
            }
            Ty::Optional(inner) if matches!(**inner, Ty::Shape(_)) => {
                let message = format!(
                    "`{written}` may be `{none}`. Take it apart first: `{} {written} {{ {case} {}(v) => {}(v), {case} {none} => {} }}`.",
                    words::MATCH,
                    words::SOME,
                    words::VALID,
                    words::FALSE,
                    case = words::CASE,
                    none = words::NONE
                );
                self.refuse_read(cx, span, ids::VALID_ARGUMENT, message)
            }
            _ => self.refuse_read(cx, span, ids::VALID_ARGUMENT, general),
        }
    }

    /// `problem(<value>.<field>)`: the first rule a field's value breaks,
    /// or `none`.
    pub(super) fn problem(&mut self, cx: &mut Cx<'a>, span: Span, arguments: &'a [syn::Argument]) -> Expr {
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{}`", words::PROBLEM)) {
            return super::poisoned(span);
        }
        let general = format!("`{}` takes one field of a shape value, such as `{}(intake.email)`.", words::PROBLEM, words::PROBLEM);
        let [only] = arguments else { return self.refuse_read(cx, span, ids::PROBLEM_ARGUMENT, general) };
        if only.name.is_some() {
            return self.refuse_read(cx, span, ids::PROBLEM_ARGUMENT, general);
        }
        let value = self.expr(cx, &only.value, None);
        if is_poison(&value.ty) {
            return super::poisoned(span);
        }
        let written = self.written_at(cx.file(), only.value.span).unwrap_or_default();
        // A field known not to be `none` where it is read is checked as
        // it is held.
        let value = match value.kind {
            ExprKind::Unwrap(inner) if matches!(inner.kind, ExprKind::Field { .. }) => *inner,
            kind => Expr { kind, ..value },
        };
        let path = spelled(&only.value).is_some();
        match &value.kind {
            ExprKind::Field { field: out::Field::Shape { shape, index }, .. } if path => {
                let (shape, index) = (*shape, *index);
                let Some(decl) = self.shapes.get(shape.0).and_then(|info| info.fields.get(index)) else { return super::poisoned(span) };
                if !decl.rules.is_empty() {
                    // The field's own rules, and no shape it holds.
                    self.rules.named.push(shape.0);
                    let ty = Ty::Optional(Box::new(Ty::Text));
                    return Expr { span, ty, kind: ExprKind::Call(Call::Problem { shape, field: index, of: Box::new(value) }) };
                }
                if self.rules.refused.contains(&shape.0) || self.incomplete_shape(shape.0) {
                    return super::poisoned(span);
                }
                let field = decl.name.text.clone();
                let message = format!(
                    "`{field}` has no rules, so `{}({written})` is always `{}`. Add a rule to `{field}`, or remove this.",
                    words::PROBLEM,
                    words::NONE
                );
                self.refuse_read(cx, span, ids::PROBLEM_ARGUMENT, message)
            }
            _ => {
                let ruled = match &value.ty {
                    Ty::Shape(shape) => {
                        // The search looks at each of the shape's fields once.
                        self.meter.charge(self.shapes.get(shape.0).map_or(0, |info| info.fields.len()));
                        // unmetered: the shape's fields, charged above
                        self.shapes.get(shape.0).and_then(|info| info.fields.iter().find(|field| !field.rules.is_empty())).map(|field| field.name.text.clone())
                    }
                    _ => None,
                };
                let message = match ruled {
                    Some(field) if path => format!(
                        "`{}({written})`: `{}` reads one field. Write `{}({written}.{field})`, or `{}({written})` for the whole value.",
                        words::PROBLEM,
                        words::PROBLEM,
                        words::PROBLEM,
                        words::VALID
                    ),
                    _ => general,
                };
                self.refuse_read(cx, span, ids::PROBLEM_ARGUMENT, message)
            }
        }
    }

    /// A comparison of `problem(…)` with a written text, by `==` or `!=`:
    /// the text is the word of a rule the field carries (`problem.rule`).
    pub(super) fn problem_compared(&mut self, file: usize, span: Span, left: &Expr, right: &Expr) {
        // The refusal is at the text written, and quotes the comparison.
        let ((shape, field), text, at) = match (&left.kind, &right.kind) {
            (ExprKind::Call(Call::Problem { shape, field, .. }), ExprKind::Text(text)) => ((shape.0, *field), text.as_str(), right.span),
            (ExprKind::Text(text), ExprKind::Call(Call::Problem { shape, field, .. })) => ((shape.0, *field), text.as_str(), left.span),
            _ => return,
        };
        // A rule of the shape was refused, so what its fields carry is not
        // known: `format=email` written bare carries no rule here, and the
        // comparison with `"format"` is not the mistake.
        if self.rules.refused.contains(&shape) {
            return;
        }
        let Some(decl) = self.shapes.get(shape).and_then(|info| info.fields.get(field)) else { return };
        // unmetered: a field carries at most one rule of each of the four
        let carried: Vec<&str> = ORDER.iter().copied().filter(|&word| decl.rules.iter().any(|rule| rule_word(rule.kind) == word)).collect();
        if carried.contains(&text) {
            return;
        }
        let name = decl.name.text.clone();
        let quoted: Vec<String> = carried.iter().map(|word| format!("`\"{word}\"`")).collect(); // unmetered: as above
        let listed = match quoted.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{} and {last}", rest.join(", ")), // unmetered: as above
            None => return,
        };
        let noun = if carried.len() == 1 { "rule" } else { "rules" };
        let nearest = match carried.as_slice() {
            [only] => Some(*only),
            many => many.iter().copied().find(|&word| near::near(text, word)), // unmetered: as above
        };
        let write = match nearest {
            Some(word) => format!("`{}(\"{word}\")`", words::SOME),
            None => "one of them".to_string(),
        };
        let compared = self.written_at(file, span).unwrap_or_default();
        let message = format!("`{compared}`: `{name}` has the {noun} {listed}. Write {write}.");
        self.refuse(file, at, ids::PROBLEM_RULE, message, ids::PROBLEM_RULE.remedy());
    }

    /// Refuses a `valid` or a `problem` with its kind's remedy, and stands
    /// in for it.
    fn refuse_read(&mut self, cx: &Cx<'a>, span: Span, kind: Kind, message: String) -> Expr {
        self.refuse(cx.file(), span, kind, message, kind.remedy());
        super::poisoned(span)
    }

    /// The last phase, when nothing else was refused: each shape with
    /// rules that nothing reads is refused at its first rule. A shape's
    /// rules are read when a `valid` or a `submit` reaches it, of the
    /// shape itself or inward through a shape that holds it, or when a
    /// `problem` names one of its own ruled fields; a `problem` never
    /// reaches inward, as the machine checks only that field's own rules.
    pub(super) fn rules_unread(&mut self) {
        if self.rules.ruled.is_empty() {
            return;
        }
        let mut reached = HashSet::default();
        let mut pending: Vec<usize> = self.meter.each(self.rules.read.iter().copied()).collect(); // each read once, charged as it goes
        while let Some(shape) = pending.pop() {
            if !self.meter.charge(1) || !reached.insert(shape) {
                continue;
            }
            let Some(info) = self.shapes.get(shape) else { continue };
            for field in self.meter.each(&info.fields) {
                pending.extend(held(&field.ty)); // unmetered: at most one, charged with its field
            }
        }
        let named: HashSet<usize> = self.meter.each(self.rules.named.iter().copied()).collect(); // each read once, charged as it goes
        let ruled = self.rules.ruled.clone(); // unmetered: one row for each shape, charged as it was kept
        for (shape, file, at) in self.meter.each(ruled) {
            if reached.contains(&shape) || named.contains(&shape) {
                continue;
            }
            let shape_name = self.shapes.get(shape).map_or(String::new(), |info| info.syntax.name.text.clone());
            let name = self.value_of(shape).unwrap_or_else(|| lowered(&shape_name));
            let message = format!(
                "`{shape_name}` has rules and nothing checks one. Write `{}({name})` where a `{shape_name}` is finished, or remove the rules.",
                words::VALID
            );
            self.refuse(file, at, ids::SHAPE_RULES_UNREAD, message, ids::SHAPE_RULES_UNREAD.remedy());
        }
    }

    /// The name of the first state, prop or parameter of an action that
    /// holds a value of `shape`, in the order components are declared.
    fn value_of(&self, shape: usize) -> Option<String> {
        let target = Ty::Shape(ShapeId(shape));
        for info in self.meter.each(&self.components) {
            for (state, ty) in self.meter.each(info.state_syntax.iter().zip(&info.state_types)) {
                if ty.as_ref() == Some(&target) {
                    return Some(state.name.text.clone());
                }
            }
            for prop in self.meter.each(&info.props) {
                if prop.ty == target {
                    return Some(prop.name.text.clone());
                }
            }
            for receives in self.meter.each(&info.receives) {
                for parameter in self.meter.each(receives) {
                    if parameter.ty == target {
                        return Some(parameter.name.text.clone());
                    }
                }
            }
        }
        None
    }
}
