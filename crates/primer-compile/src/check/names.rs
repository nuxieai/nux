//! PROVISIONAL, UNIV-6445: the words of the language, and the one rule
//! that keeps every name apart from them.
//!
//! A name lives in one of two namespaces, told apart by where it is
//! written, which the reader already knows:
//!
//! - **Types**: after `:` in a field, a prop, a parameter, a state or what
//!   a function gives, and inside `[]`, `?`, `map(…)` and `action(…)`.
//!   There the type words ([`TYPE_WORDS`]) always mean themselves, and a
//!   declared type is an enum or a shape, found by [`Checker::find`] in
//!   [`Space::Type`](super::expr::Space::Type).
//! - **Values and lines**: everywhere else. There the value words
//!   ([`VALUE_WORDS`], and the words the reader gives a meaning:
//!   [`READER_WORDS`]) always mean themselves, and a declared name is found
//!   by [`Checker::find`] among the declared names only.
//!
//! So no word is in any scope, and none can be hidden: nothing may be
//! named a word of the namespace it lives in ([`Checker::not_reserved`],
//! `name.reserved`). A prop or a state named `duration`, `name`, `action`
//! or `map` is a value's name, and type words are not values, so it is
//! fine. An enum or a shape lives in both: it is a type, and it is also
//! written where a value is (an enum's values, a shape written out), so
//! it takes neither kind of word, nor `enum`, which declares one. A shape's field, a named
//! argument and a prop being filled are reached by `.` or `=` in their
//! owner's own names, so they take any name.
//!
//! `pending`, `failed` and `failure` are no words: each is the language's
//! own only where it is called with a mutation and nothing called so is
//! in reach, so a value may be named one (`PurchaseStatus`'s `pending`
//! and `failed`, a state `failed`). A member named like a value of an
//! enum hides that value where the member is in reach
//! (`enum.value_hidden`).
//!
//! The name of a send with an answer type is also the first word of the
//! step of a test that answers it (`purchase answers status="completed"`),
//! so it takes no word a step begins with either ([`begins_a_step`]). No
//! other step begins with a name the program declares.

use super::{Checker, Cx, Item, Site};
use crate::refusals as ids;
use crate::syntax as syn;
use crate::words;

/// A word that means itself where a type is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TypeWord {
    Number,
    Boolean,
    String,
    Duration,
    Moment,
    /// `action` and `action(T)`, which the reader reads as one.
    Action,
    /// `map(K, V)`, which the reader reads as one.
    Map,
}

/// A word that means itself where a value or a line is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ValueWord {
    /// The request `exit`.
    Exit,
    /// `since(moment)` and `since(fact)`.
    Since,
    /// The fact `here`.
    Here,
}

impl ValueWord {
    /// Whether it is a request a line runs.
    pub(super) fn is_request(self) -> bool {
        self == Self::Exit
    }

    /// What it is, for a refusal that names it: "a request".
    pub(super) fn what(self) -> &'static str {
        match self {
            Self::Exit => "a request",
            Self::Since => "the call that gives how long ago a moment was",
            Self::Here => "the fact `here`",
        }
    }
}

/// Each type word's spelling.
pub(super) const TYPE_WORDS: &[(&str, TypeWord)] = &[
    (words::NUMBER, TypeWord::Number),
    (words::BOOLEAN, TypeWord::Boolean),
    (words::STRING, TypeWord::String),
    (words::DURATION, TypeWord::Duration),
    (words::MOMENT, TypeWord::Moment),
    (words::ACTION, TypeWord::Action),
    (words::MAP, TypeWord::Map),
];

/// Each value word's spelling.
pub(super) const VALUE_WORDS: &[(&str, ValueWord)] = &[
    (words::EXIT, ValueWord::Exit),
    (words::SINCE, ValueWord::Since),
    (words::HERE, ValueWord::Here),
];

/// The words the reader gives a meaning where a value is written, so a
/// name spelled like one is never read: the values written out, the
/// words of `if` and `match` (`case`, and `some`, which also makes an
/// option), and the conditions.
pub(super) const READER_WORDS: &[&str] = &[
    words::NONE,
    words::TRUE,
    words::FALSE,
    words::IF,
    words::THEN,
    words::ELSE,
    words::MATCH,
    words::CASE,
    words::SOME,
    words::AND,
    words::OR,
    words::NOT,
];

/// The words no declaration takes as its name (`name.reserved`): the value
/// words and the words the reader gives a meaning where a value is
/// written. The words reference lists them from here.
pub fn reserved_for_any() -> impl Iterator<Item = &'static str> {
    VALUE_WORDS.iter().map(|(spelling, _)| *spelling).chain(READER_WORDS.iter().copied()) // unmetered: a fixed list of words
}

/// The words no enum or shape takes as its name, as each also names a
/// type (`name.reserved`): the type words and `enum`. A declaration that
/// names only a value may take one.
pub fn reserved_for_types() -> impl Iterator<Item = &'static str> {
    TYPE_WORDS.iter().map(|(spelling, _)| *spelling).chain(std::iter::once(words::ENUM)) // unmetered: a fixed list of words
}

/// The words no send with an answer type takes as its name
/// (`name.reserved`): those a step of a test begins with, since the send's
/// name begins the step that answers it.
pub fn reserved_for_answered_sends() -> impl Iterator<Item = &'static str> {
    words::STEP_WORDS.iter().map(|(spelling, _)| *spelling) // unmetered: a fixed list of words
}

/// The type word spelled `name`, if one is.
pub(super) fn type_word(name: &str) -> Option<TypeWord> {
    TYPE_WORDS.iter().find(|(spelling, _)| *spelling == name).map(|(_, word)| *word) // unmetered: a fixed list of words
}

/// The value word spelled `name`, if one is.
pub(super) fn value_word(name: &str) -> Option<ValueWord> {
    VALUE_WORDS.iter().find(|(spelling, _)| *spelling == name).map(|(_, word)| *word) // unmetered: a fixed list of words
}

/// Which namespaces a declaration puts its name in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Declares {
    /// A prop, a state, a derive, a value an action or a function receives,
    /// an action, a task, a function, a resource, a send, a fact, a
    /// component, or a name a `use` brings in that is none of the next.
    Value,
    /// A shape, declared or brought in.
    TypeAndValue,
    /// A send with an answer type, declared or brought in: a value, and
    /// also the word that begins a step of a test answering it (`purchase
    /// answers status="completed"`).
    Extern,
}

impl Declares {
    /// What a declaration of `item` puts its name in.
    pub(super) fn of(item: Item) -> Self {
        match item {
            Item::Shape(_) => Self::TypeAndValue,
            Item::Extern(_) => Self::Extern,
            _ => Self::Value,
        }
    }
}

/// PROVISIONAL, UNIV-6445: no send with an answer type is named a word a
/// step of a test begins with ([`words::STEP_WORDS`]). A step that begins
/// with such a word is read as that step, so `app answers` could never
/// answer a send `app`.
/// The alternative, a mark that sets an answer apart from the other steps,
/// changes how every test reads, and no document decides between them.
fn begins_a_step(declares: Declares, name: &str) -> bool {
    declares == Declares::Extern && reserved_for_answered_sends().any(|word| word == name) // unmetered: a fixed list of words
}

impl<'a> Checker<'a> {
    /// The value word `name` is where `cx` is: none in a function's body,
    /// which reads only its parameters and the shapes and functions of its
    /// file.
    pub(super) fn word(&self, cx: &Cx<'a>, name: &str) -> Option<ValueWord> {
        if matches!(cx.site(), Site::Function(_)) {
            return None;
        }
        value_word(name)
    }

    /// The one check every declared name passes, where it is declared:
    /// refused (`name.reserved`) when it is spelled like a word of a
    /// namespace it lives in. What is declared is still declared, so
    /// nothing that reads it is refused again.
    ///
    /// The router's functions, `push`, `back` and the rest, are no words: a
    /// declaration of one is the author's own, and wins where it is in
    /// reach ([`Checker::authors_own`]).
    pub(super) fn not_reserved(&mut self, file: usize, name: &syn::Name, declares: Declares) {
        let text = name.text.as_str();
        let value = reserved_for_any().any(|word| word == text); // unmetered: a fixed list of words
        let ty = declares == Declares::TypeAndValue && reserved_for_types().any(|word| word == text); // unmetered: a fixed list of words
        if value || ty {
            self.refuse(file, name.span, ids::NAME_RESERVED, format!("`{text}` is a word of the language."), ids::NAME_RESERVED.remedy());
        } else if begins_a_step(declares, text) {
            let message = format!("`{text}` is a word of the language: a step of a test that begins with it is that step, never an answer of this send.");
            self.refuse(file, name.span, ids::NAME_RESERVED, message, ids::NAME_RESERVED.remedy());
        }
    }
}
