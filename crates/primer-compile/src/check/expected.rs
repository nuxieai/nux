//! Why a place expects the type it does: the one value every place that
//! holds a value to a type hands the check of its fit ([`Checker::fit`]),
//! so no place is written without saying what sets its type. A value that
//! does not fit is refused with a message and a remedy worked out from it,
//! the declaration that sets the type as another place, and an edit where
//! one text is right.
//!
//! What a declaration sets is made only with the declaration's file and
//! the name it declares ([`Expected::declared`]); what a part of a value
//! expects (a list's item, a branch of an `if`, a case of a `match`, the
//! condition, list index) only from what the value's place expects
//! ([`Expected::within`]), which adds the part to its path and keeps its
//! declaration. So a value refused anywhere in a declared place names the
//! declaration, and the message names the type expected at the value's
//! path. No fix proposes changing a declaration: a declaration set to
//! another type may refuse the program elsewhere, at another value of it.
//!
//! A value is typed against what its place hands it ([`Want`]): a type
//! the place requires, with its reason ([`Need`]), which a value that
//! does not fit is refused against; or a type handed on only to help
//! typing ([`Want::Hint`]), which carries no reason, so nothing can be
//! refused against it.
//!
//! The words of each case are in one match with no arm for "anything
//! else", so a new case is written into it.
//!
//! Nothing here is built unless a value is refused: the accept path only
//! carries the value along.

use super::Checker;
use super::expr::Callee;
use super::types::bare;
use crate::checked::Ty;
use crate::refusals::{Edit, Remedy, Seen, Written};
use crate::syntax::{self as syn, Span};
use crate::words;

/// Which condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Condition {
    /// `if` on a line of an action.
    Step,
    /// `c ? a : b`.
    Value,
    /// `if` on a line of a view.
    View,
    Not,
    And,
    Or,
    /// A task's `when`.
    When,
    /// `disabled=` on a control.
    Disabled,
    /// `checked=` on a radio.
    Checked,
    /// A resource's `when`, which says whether it asks its source.
    Asked,
    /// A `to` line's `when=` in an `animator`.
    Move,
}

/// Which operator or form needs a value that is not `none`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Operand {
    /// A leading `-`.
    Negative,
    /// A template's `${ }`.
    Template,
}

/// Why a place expects its type when no declaration sets it.
#[derive(Debug, Clone, Copy)]
pub(super) enum Plain {
    /// A condition.
    Condition(Condition),
    /// What `[ ]` reads a list at.
    ListIndex,
    /// What `[ ]` reads a map by: a value of its key enum.
    MapKey,
    /// The words a `label` gives a screen reader.
    Label,
    /// What `role=` says an element is to a screen reader.
    Role,
    /// An element's content, on the tag named: a `string`.
    Content(&'static str),
    /// A value a test gives for what the host answers, read from no
    /// resource.
    Given,
    /// A value read where an operator or a template needs one that is not
    /// `none`.
    Operand(Operand),
    /// A place whose declaration was refused: its type is refused too, so
    /// nothing is held to it.
    Refused,
    /// What a `for` in a view shows a row for each item of: a list.
    ForList,
    /// The preset argument of a `haptic` action line: a preset `string` or `enum`.
    HapticPreset,
    /// The `intensity=` argument of a `haptic` action line: a `number` in `0..=1`.
    HapticIntensity,
    /// The value argument of a bounded collection helper (`contains`, `remove`).
    CollectionValue(&'static str),
}

/// What a declaration sets, said with the name it declares
/// ([`Expected::declared`]).
#[derive(Debug, Clone, Copy)]
pub(super) enum Set<'a> {
    /// A state: its start, or a line that writes it.
    State,
    /// A parameter of a function or a send.
    Parameter(Callee),
    /// A value an action receives.
    Receives { action: &'a str },
    /// A value an action prop is run with: the prop, declared
    /// `action(…)`.
    ActionProp,
    /// A prop a route's row gives.
    Prop { component: &'a str },
    /// A field of a shape written out.
    Field { shape: &'a str },
    /// A function's body: the type it gives.
    Returns,
    /// A value a test gives for a resource it reads.
    Resource,
    /// A field of the answer a test gives a send: the send, by name.
    Answer { send: &'a str },
    /// A field of a send that `expect sent` compares: the send, by name.
    Sent { send: &'a str },
    /// A parameter of a send with an answer type that `expect called`
    /// compares: the send, by name.
    Called { ext: &'a str },
    /// The value `expect state` says what it reads holds: the read, as
    /// written.
    Expect { read: &'a syn::Expr },
}

/// A part of a value, held to the type the value's place sets for it
/// ([`Expected::within`]). A field of a shape written out is not one: the
/// field's own declaration sets its type.
pub(super) use crate::refusals::PathPart as Part;

/// The parts from a declared place down to a value, outermost first: each
/// part in three bits, the last in the lowest, and the count. Past
/// [`Path::HELD`] parts only the count of items grows, which is all a
/// message reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Path {
    parts: u64,
    len: u32,
    items: u32,
}

impl Path {
    const HELD: u32 = 21;

    const fn code(part: Part) -> u64 {
        match part {
            Part::Item => 1,
            Part::Branch => 2,
            Part::Case => 3,
        }
    }

    const fn with(self, part: Part) -> Self {
        let parts = if self.len < Self::HELD { (self.parts << 3) | Self::code(part) } else { self.parts };
        let items = if matches!(part, Part::Item) { self.items.saturating_add(1) } else { self.items };
        Self { parts, len: self.len.saturating_add(1), items }
    }

    /// The parts held, outermost first.
    fn parts(self) -> impl Iterator<Item = Part> {
        let held = self.len.min(Self::HELD);
        (0..held).rev().filter_map(move |at| match (self.parts >> (3 * at)) & 7 {
            1 => Some(Part::Item),
            2 => Some(Part::Branch),
            3 => Some(Part::Case),
            _ => None,
        })
    }
}

#[derive(Debug, Clone, Copy)]
enum Why<'a> {
    Plain(Plain),
    Set(Set<'a>),
}

/// The declaration that sets a type: its file, and the name it declares.
#[derive(Debug, Clone, Copy)]
struct Declaration<'a> {
    file: usize,
    name: &'a syn::Name,
}

/// What a place expects, why, and where the declaration that sets it is.
/// What a declaration sets is made only with that declaration
/// ([`Self::declared`]), and what a part of a value expects only from what
/// the value's place expects ([`Self::within`]), which keeps its
/// declaration: so a value refused anywhere inside a declared place names
/// that declaration.
#[derive(Debug, Clone, Copy)]
pub(super) struct Expected<'a> {
    why: Why<'a>,
    declared: Option<Declaration<'a>>,
    path: Path,
}

impl<'a> Expected<'a> {
    /// What a place expects for a reason no declaration sets.
    pub(super) const fn by(plain: Plain) -> Self {
        Self { why: Why::Plain(plain), declared: None, path: Path { parts: 0, len: 0, items: 0 } }
    }

    /// What the declaration of `name`, in `file`, sets.
    pub(super) const fn declared(set: Set<'a>, file: usize, name: &'a syn::Name) -> Self {
        Self { why: Why::Set(set), declared: Some(Declaration { file, name }), path: Path { parts: 0, len: 0, items: 0 } }
    }

    /// What `part` of a value expects, where the value's place expects
    /// `self`: the same reason and declaration, and the path one part
    /// longer.
    pub(super) const fn within(self, part: Part) -> Self {
        Self { path: self.path.with(part), ..self }
    }

    /// The parts from the declared place down to the value, outermost
    /// first.
    pub(super) fn path(&self) -> impl Iterator<Item = Part> {
        self.path.parts()
    }

    /// The declaration that sets it: its file and the name it declares.
    pub(super) fn declaration(&self) -> Option<(usize, &'a syn::Name)> {
        self.declared.map(|declared| (declared.file, declared.name))
    }

    /// Whether the place takes a plain value where its type is an option,
    /// lifting `T` to `some(T)`: every declared value-supply site (`props`,
    /// `shape` fields, `fn`/`source`/`send`/`action`/`operation` arguments &
    /// returns, `state` initializers, action assignments, and test fixtures).
    /// Equality comparisons (`option == T`) and untyped `agree()` sites
    /// remain strict (`option.value_needed`).
    pub(super) fn takes_plain(&self, _shipped: &dyn Fn(usize) -> bool) -> bool {
        matches!(self.why, Why::Set(_) | Why::Plain(Plain::Given | Plain::CollectionValue(_)))
    }
}

/// A type a place requires of the value written there, and why: a value
/// that does not fit it is refused, and the refusal says what is expected
/// from `expected`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Need<'w, 'a> {
    pub ty: &'w Ty,
    pub expected: Expected<'a>,
}

impl<'w, 'a> Need<'w, 'a> {
    pub(super) const fn new(ty: &'w Ty, expected: Expected<'a>) -> Self {
        Self { ty, expected }
    }

    /// What `part` of the value needs: the same type, the path one part
    /// longer.
    pub(super) const fn within(self, part: Part) -> Self {
        Self { ty: self.ty, expected: self.expected.within(part) }
    }
}

/// What a value is typed against: a type its place requires ([`Need`]),
/// or a type handed on only to help typing a value that takes its type
/// from its place (`none`, `[]`, an enum value two enums share). A hint
/// has no reason, so no refusal can be made against it: a part of the
/// value that does not fit it is refused, if at all, by the rule of the
/// form around it, against the type that form needs.
#[derive(Debug, Clone, Copy)]
pub(super) enum Want<'w, 'a> {
    Need(Need<'w, 'a>),
    /// A type hint in a strict comparison or untyped agreement context where
    /// plain values do not lift to `option<T>` (so enum typo fixes must keep
    /// `some("…")`).
    StrictHint(&'w Ty),
    /// A type hint where plain values lift cleanly to `option<T>` (e.g. `??`).
    Hint(&'w Ty),
}

impl<'w, 'a> Want<'w, 'a> {
    pub(super) const fn new(ty: &'w Ty, expected: Expected<'a>) -> Self {
        Self::Need(Need::new(ty, expected))
    }

    /// The type, to type the value with.
    pub(super) const fn ty(&self) -> &'w Ty {
        match self {
            Self::Need(need) => need.ty,
            Self::StrictHint(ty) | Self::Hint(ty) => ty,
        }
    }

    /// The same type, as a hint: what a form hands a part whose type is
    /// not the form's own.
    pub(super) const fn hint(self) -> Self {
        match self {
            Self::StrictHint(ty) => Self::StrictHint(ty),
            Self::Need(need) => Self::Hint(need.ty),
            Self::Hint(ty) => Self::Hint(ty),
        }
    }
}

/// What a refusal of a value that does not fit carries, worked out from
/// its [`Expected`].
pub(super) struct Refused {
    pub message: String,
    pub fix: Remedy,
    pub also: Option<Seen>,
    pub write: Option<Edit>,
    /// The parts from the declared place down to the value.
    pub path: Vec<Part>,
}

impl Condition {
    /// What asks the condition, for a message.
    fn asker(self) -> String {
        match self {
            Self::Step | Self::View => format!("an `{}`", words::IF),
            Self::Value => format!("`{}`", words::OPTIONAL),
            Self::Not => format!("`{}`", words::NOT),
            Self::And => format!("`{}`", words::AND),
            Self::Or => format!("`{}`", words::OR),
            Self::When => format!("a task's `{}`", words::WHEN),
            Self::Disabled => format!("`{}`", words::DISABLED),
            Self::Checked => format!("`{}`", words::CHECKED),
            Self::Asked => format!("a `{}`'s `{}`", words::RESOURCE, words::WHEN),
            Self::Move => format!("a `{}` line's `{}=`", words::MOVE_TO, words::MOVE_WHEN),
        }
    }
}

impl<'a> Checker<'a> {
    /// The refusal of a value of type `got`, written in `file` as
    /// `written` when the place has the text, where `expected` needs a
    /// `want`. `maybe` is
    /// true when the value fits but for being `none`. `quoted` is true
    /// when the value is written inside a template's part, where no edit
    /// can write a template.
    pub(super) fn expected(&self, expected: &Expected<'a>, want: &Ty, got: &Ty, file: usize, written: Option<&syn::Expr>, maybe: bool, quoted: bool) -> Refused {
        let want_shown = self.show(want);
        let got_shown = self.show(got);
        let (a_want, a_got) = (super::article(&want_shown), super::article(&got_shown));
        // The name the declaration declares, and a callee's, read only
        // here, once a value is refused.
        let name = expected.declared.map_or("", |declared| declared.name.text.as_str());
        let callee = |callee: Callee| self.callee_name(callee);
        // A value inside one or more lists: each item of what the
        // declaration sets, down the path, is a `want`.
        let items = expected.path.items;
        let item = items > 0;
        let owner = match expected.why {
            Why::Set(Set::Expect { read }) => format!("`{}`", held_spelled(read)),
            Why::Set(Set::Returns) => format!("what `{name}` gives"),
            Why::Set(Set::Resource) | Why::Plain(_) => "this value".to_string(),
            Why::Set(Set::State | Set::Parameter(_) | Set::Receives { .. } | Set::ActionProp | Set::Prop { .. } | Set::Field { .. } | Set::Answer { .. } | Set::Sent { .. } | Set::Called { .. }) => {
                format!("`{name}`")
            }
        };
        let subject = || {
            let mut subject = "each item of ".to_string();
            // unmetered: at most `Path::HELD` words
            for _ in 1..items.min(Path::HELD) {
                subject.push_str("an item of ");
            }
            subject.push_str(&owner);
            subject
        };
        let needs = match expected.why {
            _ if item => format!("{} is {a_want} `{want_shown}`", subject()),
            Why::Set(Set::State) => format!("`{name}` holds {a_want} `{want_shown}`"),
            Why::Set(Set::Parameter(of)) => format!("`{}` takes `{name}` as {a_want} `{want_shown}`", callee(of)),
            Why::Set(Set::Receives { action }) => format!("`{action}` receives `{name}` as {a_want} `{want_shown}`"),
            Why::Set(Set::ActionProp) => format!("`{name}` is run with {a_want} `{want_shown}` here"),
            Why::Set(Set::Prop { component }) => format!("`{component}` takes `{name}` as {a_want} `{want_shown}`"),
            Why::Set(Set::Field { shape }) => format!("`{shape}` holds `{name}` as {a_want} `{want_shown}`"),
            Why::Set(Set::Returns) => format!("`{name}` gives {a_want} `{want_shown}`"),
            Why::Set(Set::Resource) | Why::Plain(Plain::Given) => format!("the program reads this as {a_want} `{want_shown}`"),
            Why::Set(Set::Answer { send }) => format!("`{send}` gives `{name}` as {a_want} `{want_shown}`"),
            Why::Set(Set::Sent { send }) => format!("`{send}` carries `{name}` as {a_want} `{want_shown}`"),
            Why::Set(Set::Called { ext }) => format!("`{ext}` takes `{name}` as {a_want} `{want_shown}`"),
            Why::Set(Set::Expect { read }) => format!("`{}` holds {a_want} `{want_shown}`", held_spelled(read)),
            Why::Plain(Plain::Condition(condition)) => format!("{} asks a `{}`", condition.asker(), words::BOOLEAN),
            Why::Plain(Plain::ListIndex) => format!("a list is read at a `{}`, a position from 0", words::NUMBER),
            Why::Plain(Plain::MapKey) => format!("this map is read by a value of `{want_shown}`"),
            Why::Plain(Plain::Label) => format!("`{}` takes the words a screen reader says as a `{}`", words::LABEL, words::STRING),
            Why::Plain(Plain::Role) => format!("`{}` takes one of {}", words::ROLE, words::ROLE_WORDS.listed("and")),
            Why::Plain(Plain::Content(tag)) => format!("`{tag}` takes its content as a `{}`", words::STRING),
            Why::Plain(Plain::Operand(Operand::Negative)) => format!("`-` goes before {a_want} `{want_shown}`"),
            Why::Plain(Plain::Operand(Operand::Template)) => "a template shows a value".to_string(),
            Why::Plain(Plain::Refused) => format!("this place holds {a_want} `{want_shown}`"),
            Why::Plain(Plain::ForList) => format!("a `{}` shows a row for each item of a list, such as {a_want} `{want_shown}`", words::FOR),
            Why::Plain(Plain::HapticPreset) => format!("`{}` takes a preset `{}` (or an `enum` of valid presets)", words::HAPTIC, words::STRING),
            Why::Plain(Plain::HapticIntensity) => format!("`{}=` takes a `{}` from `0` to `1`", words::INTENSITY, words::NUMBER),
            Why::Plain(Plain::CollectionValue(name)) => format!("`{name}` takes {a_want} `{want_shown}` matching the list's items"),
        };
        let condition = matches!(expected.why, Why::Plain(Plain::Condition(_))) && !item;
        let atomic = written.filter(|written| atomic(written));
        let spelled = written.and_then(spelled);
        if maybe {
            let message = format!("{needs}, and this may be `{}`", words::NONE);
            let fix = match (condition, spelled.as_ref()) {
                (true, _) => Remedy::one_of(
                    Written::MaybeCondition,
                    &format!("Say what `{}` means here: ", words::NONE),
                    &[
                        format!("`x == {}({})` is false when it is `{none}`", words::SOME, words::TRUE, none = words::NONE),
                        format!("`x == {none} {} x == {}({})` is true when it is `{none}`", words::OR, words::SOME, words::TRUE, none = words::NONE),
                    ],
                    ".",
                ),
                (false, Some(spelled)) => Remedy::one_of(
                    Written::MaybeSpelled,
                    "",
                    &[
                        format!(
                            "write `{chooser} {spelled} {{ {case} {some}(v) => v, {case} {none} => … }}` with the `{want_shown}` to use when it is `{none}`",
                            chooser = words::MATCH,
                            case = words::CASE,
                            some = words::SOME,
                            none = words::NONE
                        ),
                        format!(
                            "take it apart with `{} {spelled}` and `{} {}(v)` on their own lines",
                            words::MATCH,
                            words::CASE,
                            words::SOME
                        ),
                    ],
                    ".",
                ),
                (false, None) => Remedy::written(
                    Written::MaybeUnspelled,
                    format!(
                        "Take it apart with `{}`, and give the `{want_shown}` to use in `{} {}`.",
                        words::MATCH,
                        words::CASE,
                        words::NONE
                    ),
                ),
            };
            return Refused { message, fix, also: self.declared_also(expected), write: None, path: expected.path().collect() };
        }
        let message = format!("{needs}, and this is {a_got} `{got_shown}`");
        let mut write = None;
        let fix = if matches!(bare(want), Ty::Text) && matches!(got, Ty::Number) {
            // The template that shows the value, the whole of it as the
            // author wrote it ([`Self::as_written`]), written in its place,
            // when it reads back as that value ([`Self::template_of`]).
            // Text inside a template's part cannot hold a template, and
            // nothing else writes a number as text, so there it has no
            // edit. Where the place wants `option<string>` and takes no
            // plain value, wrap the template in `some(…)`.
            let wrap = self.needs_some(want, expected);
            let shown = written.filter(|_| !quoted).and_then(|written| self.as_written(file, written.span));
            let template = shown.and_then(|(at, shown)| Some((at, self.template_of(shown)?)));
            let template = match template {
                Some((at, template)) => {
                    let text = if wrap { format!("{}({template})", words::SOME) } else { template };
                    write = Some(Edit { at, text: text.clone() });
                    format!("`` {text} ``")
                }
                None if wrap => format!("`` {}(`${{…}}`) ``, the `{}` written in `${{ }}`", words::SOME, words::NUMBER),
                None => format!("`` `${{…}}` ``, the `{}` written in `${{ }}`", words::NUMBER),
            };
            Remedy::written(Written::NumberAsText, format!("Show the number as text with a template: {template}."))
        } else if item {
            Remedy::written(Written::ItemOf, format!("Write {a_want} `{want_shown}` here: {} is one.", subject()))
        } else {
            match expected.why {
                Why::Plain(Plain::Condition(_)) => {
                    // A condition asks a value against its type's empty
                    // value.
                    let empty = match got {
                        Ty::Optional(_) => Some(words::NONE),
                        Ty::Number => Some("0"),
                        Ty::Text => Some("\"\""),
                        _ => None,
                    };
                    if let (Some(empty), Some(written)) = (empty, atomic) {
                        write = Some(Edit { at: Span::new(written.span.end, written.span.end), text: format!(" != {empty}") });
                    }
                    // Any two values of one type are compared with `!=` and
                    // `==`; only numbers, durations and moments are ordered.
                    let mut ways = vec!["`!= …`".to_string(), "`== …`".to_string()];
                    if matches!(got, Ty::Number | Ty::Duration | Ty::Moment) {
                        ways.push("`> …`".to_string());
                    }
                    Remedy::one_of(Written::ConditionCompare, &format!("Ask a `{}` here: compare the `{got_shown}` with a value with ", words::BOOLEAN), &ways, ".")
                }
                Why::Set(Set::State) => Remedy::written(Written::SetState, format!("Give `{name}` {a_want} `{want_shown}` here.")),
                Why::Set(Set::Parameter(of))
                    if matches!(of, Callee::Send(send) if self.is_shipped(send, crate::library::UNSET_CUSTOMER))
                        && matches!(bare(want), Ty::List(inner) if matches!(**inner, Ty::Text))
                        && matches!(got, Ty::Text) =>
                {
                    let wrapped = written
                        .and_then(|expr| self.written_at(file, expr.span).map(|text| (expr.span, text)))
                        .filter(|(_, text)| !text.contains('\n'));
                    let list = match wrapped {
                        Some((at, text)) => {
                            let text = format!("[{text}]");
                            write = Some(Edit { at, text: text.clone() });
                            text
                        }
                        None => "[…]".to_string(),
                    };
                    Remedy::written(Written::UnsetCustomerList, format!("Put the name in a list: `{}({list})`.", callee(of)))
                }
                Why::Set(Set::Parameter(of)) => Remedy::written(Written::SetParameter, format!("Hand `{}` {a_want} `{want_shown}` for `{name}`.", callee(of))),
                Why::Set(Set::Receives { action }) => Remedy::written(Written::SetReceives, format!("Hand `{action}` {a_want} `{want_shown}` here.")),
                Why::Set(Set::ActionProp) => Remedy::written(Written::SetActionProp, format!("Hand `{name}` {a_want} `{want_shown}` here.")),
                Why::Set(Set::Prop { .. }) => Remedy::written(Written::SetProp, format!("Give `{name}` {a_want} `{want_shown}`.")),
                Why::Set(Set::Field { .. }) => Remedy::written(Written::SetField, format!("Give `{name}` {a_want} `{want_shown}`.")),
                Why::Set(Set::Returns) => Remedy::written(Written::SetReturns, format!("Give {a_want} `{want_shown}` from the body of `{name}`.")),
                Why::Set(Set::Resource) => Remedy::written(Written::SetResource, format!("Give {a_want} `{want_shown}` here, the type the program reads it as.")),
                Why::Plain(Plain::Given) => Remedy::written(Written::PlainGiven, format!("Give {a_want} `{want_shown}` here, the type the program reads it as.")),
                Why::Set(Set::Answer { .. }) => Remedy::written(Written::SetAnswer, format!("Answer `{name}` with {a_want} `{want_shown}`.")),
                Why::Set(Set::Sent { send }) => Remedy::written(Written::SetSent, format!("Compare `{name}` with {a_want} `{want_shown}`, as `{send}` carries it.")),
                Why::Set(Set::Called { ext }) => Remedy::written(Written::SetCalled, format!("Compare `{name}` with {a_want} `{want_shown}`, as `{ext}` takes it.")),
                Why::Set(Set::Expect { read }) => Remedy::written(
                    Written::SetExpect,
                    format!("Write after `==` the `{want_shown}` that `{}` should hold, written out.", held_spelled(read)),
                ),
                Why::Plain(Plain::ListIndex) => Remedy::written(Written::PlainListIndex, format!("Read the list at a `{}`: `xs.{}(0)` is its first item.", words::NUMBER, words::AT)),
                Why::Plain(Plain::MapKey) => Remedy::written(Written::PlainMapKey, format!("Read this map by a value of `{want_shown}`, written in `[ ]`.")),
                Why::Plain(Plain::Label) => Remedy::written(Written::PlainLabel, format!("Give `{0}` its words as text: `{0}=\"Close\"`.", words::LABEL)),
                // A role written bare is the name in reach it reads.
                Why::Plain(Plain::Role) => match written.map(|written| &written.kind) {
                    Some(syn::ExprKind::Name(name)) if words::ROLE_WORDS.position(name).is_some() => Self::attribute_names_value(words::ROLE_WORDS, name),
                    _ => Remedy::written(Written::PlainRole, format!("Give `{}` one of the roles, such as `{}`.", words::ROLE, words::ROLE_WORDS.written("group"))),
                },
                Why::Plain(Plain::Content(tag)) => self.content_fix(tag, got, spelled.as_deref()),
                Why::Plain(Plain::Operand(_)) => Remedy::written(Written::PlainOperand, format!("Write {a_want} `{want_shown}` here.")),
                Why::Plain(Plain::Refused) => Remedy::written(Written::PlainRefused, format!("Write {a_want} `{want_shown}` here.")),
                Why::Plain(Plain::ForList) => {
                    Remedy::written(Written::PlainForList, format!("Write a list after `{}`, such as a prop of type `{want_shown}`.", words::IN))
                }
                Why::Plain(Plain::HapticPreset) => {
                    Remedy::written(Written::PlainOperand, format!("Write a built-in haptic preset string (such as `\"selection\"`) after `{}`.", words::HAPTIC))
                }
                Why::Plain(Plain::HapticIntensity) => {
                    Remedy::written(Written::PlainOperand, format!("Write a number between `0` and `1` after `{}=`.", words::INTENSITY))
                }
                Why::Plain(Plain::CollectionValue(name)) => {
                    Remedy::of_form(format!("Hand `{name}` {a_want} `{want_shown}` matching the list's items."))
                }
            }
        };
        Refused { message, fix, also: self.declared_also(expected), write, path: expected.path().collect() }
    }

    /// The template that shows `shown`, a value's text, written in `${ }`,
    /// when it reads back through the reader of the source as a template
    /// of one part that is the value `shown` reads as alone: the edit that
    /// writes it then shows exactly the value written, which a template
    /// takes, and changes nothing else of the program. The two are read
    /// with the value at the same place, so they are compared whole. None
    /// when it reads as anything else, or not at all. Charges the meter
    /// for both readings.
    fn template_of(&self, shown: &str) -> Option<String> {
        let opened = format!("{}{}{}", words::TEMPLATE, words::TEMPLATE_VALUE, words::TEMPLATE_VALUE_OPEN);
        let template = format!("{opened}{shown}{}{}", words::TEMPLATE_VALUE_CLOSE, words::TEMPLATE);
        if !self.meter.charge(template.len().saturating_add(shown.len())) {
            return None;
        }
        let read = |text: &str, start: syn::Pos| {
            crate::expr::Cursor::of(text, start).and_then(|mut cursor| {
                let value = cursor.expression()?;
                cursor.finish()?;
                Ok(value)
            })
        };
        let column = u32::try_from(opened.chars().count()).ok()?.saturating_add(1);
        let whole = read(&template, syn::Pos::new(1, 1)).ok()?;
        let alone = read(shown, syn::Pos::new(1, column)).ok()?;
        let syn::ExprKind::Template(parts) = whole.kind else { return None };
        (parts == [syn::TemplatePart::Value(alone)]).then_some(template)
    }

    /// A value written at `at` in `file`, as the author wrote it, for a
    /// template to hold: its text, and the place it takes with the brackets
    /// around it on its line, which the template stands in for. None when
    /// it is written over more than one line, or its file's text is not at
    /// hand. Charges the meter for its line.
    fn as_written(&self, file: usize, at: Span) -> Option<(Span, &'a str)> {
        let info = self.files.get(file)?;
        if at.start.line != at.end.line {
            return None;
        }
        let from = *info.lines.get(usize::try_from(at.start.line).ok()?.checked_sub(1)?)?;
        let line = info.text.get(from..)?.split('\n').next()?;
        self.meter.charge(line.len());
        let chars: Vec<(usize, char)> = line.char_indices().collect(); // unmetered: the line charged above
        let byte = |index: usize| if index == chars.len() { Some(line.len()) } else { chars.get(index).map(|(byte, _)| *byte) };
        let (mut start, mut end) = (usize::try_from(at.start.column).ok()?.checked_sub(1)?, usize::try_from(at.end.column).ok()?.checked_sub(1)?);
        let shown = line.get(byte(start)?..byte(end)?)?;
        if shown.is_empty() {
            return None;
        }
        // The brackets the value is written in, which the template needs
        // no longer: each pair around it, on its line. A bracket straight
        // after a name or a closing bracket is a call's, and stays.
        let call = |open: usize| open.checked_sub(1).and_then(|before| chars.get(before)).is_some_and(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '-' | ')' | ']'));
        loop {
            let open = chars.get(..start).and_then(|before| before.iter().rposition(|(_, c)| *c != ' ' && *c != '\t')); // unmetered: the line charged above
            let close = chars.get(end..).and_then(|after| after.iter().position(|(_, c)| *c != ' ' && *c != '\t')).map(|at| at.saturating_add(end)); // unmetered: as above
            match (open, close) {
                (Some(open), Some(close)) if chars.get(open).is_some_and(|(_, c)| *c == '(') && !call(open) && chars.get(close).is_some_and(|(_, c)| *c == ')') => {
                    start = open;
                    end = close.saturating_add(1);
                }
                _ => break,
            }
        }
        let column = |index: usize| u32::try_from(index.saturating_add(1)).ok();
        let at = Span::new(syn::Pos::new(at.start.line, column(start)?), syn::Pos::new(at.end.line, column(end)?));
        Some((at, shown))
    }

    /// The remedy for an element's content of the type `got`, written as
    /// `spelled` when it is a name or a field, that is neither a `string`
    /// nor a number: the words in quotes, or words worked out from it. A
    /// yes or no chooses between words with `?` and `:`, as a template
    /// takes none; anything else shows a `string` or a number it holds in a
    /// template. An enum's value is shown as its text, so never reaches
    /// here.
    fn content_fix(&self, tag: &str, got: &Ty, spelled: Option<&str>) -> Remedy {
        let quoted = format!("the words to show in quotes, `{tag} \"…\"`");
        let named = spelled.unwrap_or(words::REST);
        let worked = match got {
            Ty::Boolean => format!("words chosen by it, `({named} {} \"…\" {} \"…\")`", words::OPTIONAL, words::COLON),
            Ty::Enum(_)
            | Ty::Number
            | Ty::Text
            | Ty::Duration
            | Ty::Moment
            | Ty::Shape(_)
            | Ty::TaggedEnum(_)
            | Ty::List(_)
            | Ty::Map { .. }
            | Ty::Optional(_)
            | Ty::Action(_)
            | Ty::Router
            | Ty::Place
            | Ty::Entry
            | Ty::Params
            | Ty::Stated
            | Ty::Refused => format!("a `{}` or a `{}` it holds, shown in a template, `` `${{…}}` ``", words::STRING, words::NUMBER),
        };
        Remedy::one_of(Written::PlainContent, "Give it a `string`: ", &[quoted, worked], ".")
    }

    /// The declaration that sets what a place expects, as another place.
    pub(super) fn declared_also(&self, expected: &Expected<'a>) -> Option<Seen> {
        let declared = expected.declared?;
        Some(Seen { file: declared.file, at: declared.name.span, note: format!("`{}` is declared here", declared.name.text) })
    }
}

/// Whether an expression binds tighter than a comparison as written, so
/// text after it extends it alone: a name, a field, an index or a call.
fn atomic(expr: &syn::Expr) -> bool {
    matches!(expr.kind, syn::ExprKind::Name(_) | syn::ExprKind::Field { .. } | syn::ExprKind::Index { .. } | syn::ExprKind::Call { .. })
}

/// What `expect state` reads, written out again: its name, then each
/// field and key, a text key in quotes, and any other key as `…`.
pub(super) fn held_spelled(read: &syn::Expr) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut at = read;
    loop {
        match &at.kind {
            syn::ExprKind::Field { of, name, .. } => {
                parts.push(format!(".{}", name.text));
                at = of;
            }
            syn::ExprKind::Index { of, index, .. } => {
                let key = match &index.kind {
                    syn::ExprKind::Name(name) => name.clone(),
                    syn::ExprKind::Number(number) => number.to_string(),
                    syn::ExprKind::Text(text) => words::quoted(text).unwrap_or_else(|| words::REST.to_string()),
                    _ => words::REST.to_string(),
                };
                parts.push(format!("[{key}]"));
                at = of;
            }
            syn::ExprKind::Name(name) => {
                parts.push(name.clone());
                break;
            }
            _ => {
                parts.push(words::REST.to_string());
                break;
            }
        }
    }
    parts.iter().rev().map(String::as_str).collect() // unmetered: a read the reader holds to its levels
}

/// A name, or a chain of fields read from one, written out again: the
/// text the author wrote, but for spaces.
pub(super) fn spelled(expr: &syn::Expr) -> Option<String> {
    match &expr.kind {
        syn::ExprKind::Name(name) => Some(name.clone()),
        syn::ExprKind::Field { of, name, optional: false } => {
            let mut text = spelled(of)?;
            text.push_str(words::DOT);
            text.push_str(&name.text);
            Some(text)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path keeps every part in order, outermost first, and counts the
    /// items; past the parts it holds, it counts on.
    #[test]
    fn parts_compose_into_a_path() {
        let parts = [Part::Item, Part::Branch, Part::Item, Part::Case, Part::Branch];
        let mut expected = Expected::by(Plain::Given);
        for part in parts {
            expected = expected.within(part);
        }
        assert_eq!(expected.path().collect::<Vec<_>>(), parts);
        assert_eq!(expected.path.items, 2);
        let mut long = Expected::by(Plain::Given);
        for _ in 0..40 {
            long = long.within(Part::Item);
        }
        assert_eq!(long.path().count(), Path::HELD as usize);
        assert_eq!(long.path.items, 40);
    }
}
