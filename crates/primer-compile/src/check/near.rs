//! The checker's suggestions: where a name is written that no name of the
//! set its place takes is, the one name of that set it was meant to be,
//! when one fits, and otherwise the set itself, where the author declared
//! it.
//!
//! **What an edit is**, for a name. The contract the table of forms from
//! other languages holds its edits to ([`crate::foreign`], "What an edit
//! is"), held here for the checker's own knowledge:
//!
//! 1. An edit is decided only from what the checker already holds at the
//!    place it refuses: the word written and the set of names that place
//!    takes ([`Checker::pick`]). Nothing is compiled again, nothing is
//!    checked a second time, and nothing else is read to decide.
//! 2. Putting it in place removes this refusal: the word becomes a name of
//!    the set, which the place takes.
//! 3. It promises nothing about the rest of the line or of the program.
//! 4. Where two names of the set or more fit, there is no edit, and the
//!    message names them, or lists the set in full where the author
//!    declared it ([`Checker::not_in_set`]).
//!
//! **A candidate.** A name of the set is a candidate for the word written
//! ([`near`]) when it is not the word, and it is
//!
//! - the same letters in another case: `Offer_due` for `offer_due`;
//! - the same words joined another way: `offerDue`, `OfferDue` and
//!   `offer-due` for `offer_due`. A name's words are split at each
//!   separator (`_` and `-`), and before a capital that follows a character
//!   that is neither a capital nor a separator, and compared in small
//!   letters. Those are the only two things asked of a character: a name
//!   also holds digits of any script (`١`), other numbers (`²`, `Ⅻ`),
//!   marks (`ͅ`) and letters with no case (`前`), and each is just a
//!   character that is neither, so `foo١Bar`, `x²Total` and `名前Bar` split
//!   before their capital as `fooBar` does, and `HTTPServer` is one word.
//!   Every boundary counts, so a word may be empty: `_offer`, `offer_` and
//!   `offer__due` are not the words of `offer` or `offer_due`;
//! - or one edit away: one character added, removed or changed, or two
//!   neighbors swapped, comparing the characters as written.
//!
//! In small letters means each character as its whole small form, on its
//! own: `İ` is `i` and a dot above, two characters, so `İİİ` is not the
//! letters of `iii`; `ẞ` is `ß`; `Σ` is `σ` wherever it stands, so `ΟΣ`
//! is the letters of `οσ` and not of `ος`. A capital is a letter whose
//! small form is another (`A`, `İ`, the title capital `ǅ`), or a capital
//! with no small form (`ϒ`).
//!
//! A word of fewer than [`SHORTEST`] characters is too short to judge,
//! and is given no candidate.
//!
//! **The set.** The set a place takes is every name the code that checks
//! the place gives a meaning there, of every kind it takes, rather than
//! refusing it for what it is ([`Takes`]): the words of the language that
//! place matches (`here`, `pending`, a request in the root, a type word),
//! and the declared names. A name given to a callee is one of its
//! parameters.
//!
//! Where a name is looked up in scopes, the set a place takes
//! holds a name only where the one resolver, reading that name written
//! there, finds it as that name ([`Checker::found_as`]). A name hidden
//! there by a nearer one of the same spelling (a state by a value the
//! action receives, a function by a derive) is not in the set, since
//! written there it would be the nearer one.
//!
//! **Bounded.** One comparison reads two names, each at most
//! [`MAX_NAME_BYTES`] bytes, and allocates nothing, so it is one unit of
//! the meter; a name longer than that is not compared. A lookup walks the
//! set once, charging a unit for each name, so it costs the size of the
//! set. A program can write many unknown names where many names are in
//! reach, which is the product of two counts, so a `check` call looks
//! [`MAX_LOOKUPS`] sets over at most; past that, a name nothing declares
//! is refused as it would be with no candidate. A list in a message names
//! [`MAX_LISTED`] names at most, and counts the rest.

use std::char::ToLowercase;
use crate::hashed::HashSet;
use std::iter;
use std::str::Chars;

use super::expr::{Callee, Found, NotMember, Space};
use super::names::{self, ValueWord};
use super::scope::{Cx, Site};
use super::{Allow, Checker, Class, Item, Member};
use crate::checked::{EnumId, Ty};
use crate::limits::{MAX_LISTED, MAX_LOOKUPS, MAX_NAME_BYTES};
use crate::refusals::{Edit, Kind, NAME_UNKNOWN, NAME_WRONG_ROLE, Raised, Remedy, Seen, TYPE_UNKNOWN, USE_MISSING, Written};
use crate::syntax::{self as syn, Span};
use crate::words;

/// The fewest characters a word has for a name to be suggested for it.
pub(super) const SHORTEST: usize = 3;

/// What a name of a set is, for a message that names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum What {
    /// A value an action receives, or a parameter of the function whose
    /// body is written here.
    Receives(Site),
    /// A member of this component.
    Member(usize, Member),
    /// A declaration at the top of a file.
    Item(Item),
    /// A parameter of this callee, by position.
    Parameter(Callee, usize),
    /// A field of this shape, by position.
    Field(usize, usize),
    /// A word of the language, and what it is: "a tag".
    Word(&'static str),
    /// What a `for` in a view hands each row: its item, or its index when
    /// this says so.
    Row(bool),
    /// A `let` written above, or in steps a parameter of their send.
    Let(Site),
}

/// What a lookup found: no name of the set near the word, one, or more.
#[derive(Debug, Clone, Copy)]
pub(super) enum Pick<'n> {
    Nothing,
    One(&'n str, What),
    /// The first two found, and how many in all.
    Many(&'n str, &'n str, usize),
}

/// The names near a word seen so far, as a lookup counts them: the first
/// two, and how many in all, names spelled the same being one name.
#[derive(Default)]
struct Tally<'n> {
    first: Option<(&'n str, What)>,
    second: Option<&'n str>,
    count: usize,
}

impl<'n> Tally<'n> {
    fn see(&mut self, name: &'n str, what: What) {
        match (self.first, self.second) {
            (Some((one, _)), _) if one == name => {}
            (_, Some(two)) if two == name => {}
            (None, _) => {
                self.first = Some((name, what));
                self.count = 1;
            }
            (Some(_), None) => {
                self.second = Some(name);
                self.count = 2;
            }
            (Some(_), Some(_)) => self.count = self.count.saturating_add(1),
        }
    }

    fn pick(self) -> Pick<'n> {
        match (self.first, self.second) {
            (None, _) => Pick::Nothing,
            (Some((name, what)), None) => Pick::One(name, what),
            (Some((one, _)), Some(two)) => Pick::Many(one, two, self.count),
        }
    }
}

/// What a place says of a name in reach of a kind it does not take, when
/// that is the name written there: the one saying of it, which the place
/// raises for the name written, and which [`Checker::unknown_name`] reads
/// for a name in reach spelled near a word nothing is named. Its message
/// is "`twice` is a function" ([`Checker::named`]) and then `does`.
pub(super) struct Role {
    pub kind: Kind,
    /// What the message says after what the name is: ": it is called,
    /// not read: `twice(…)`".
    pub does: String,
    pub fix: Remedy,
}

/// A refusal a place gives a name it finds, other than what [`Role`]
/// says: where, its id, its message and its fix (`steps.reach`, for a
/// `derive` read in steps).
pub(super) struct Said {
    pub at: Span,
    pub kind: Kind,
    pub message: String,
    pub fix: Remedy,
}

/// What a place's own check gives a name the resolver finds there: the
/// one answer, which the place raises for the name written exactly, and
/// which [`Checker::unknown_name`] reads for a name spelled near a word
/// nothing is named. Each place that reads a name has one function that
/// gives it, and its exact path acts on what that function gives.
pub(super) enum Verdict {
    /// The place takes it.
    Takes,
    /// It refuses it for what it is, in the place's words.
    Role(Role),
    /// It refuses it with another answer of its own.
    Refused(Said),
    /// It refuses it with an answer of its own that names other places
    /// too.
    Raised(Raised),
}

impl Verdict {
    /// The verdict of a place whose only refusal of a name it finds is
    /// for what the name is: `role`, or taken.
    pub(super) fn of(role: Option<Role>) -> Self {
        role.map_or(Self::Takes, Self::Role)
    }
}

/// Which names in reach a place where a value or a line is written takes:
/// for each, exactly what the code that checks the place gives a meaning
/// there, rather than refusing for what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Takes {
    /// A value read (`read_name`): what an action or a function
    /// receives, a prop, a state, a derive, a fact, a resource, an enum's
    /// value, and outside a function's body the word `here`.
    Read,
    /// A call for a value (`call`): a function or a shape, and
    /// outside a function's body the words `pending` and `since`.
    Call,
    /// A line of an action (`line`): an action or an action
    /// prop, and in the root a send with no answer type or a request.
    Line,
    /// What an action writes (`assign`): a state.
    State,
    /// What runs (`runnable`): an action, with `props` an
    /// action prop too, and with `requests` a request, in the root.
    Runs { props: bool, requests: bool },
    /// An action of this component alone: what `expect owed` names.
    Action,
    /// A state, a derive or a mutation of the root: what `expect state`
    /// reads.
    Held,
    /// A component, on a row of the stack.
    Component,
    /// What a view's line names other than a tag of the language's: a
    /// component, or a tag a library declares.
    Element,
    /// A send with an answer type: what is sent into a mutation, and what
    /// a step of a test answers or fails.
    Extern,
    /// A send with no answer type, which `expect sent` and `expect not
    /// sent` name.
    Sent,
    /// A mutation or a resource of the root: what `pending`, `failed`
    /// and `failure` ask of (`asked`); and a mutation, what is sent into.
    Pending,
    /// A resource of the root that asks a source: what `refresh`,
    /// `refreshes` and `current` name.
    Asked,
    /// A source: what a resource asks.
    Source,
}

/// What a place that reads a name takes of the declarations at the top of
/// files, for a read a file lacks ([`Checker::lacked`]): where a value or
/// a line is written, what [`Takes`] says; where a type is written, what
/// [`Allow`] says.
#[derive(Debug, Clone, Copy)]
pub(super) enum Reads {
    Name(Takes),
    Type(Allow),
}

/// Whether `name` is a candidate for `word`, as the module says. Reads
/// each once, and allocates nothing. It does not weigh the word's length:
/// as [`Checker::pick`] does, a caller asks it of a word of [`SHORTEST`]
/// characters or more, and of names of at most [`MAX_NAME_BYTES`] bytes.
/// Outside the crate it is [`crate::near_name`].
pub fn near(word: &str, name: &str) -> bool {
    word != name && (same_letters(word, name) || same_words(word, name) || one_edit(word, name))
}

/// Whether a word is judged at all: long enough, and no longer than a name.
fn judged(word: &str) -> bool {
    word.len() <= MAX_NAME_BYTES && word.chars().nth(SHORTEST.saturating_sub(1)).is_some() // unmetered: at most SHORTEST characters
}

fn same_letters(word: &str, name: &str) -> bool {
    word.chars().flat_map(char::to_lowercase).eq(name.chars().flat_map(char::to_lowercase)) // unmetered: two names, each at most MAX_NAME_BYTES
}

fn same_words(word: &str, name: &str) -> bool {
    Words::of(word).eq(Words::of(name)) // unmetered: two names, each at most MAX_NAME_BYTES
}

/// Whether one character added, removed or changed, or two neighbors
/// swapped, makes `word` into `name`.
fn one_edit(word: &str, name: &str) -> bool {
    // The first place the two differ, the same in both, since what comes
    // before it is the same characters.
    let mut ours = word.char_indices();
    let mut theirs = name.chars(); // unmetered: a name, at most MAX_NAME_BYTES
    let at = loop {
        match (ours.next(), theirs.next()) {
            (Some((_, a)), Some(b)) if a == b => {}
            (Some((at, _)), _) => break at,
            (None, Some(_)) => break word.len(),
            (None, None) => return false,
        }
    };
    let (Some(ours), Some(theirs)) = (word.get(at..), name.get(at..)) else { return false };
    let skip = |text: &str| -> usize { text.chars().next().map_or(0, char::len_utf8) }; // unmetered: one character
    let (ours_past, theirs_past) = (ours.get(skip(ours)..).unwrap_or_default(), theirs.get(skip(theirs)..).unwrap_or_default());
    ours_past == theirs_past || ours_past == theirs || ours == theirs_past || swapped(ours, theirs)
}

/// Whether `ours` and `theirs` start with the same two characters in the
/// other order, and are the same after them.
fn swapped(ours: &str, theirs: &str) -> bool {
    let (mut a, mut b) = (ours.chars(), theirs.chars()); // unmetered: two names, each at most MAX_NAME_BYTES
    match (a.next(), a.next(), b.next(), b.next()) {
        (Some(a1), Some(a2), Some(b1), Some(b2)) => a1 == b2 && a2 == b1 && a1 != a2 && a.as_str() == b.as_str(),
        _ => false,
    }
}

/// Whether `c` is a capital, as the module says: a letter whose small form
/// is another, or a capital with no small form.
fn capital(c: char) -> bool {
    c.is_uppercase() || c.to_lowercase().ne(iter::once(c)) // unmetered: one character's small form, at most three
}

/// Whether `c` is a separator of a name's words: `_` or `-`.
fn separator(c: char) -> bool {
    c == '_' || c == words::NAME_JOIN
}

/// A name's words, as small letters, with `None` at each separator and
/// before a capital that follows a character that is neither a capital nor
/// a separator: every boundary kept, so `_offer`, `offer_` and `offer__due`
/// are not the words of `offer` and `offer_due`.
struct Words<'s> {
    chars: Chars<'s>,
    /// The last character read.
    before: Option<char>,
    /// The small letters of the last character read, still to give.
    small: Option<ToLowercase>,
}

impl<'s> Words<'s> {
    fn of(name: &'s str) -> Self {
        Self { chars: name.chars(), before: None, small: None } // unmetered: a name, at most MAX_NAME_BYTES
    }
}

impl Iterator for Words<'_> {
    type Item = Option<char>;

    fn next(&mut self) -> Option<Option<char>> {
        if let Some(letter) = self.small.as_mut().and_then(Iterator::next) {
            return Some(Some(letter));
        }
        let c = self.chars.next()?;
        let cut = separator(c);
        let starts = cut || (capital(c) && self.before.is_some_and(|before| !capital(before) && !separator(before)));
        self.before = Some(c);
        self.small = if cut { None } else { Some(c.to_lowercase()) };
        if starts {
            return Some(None);
        }
        // A character's small form is one character at least.
        self.small.as_mut().and_then(Iterator::next).map(Some)
    }
}

/// Up to [`MAX_LISTED`] of `names`, quoted, `a`, `b` and `c`, and how
/// many more of `count` there are: `a`, `b` and 12 more.
pub(super) fn listed<'n>(names: impl Iterator<Item = &'n str>, count: usize) -> String {
    let shown: Vec<String> = names.take(MAX_LISTED).map(|name| format!("`{name}`")).collect(); // unmetered: at most MAX_LISTED
    let rest = count.saturating_sub(shown.len());
    match shown.split_last() {
        None => String::new(),
        Some((last, [])) if rest == 0 => last.clone(),
        Some((last, before)) if rest == 0 => format!("{} and {last}", before.join(", ")), // unmetered: at most MAX_LISTED
        Some(_) => format!("{} and {rest} more", shown.join(", ")), // unmetered: at most MAX_LISTED
    }
}

/// Each of `names` given by name, as one writes them: `a=…, b=…`, at
/// most [`MAX_LISTED`], then `…`.
pub(super) fn given_each(names: &[String]) -> String {
    let mut given: Vec<String> = names.iter().take(MAX_LISTED).map(|name| format!("{name}=…")).collect(); // unmetered: at most MAX_LISTED
    if names.len() > MAX_LISTED {
        given.push("…".to_string());
    }
    given.join(", ") // unmetered: at most MAX_LISTED and one more
}

/// A name given by name to a target that declares no name so: a prop on
/// a row of the stack or a use of a component, a field of a shape written out, a parameter
/// of a call, a field a test answers. Held until what the
/// target still needs is known ([`Checker::given_by_name`]).
pub(super) struct Stray<'a> {
    /// Where the name is written, and the name.
    pub at: Span,
    pub word: &'a str,
    pub kind: Kind,
    /// What is wrong, in the place's words: "`Card` has no prop `titel`".
    pub said: String,
    pub pick: Pick<'a>,
    /// The remedy of the place, for a refusal with no edit.
    pub fix: Remedy,
    /// The set of names the target declares, said in full.
    pub listing: Option<Listing>,
}

/// What a target given names still needs: the names it declares that are
/// required and not given, in the order declared, and the type of each.
pub(super) struct Needs {
    /// The target as a message names it: "`Card`".
    pub owner: String,
    pub names: Vec<String>,
    /// Where the target is declared.
    pub declared: Option<Seen>,
    /// The one refusal of the names still needed, in the place's words,
    /// when no word given says them: set when `names` is not empty.
    pub missing: Option<Missing>,
}

impl Needs {
    /// A target that needs nothing more, or whose needs are not asked
    /// where its names are given.
    pub(super) fn nothing() -> Self {
        Self { owner: String::new(), names: Vec::new(), declared: None, missing: None }
    }
}

/// The one refusal of every name a target still needs
/// ([`Checker::given_by_name`]): where, its kind, what it says of the
/// names (all of them, listed), what to do, and the other places it names.
pub(super) struct Missing {
    pub at: Span,
    pub kind: Kind,
    pub message: String,
    pub fix: Remedy,
    pub also: Vec<Seen>,
}

/// A set the author declared, said in full: "the values of `Plan` are
/// `annual`, `monthly` and `annual_offer`", and the line that declares
/// it.
pub(super) struct Listing {
    pub clause: String,
    pub declared: Option<Seen>,
}

/// What a place says of a word nothing in reach names, asked by
/// [`Checker::unknown_name`] once no `use` the file lacks would bring the
/// word in.
pub(super) enum Unknown {
    /// What it says of the word, and its fix for a name nothing declares:
    /// the names spelled near the word are looked for.
    Near(String, Remedy),
    /// Its whole answer, said as it is: no name near the word is looked
    /// for.
    Whole(String, Remedy),
    /// A word written bare where the enum it carries is wanted, spelled
    /// near none of its values: a name in reach the place takes spelled
    /// near it is offered as for [`Self::Near`], with what it says and its
    /// fix; with none, the word is none of the enum's values
    /// (`enum.not_member`), wrapped in `some(…)` when the flag is true.
    NotMember(String, Remedy, EnumId, bool),
    /// It answered with a refusal of its own, a form of another language.
    Answered,
}

impl Listing {
    /// The `count` names of a set: `noun` and `nouns`, of `owner`, as
    /// [`listed`] writes them, declared at `declared`.
    pub(super) fn of<'n>(
        noun: &str,
        nouns: &str,
        owner: &str,
        names: impl Iterator<Item = &'n str>,
        count: usize,
        declared: Option<Seen>,
    ) -> Self {
        let clause = match count {
            0 => format!("`{owner}` has no {nouns}"),
            1 => format!("the one {noun} of `{owner}` is {}", listed(names, count)),
            _ => format!("the {nouns} of `{owner}` are {}", listed(names, count)),
        };
        Self { clause, declared }
    }
}

impl<'a> Checker<'a> {
    /// The one lookup: the name of a set near `word`, as [`near`] judges,
    /// where `gather` hands each name of the set and what it is to the
    /// visitor it is given. Each name handed is charged a unit. Names
    /// spelled the same are one name, the first handed. Once
    /// [`MAX_LOOKUPS`] sets have been looked over in this check, nothing is
    /// looked over and nothing is found, and a word too short to judge, or
    /// longer than a name, finds nothing.
    pub(super) fn pick(&self, word: &str, gather: impl FnOnce(&mut dyn FnMut(&'a str, What))) -> Pick<'a> {
        if !self.look_up(word) {
            return Pick::Nothing;
        }
        let mut tally = Tally::default();
        let meter = self.meter;
        gather(&mut |name: &'a str, what: What| {
            if meter.charge(1) && name.len() <= MAX_NAME_BYTES && near(word, name) {
                tally.see(name, what);
            }
        });
        tally.pick()
    }

    /// Whether a word is looked up at all: it is judged, and fewer than
    /// [`MAX_LOOKUPS`] sets have been looked over in this check. Counts the
    /// lookup when it is.
    fn look_up(&self, word: &str) -> bool {
        if !judged(word) || self.lookups.get() >= MAX_LOOKUPS {
            return false;
        }
        self.lookups.set(self.lookups.get().saturating_add(1));
        true
    }

    /// Refuses a word written in `file`, which is no name of the set its
    /// place takes, at `at`; the word itself is at `word`. `said` is what
    /// the place says of it. Then, by `pick`: the one name of the set it
    /// was meant to be, with an edit of the word alone to it; or else the
    /// set in full, where the author declared it, or the language's set
    /// where it is short (`set`, asked only then); or else the names near
    /// it. Gives what the one name is, when there is one, for the caller
    /// to count it as written. The edit is the remedy of the one name;
    /// `fix` is the place's own, for a refusal with none.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn not_in_set(
        &mut self,
        file: usize,
        at: Span,
        word: Span,
        kind: Kind,
        said: String,
        pick: Pick<'a>,
        fix: Remedy,
        set: impl FnOnce(&Self) -> Option<Listing>,
    ) -> Option<What> {
        if let Pick::One(name, what) = pick {
            let is = self.what_is(what);
            let message = format!("{said}; `{name}` is {is}");
            let write = Some(Edit { at: word, text: name.to_string() });
            self.raise(Raised { write, ..Raised::new(file, at, kind, message, kind.remedy()) });
            return Some(what);
        }
        let (message, also) = match (set(self), pick) {
            (Some(listing), _) => (format!("{said}; {}", listing.clause), listing.declared.into_iter().collect()), // unmetered: at most one place
            (None, Pick::Many(one, two, 2)) => (format!("{said}; `{one}` and `{two}` are each spelled near it"), Vec::new()),
            (None, Pick::Many(one, two, count)) => {
                let more = count.saturating_sub(2);
                (format!("{said}; `{one}`, `{two}` and {more} more are each spelled near it"), Vec::new())
            }
            (None, _) => (said, Vec::new()),
        };
        self.raise(Raised { also, ..Raised::new(file, at, kind, message, fix) });
        None
    }

    /// The message a place gives `name`, written at `cx` where the
    /// resolver finds `found`, a name of a kind the place does not take:
    /// what it is, then the place's own words ([`Role`]).
    pub(super) fn role_said(&self, cx: &Cx<'a>, name: &str, found: Found, role: &Role) -> String {
        format!("`{name}` is {}{}", self.named(cx, name, found), role.does)
    }

    /// Raises what `verdict` refuses `name`, written at `cx` where the
    /// resolver finds `found`: a [`Role`] at `at`, and a [`Said`] where it
    /// says. True when it refuses, and the place says nothing more.
    pub(super) fn refuse_verdict(&mut self, cx: &Cx<'a>, at: Span, name: &str, found: Found, verdict: Verdict) -> bool {
        match verdict {
            Verdict::Takes => false,
            Verdict::Role(role) => {
                let message = self.role_said(cx, name, found, &role);
                self.refuse(cx.file(), at, role.kind, message, role.fix);
                true
            }
            Verdict::Refused(said) => {
                self.refuse(cx.file(), said.at, said.kind, said.message, said.fix);
                true
            }
            Verdict::Raised(raised) => {
                self.raise(raised);
                true
            }
        }
    }

    /// The one answer for `word`, written at `cx`, at `at`, where nothing
    /// in reach is named so: `name.unknown` where a value or a line is
    /// written, `type.unknown` where a type is. `reads` is what the place
    /// takes, one or more: the first is the place's own, by which names
    /// in reach are found and weighed; a name of another file is weighed
    /// by each. `answer` is what the place says of the word ([`Unknown`]),
    /// `verdict` the function its exact path acts on, which says what the
    /// place gives a name the resolver finds there ([`Verdict`]), and `set`
    /// the names it takes, said in full, where the author declared them.
    ///
    /// **The owner.** Every place that reads a name answers a word nothing
    /// in reach names here, and states what it takes once, in `reads`:
    ///
    /// 0. A `use` the file lacks: for each of `reads`, in order,
    ///    [`Checker::lacked`], which only this function asks. Lacked for
    ///    any, the place says nothing more.
    /// 1. Then the place's own answer, `answer`, asked once.
    ///
    /// No place asks [`Checker::lacked`] or raises `name.unknown`, or
    /// `type.unknown` for a name written as a type, by itself, except
    /// these, which a test of this module reads (`file` `function`:
    /// why):
    ///
    /// - `view.rs` `component_named`: a tag's answer is `view.unknown_tag`,
    ///   whose names near it are the language's tags beside the components
    ///   in reach, and on a row the row's own fix; it asks only whether a
    ///   `use` is lacked.
    /// - `tags.rs` `tag_read`: a line beneath a library's tag that is no
    ///   tag its library declares inside it is `tag.inside`; it asks only
    ///   whether a `use` is lacked, for a tag the file does not bring in.
    /// - `test.rs` `expected_saved`: `expect saved` reads a state of the
    ///   root, and any other name is `test.saved`; it asks only whether a
    ///   `use` is lacked.
    /// - `mod.rs` `bring_in`: a `use` line names what another file does not
    ///   declare, looked up in that file, not in reach.
    /// - `mod.rs` `declared`: `map` written alone, and a map's key that is
    ///   no enum, are the form of a type, not a name.
    /// - `mod.rs` `not_a_type`: a name in reach that is no type.
    ///
    /// Where the place answers [`Unknown::Near`], a name near the word
    /// ([`near`]) is weighed as that name written there: by what the
    /// resolver finds for it, and what `verdict` gives that. The name the
    /// word was meant to be is looked for in three sets, in order, and the
    /// first that holds one answers:
    ///
    /// 1. The names in reach the place takes. One: the edit to it, as
    ///    [`Self::not_in_set`] says. More: named, with the place's fix.
    /// 2. The names that another file or a library the compiler ships
    ///    declares at its top, each one that, written here, would be
    ///    answered `use.missing` with that `use` line: weighed by the tests
    ///    of [`Checker::lacked`] for each of `reads`, not by `verdict`,
    ///    since the name is not in reach yet ([`Checker::near_not_brought`]).
    ///    One: what it is and where, and a fix that writes it here and
    ///    brings it in with its `use` line; no edit, since that is two
    ///    changes. More: each named with where it is declared, with the
    ///    place's fix.
    /// 3. Where a value or a line is written, the names in reach the place
    ///    refuses. One: what it is and where, then what the place says of
    ///    that name written there, with its fix, when that is
    ///    `name.wrong_role` with a fix of the place's own; otherwise the
    ///    place's fix. No edit, since the place refuses that name too. More:
    ///    named, with the place's fix.
    ///
    /// A name hidden where the word is written, by a nearer name of the
    /// same spelling, is in no set: written there, it would be the other.
    ///
    /// A word near nothing is said as the place says it, with the set it
    /// declared when it has one. The search is one lookup of the
    /// [`MAX_LOOKUPS`] a check makes; past them, and for a word too short
    /// to judge, nothing is offered.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn unknown_name(
        &mut self,
        cx: &Cx<'a>,
        at: Span,
        word: &str,
        reads: &[Reads],
        answer: impl FnOnce(&mut Self) -> Unknown,
        verdict: impl Fn(&Self, &'a str, Found) -> Verdict,
        set: impl FnOnce(&Self) -> Option<Listing>,
    ) {
        // A place reads something: an empty list is never handed.
        let Some(&own) = reads.first() else { return };
        if reads.iter().any(|&read| self.lacked(cx, word, read, at)) { // unmetered: what the place reads, one or two
            return;
        }
        let kind = match own {
            Reads::Name(..) => NAME_UNKNOWN,
            Reads::Type(_) => TYPE_UNKNOWN,
        };
        let file = cx.file();
        let (said, fix, wanted) = match answer(self) {
            Unknown::Answered => return,
            Unknown::Whole(message, fix) => {
                self.refuse(file, at, kind, message, fix);
                return;
            }
            Unknown::Near(said, fix) => (said, fix, None),
            Unknown::NotMember(said, fix, of, wrap) => (said, fix, Some((of, wrap))),
        };
        let looked = self.look_up(word);
        if !looked && wanted.is_none() {
            self.not_in_set(file, at, at, kind, said, Pick::Nothing, fix, set);
            return;
        }
        let (taken, other) = if looked { self.near_in_reach(cx, word, own, &verdict) } else { (Pick::Nothing, Pick::Nothing) };
        if !matches!(taken, Pick::Nothing) {
            self.not_in_set(file, at, at, kind, said, taken, fix, set);
            return;
        }
        if let Some((of, wrap)) = wanted {
            self.not_member(file, at, NotMember::Bare(word), of, None, wrap);
            return;
        }
        if let Some(found) = self.near_not_brought(cx, word, reads, at, kind, &said, &fix) {
            self.raise(found);
            return;
        }
        let Pick::One(name, what) = other else {
            self.not_in_set(file, at, at, kind, said, other, fix, set);
            return;
        };
        let found = self.find(cx, name, space(own));
        // The place's own answer for the name, where it is a name of the
        // wrong kind with a fix of the place's own; any other answer is
        // another mistake, whose fix is not this one's.
        let (does, fix) = match verdict(self, name, found) {
            Verdict::Role(role) if role.kind == NAME_WRONG_ROLE && role.fix.by().is_some() => (role.does, role.fix),
            _ => (String::new(), fix),
        };
        let mut message = format!("{said}; `{name}`, spelled near it, is {}{does}", self.what_is(what));
        let mut also = Vec::new();
        if let Some(listing) = set(self) {
            message = format!("{message}; {}", listing.clause);
            also.extend(listing.declared); // unmetered: at most one
        }
        self.raise(Raised { also, ..Raised::new(file, at, kind, message, fix) });
    }

    /// The names in reach at `cx` near `word`, in one walk: those the
    /// place takes (the first set of [`Self::unknown_name`]) and, where a
    /// value or a line is written, those it refuses (the third), each as
    /// [`Self::weighed`] weighs it. Each name handed is charged a unit.
    fn near_in_reach(&self, cx: &Cx<'a>, word: &str, reads: Reads, verdict: &dyn Fn(&Self, &'a str, Found) -> Verdict) -> (Pick<'a>, Pick<'a>) {
        let (mut taken, mut other) = (Tally::default(), Tally::default());
        let meter = self.meter;
        let near_word = |name: &str| meter.charge(1) && name.len() <= MAX_NAME_BYTES && near(word, name);
        let mut see = |name: &'a str, what: What, word_taken: bool| {
            if !near_word(name) {
                return;
            }
            match self.weighed(cx, name, what, word_taken, reads, verdict) {
                Some(true) => taken.see(name, what),
                Some(false) => other.see(name, what),
                None => {}
            }
        };
        match reads {
            Reads::Name(takes) => self.names_declared(cx, takes, &mut see),
            // A name of a value where a type is written has its own answer
            // (`type.unknown`, whose fix names a type to write), so no
            // third set is looked in: only the types this level takes are
            // handed.
            Reads::Type(allow) => self.type_names(cx, allow, &mut |name, what| see(name, what, true)),
        }
        (taken.pick(), other.pick())
    }

    /// Whether the place at `cx` takes `name`, declared as `what`, written
    /// there: what `verdict`, the function the place's exact path acts on,
    /// gives what the resolver finds for it. None where the resolver finds
    /// another name of that spelling there, which hides it. A word of the
    /// language is no declared name, and is taken where the place's words
    /// say (`word_taken`).
    fn weighed(&self, cx: &Cx<'a>, name: &'a str, what: What, word_taken: bool, reads: Reads, verdict: &dyn Fn(&Self, &'a str, Found) -> Verdict) -> Option<bool> {
        if let What::Word(_) = what {
            return Some(word_taken);
        }
        let found = self.find(cx, name, space(reads));
        if !found_is(found, what) {
            return None;
        }
        Some(matches!(verdict(self, name, found), Verdict::Takes))
    }

    /// One mistake said once: the names given by name that the target does
    /// not declare, and the names it still needs. The one rule, for any
    /// mix of the three:
    ///
    /// - A word near one declared name alone is refused where it is
    ///   written, with the edit that renames it ([`Self::not_in_set`]); the
    ///   name it was meant to be is not needed again (the caller counts it
    ///   given).
    /// - Every other word (near no declared name, near two, or too short
    ///   to judge) is one refusal, at the first of them: it says that word
    ///   as the place says it, names the others, which are its other
    ///   places (at most [`MAX_LISTED`]), and is never raised again for
    ///   them. When the target still needs names, the same refusal says
    ///   them all and has the target's declaration as another place.
    /// - When no such word is given and the target still needs names, one
    ///   refusal says them all, in the place's words ([`Needs::missing`]).
    ///
    /// Every place that gives names to a target hands them here: rows of
    /// the stack, uses of a component, shapes written out, calls of functions and sends, and
    /// the fields a test answers.
    pub(super) fn given_by_name(&mut self, file: usize, strays: Vec<Stray<'a>>, needs: Needs) {
        // Names all given as declared: nothing to say, and no work spent.
        if strays.is_empty() && needs.missing.is_none() {
            return;
        }
        let mut others: Vec<Stray<'a>> = Vec::new();
        for stray in self.meter.each(strays) {
            if matches!(stray.pick, Pick::One(..)) {
                let listing = stray.listing;
                self.not_in_set(file, stray.at, stray.at, stray.kind, stray.said, stray.pick, stray.fix, |_| listing);
            } else {
                others.push(stray);
            }
        }
        let mut others = others.into_iter(); // unmetered: what was gathered, charged above
        let Some(first) = others.next() else {
            if let Some(missing) = needs.missing {
                self.raise(Raised { also: missing.also, ..Raised::new(file, missing.at, missing.kind, missing.message, missing.fix) });
            }
            return;
        };
        let others: Vec<Stray<'a>> = others.collect();
        let mut said = first.said;
        if !others.is_empty() {
            let words = listed(others.iter().map(|other| other.word), others.len()); // unmetered: at most MAX_LISTED taken
            said = format!("{said}; the same is true of {words}");
        }
        let mut also: Vec<Seen> = Vec::new();
        let (message, fix) = if needs.names.is_empty() {
            // The word as its place says it, with the set it is not in.
            let (message, fix) = match (first.listing, first.pick) {
                (Some(listing), _) => {
                    also.extend(listing.declared); // unmetered: at most one
                    (format!("{said}; {}", listing.clause), first.fix)
                }
                (None, Pick::Many(one, two, 2)) if others.is_empty() => (format!("{said}; `{one}` and `{two}` are each spelled near it"), first.fix),
                (None, Pick::Many(one, two, count)) if others.is_empty() => {
                    let more = count.saturating_sub(2);
                    (format!("{said}; `{one}`, `{two}` and {more} more are each spelled near it"), first.fix)
                }
                (None, _) => (said, first.fix),
            };
            (message, fix)
        } else {
            let count = needs.names.len();
            let names = listed(needs.names.iter().map(String::as_str), count); // unmetered: at most MAX_LISTED taken
            let owner = &needs.owner;
            let message = format!("{said}, and {owner} still needs {names}");
            let given: Vec<String> = needs.names.iter().take(MAX_LISTED).map(|name| format!("`{name}=…`")).collect(); // unmetered: at most MAX_LISTED
            let these = if others.is_empty() { "this one" } else { "these" };
            let fix = Remedy::written(Written::ByName, format!("Give {owner} the names it declares: {} in place of {these}.", given.join(", "))); // unmetered: at most MAX_LISTED
            // No edit: a word near no name, or near two, is not paired
            // with the one still needed by guessing.
            also.extend(needs.declared); // unmetered: at most one
            (message, fix)
        };
        for other in others.iter().take(MAX_LISTED) { // unmetered: at most MAX_LISTED
            also.push(Seen { file, at: other.at, note: format!("`{}` is given here too", other.word) });
        }
        self.raise(Raised { also, ..Raised::new(file, first.at, first.kind, message, fix) });
    }

    /// What to write where a name is read that nothing in reach declares,
    /// by what the place takes ([`Takes`]). The match has no arm for
    /// "anything else", so a new place says what it takes here.
    pub(super) fn unknown_remedy(&self, cx: &Cx<'a>, takes: Takes, name: &str) -> Remedy {
        // Each way, as what the place takes allows it: declared where that
        // role is declared, brought in with `use` only for what a file
        // declares at its top, and a name in reach only where one is.
        // A line of a test file declares nothing, and brings nothing in:
        // each way names the file and the component its names are found in.
        let (here, member) = (self.names_file(cx), self.names_component(cx));
        let into = if cx.written_elsewhere() { format!(" into {here}") } else { String::new() };
        let top = format!("at the top of another file and bring it{into} with `{}`", words::USE);
        let (by, declare, used, reach) = match takes {
            Takes::Read if matches!(cx.site(), Site::Function(_)) => {
                return Remedy::written(Written::UnknownInFunction, format!("Hand `{name}` to the function as a parameter: a function reads its parameters and other functions."));
            }
            Takes::Read if cx.runs_later() => {
                return Remedy::written(
                    Written::UnknownLater,
                    format!("Read a name this component declares here, such as a `{}` or a `{}`: what runs later reads no value of the action that started it.", words::STATE, words::DERIVE),
                );
            }
            Takes::Read => {
                let declare = match cx.component() {
                    Some(_) => format!("declare `{} {name} = …` in {member}", words::STATE),
                    None => format!("declare `{} {name} = …` at the top of {here}", words::DERIVE),
                };
                (Written::UnknownRead, declare, Some(format!("declare `{} {name} = …` {top}", words::DERIVE)), "read a name in reach")
            }
            Takes::Call => (Written::UnknownCall, format!("declare `{} {name}(…)` at the top of {here}", words::FN), Some(format!("declare `{} {name}(…)` {top}", words::FN)), "call a function or a shape in reach"),
            Takes::Line | Takes::Runs { .. } | Takes::Action => (Written::UnknownAction, format!("declare `{} {name}` in {member}", words::ACTION), None, "run an action in reach"),
            Takes::State => (Written::UnknownState, format!("declare `{} {name}` in {member}", words::STATE), None, "set a state in reach"),
            Takes::Held => (Written::UnknownHeld, format!("declare `{} {name} = …` in the root", words::STATE), None, "expect a state or a derive of the root"),
            Takes::Component | Takes::Element => (Written::UnknownComponent, format!("declare `{} {name}`", words::COMPONENT), Some(format!("declare `{} {name}` {top}", words::COMPONENT)), "name a component in reach"),
            Takes::Extern => (
                Written::UnknownExtern,
                format!("declare `{} {name}(…): Answer  {} {}` at the top of {here}", words::SEND, words::NEEDS, words::CLIENT),
                Some(format!("declare `{} {name}(…): Answer  {} {}` {top}", words::SEND, words::NEEDS, words::CLIENT)),
                "name a send with an answer type in reach",
            ),
            Takes::Pending => (Written::UnknownMutation, format!("declare `{} {name}: Answer` in the root", words::MUTATION), None, "name a mutation of the root"),
            Takes::Asked => (
                Written::UnknownAsked,
                format!("declare `{} {name} = check(…)` in the root, asking a source", words::RESOURCE),
                None,
                "name a resource of the root that asks a source",
            ),
            Takes::Source => (
                Written::UnknownSource,
                format!("declare `{} {name}(…): Answer  {} {}` at the top of {here}", words::SOURCE, words::NEEDS, words::SERVER),
                Some(format!("declare `{} {name}(…): Answer  {} {}` {top}", words::SOURCE, words::NEEDS, words::SERVER)),
                "name a source in reach",
            ),
            Takes::Sent => (
                Written::UnknownSent,
                format!("declare `{} {name}(…)  {} {}` at the top of {here}", words::SEND, words::NEEDS, words::SERVER),
                Some(format!("declare `{} {name}(…)  {} {}` {top}", words::SEND, words::NEEDS, words::SERVER)),
                "name a send in reach",
            ),
        };
        let mut ways = vec![declare];
        if let Some(used) = used {
            ways.push(used);
        }
        if self.any_in_reach(cx, takes) {
            ways.push(reach.to_string());
        }
        Remedy::one_of(by, "", &ways, ".")
    }

    /// Whether a name the place takes is declared in reach, for a remedy
    /// that offers one. Each answer walks what is in reach, as a lookup
    /// does, so at most [`MAX_LOOKUPS`] are made in a call; past them it
    /// answers no, and the remedy offers only what it is sure of.
    fn any_in_reach(&self, cx: &Cx<'a>, takes: Takes) -> bool {
        if self.reach_lookups.get() >= MAX_LOOKUPS {
            return false;
        }
        self.reach_lookups.set(self.reach_lookups.get().saturating_add(1));
        let mut any = false;
        self.names_in_reach(cx, takes, &mut |_, what| any |= !matches!(what, What::Word(_)));
        any
    }

    /// What `what` is, for a message: "a state of `Stillwater`".
    pub(super) fn what_is(&self, what: What) -> String {
        match what {
            What::Receives(Site::Function(function)) => {
                let name = self.functions.get(function).map_or("", |info| info.syntax.name.text.as_str());
                format!("a parameter of `{name}`")
            }
            What::Receives(Site::Operation(op)) => {
                let name = self.operations.get(op).map_or("", |info| info.syntax.name.text.as_str());
                format!("a parameter of operation `{name}`")
            }
            What::Receives(_) => "a value this action receives".to_string(),
            What::Member(component, member) => {
                let owner = self.components.get(component).map_or("", |info| info.syntax.name.text.as_str());
                format!("{} of `{owner}`", self.denotes(Found::Member(member)))
            }
            What::Item(item) => match self.declared_at(item).and_then(|(file, _)| self.files.get(file)) {
                Some(info) => format!("{} {}", self.denotes(Found::Item(item)), declared_where(info.path, info.is_library())),
                None => self.denotes(Found::Item(item)).to_string(),
            },
            What::Parameter(callee, _) => format!("a parameter of `{}`", self.callee_name(callee)),
            What::Field(shape, _) => {
                let owner = self.shapes.get(shape).map_or("", |info| info.syntax.name.text.as_str());
                format!("a field of `{owner}`")
            }
            What::Word(what) => what.to_string(),
            What::Row(false) => format!("the item of this `{}`", words::FOR),
            What::Row(true) => format!("the index of this `{}`", words::FOR),
            What::Let(Site::Steps(_)) => "a value of the steps".to_string(),
            What::Let(Site::Operation(_)) => "a local of this operation".to_string(),
            What::Let(_) => format!("a `{}` of this action", words::LET),
        }
    }

    /// The class of a declared name of a set: a declaration at the top of
    /// a file.
    pub(super) fn class_of(&self, what: What) -> Option<Class> {
        match what {
            What::Item(item) => self.class(item),
            _ => None,
        }
    }

    /// The file a declaration at the top of a file is in, and its name.
    pub(super) fn declared_at(&self, item: Item) -> Option<(usize, &'a syn::Name)> {
        match item {
            Item::Shape(at) => self.shapes.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::TaggedEnum(at) => self.tagged_enums.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::TypeAlias(at) => self.type_aliases.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::Resource(at) => self.resources.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::Extern(at) => self.externs.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::Send(at) => self.sends.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::Function(at) => self.functions.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::Fact(at) => self.facts.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::Component(at) => self.components.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::Style(at) => self.styles.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::Event(at) => self.events.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::Tag(at) => self.tags.get(at).map(|info| (info.file, &info.syntax.name)),
            Item::Broken => None,
        }
    }

    // ---- The sets ---------------------------------------------------------

    /// Whether `name`, written at `cx` where a value or a line is, is found
    /// by the one resolver ([`Checker::find`], in `space`) as `what`: the one
    /// rule that keeps a name hidden there, by a nearer name the place does
    /// not take, out of every set a suggestion is looked for in. A word of
    /// the language is not a declared name, and is always itself.
    pub(super) fn found_as(&self, cx: &Cx<'a>, name: &str, space: Space, what: What) -> bool {
        matches!(what, What::Word(_)) || found_is(self.find(cx, name, space), what)
    }

    /// Whether `word`, which names nothing a value reads at `cx`, is
    /// spelled near a name a value reads there: read as a name, it is
    /// refused with the name it was meant to be. One lookup of the
    /// [`MAX_LOOKUPS`] a check makes; past them, and for a word too short
    /// to judge, it is near nothing.
    pub(super) fn near_a_read(&self, cx: &Cx<'a>, word: &str) -> bool {
        !matches!(self.pick(word, |visit| self.names_in_reach(cx, Takes::Read, visit)), Pick::Nothing)
    }

    /// The names in reach where a value or a line is written at `cx` that
    /// the place takes, each only where the resolver finds it as that
    /// name there ([`Self::found_as`]), in the order of its scopes: what an
    /// action or a function receives, the component's own names, and the
    /// file's names and what its `use`s bring in.
    pub(super) fn names_in_reach(&self, cx: &Cx<'a>, takes: Takes, visit: &mut dyn FnMut(&'a str, What)) {
        self.names_declared(cx, takes, &mut |name, what, taken| {
            if taken && self.found_as(cx, name, Space::Value, what) {
                visit(name, what);
            }
        });
    }

    /// The names declared in reach at `cx`, hidden or not, each with
    /// whether the place takes it: the one description of what each place
    /// takes, whose taken names [`Self::names_in_reach`] keeps the found
    /// of. A word of the language is handed only where the place takes it:
    /// it is no declared name.
    fn names_declared(&self, cx: &Cx<'a>, takes: Takes, visit: &mut dyn FnMut(&'a str, What, bool)) {
        let root = cx.component().and_then(|component| self.components.get(component)).is_some_and(|info| info.root);
        let in_steps = matches!(cx.site(), Site::Steps(_));
        // A word of the language is matched before any name, where it means
        // itself.
        for &(spelling, word) in self.meter.each(names::VALUE_WORDS) {
            if takes_word(takes, word, root, in_steps) && self.word(cx, spelling) == Some(word) {
                visit(spelling, What::Word(word.what()), true);
            }
        }
        // In a program with a `routes` table a call may be one of the
        // router's functions, unless the author declared that name.
        if takes == Takes::Call && self.router_name().is_some() {
            for &function in self.meter.each(super::router::ROUTER_FUNCTIONS) {
                if !self.authors_own(cx, function) {
                    visit(function, What::Word("a function of the router"), true);
                }
            }
        }
        let site = cx.site();
        let reads = takes == Takes::Read;
        if let Site::Function(function) = site {
            if let Some(info) = self.functions.get(function) {
                for parameter in self.meter.each(&info.syntax.parameters) {
                    visit(parameter.name.text.as_str(), What::Receives(site), reads);
                }
            }
        } else {
            for field in self.meter.each(cx.local_fields) {
                visit(field.name.text.as_str(), What::Receives(site), reads);
            }
            for row in self.meter.each(&cx.rows) {
                visit(row.item, What::Row(false), reads);
                if let Some(index) = row.index {
                    visit(index, What::Row(true), reads);
                }
            }
            // The `let`s written above, and in steps their send's
            // parameters: the locals past those received, in the order
            // they were bound.
            let received = cx.received();
            self.meter.charge(cx.locals.len());
            let lets = cx.locals.clone().into_sorted_by(|one, other| one.1.cmp(&other.1).then(one.0.cmp(other.0))); // unmetered: charged above
            for (name, _) in self.meter.each(lets).filter(|(_, local)| *local >= received) {
                visit(name, What::Let(site), reads);
            }
        }
        if let Some(component) = cx.component() {
            self.members(component, takes, visit);
        }
        let Some(file) = self.files.get(cx.names()) else { return };
        // Each declaration once, however many `use` lines name it.
        let mut seen: HashSet<Item> = HashSet::new();
        let declared = file.syntax.declarations.iter().filter_map(declared_name); // unmetered: walked through `each` below
        let brought = file.syntax.uses.iter().flat_map(|used| used.names.iter().map(syn::UseName::local)); // unmetered: walked through `each` below
        for name in self.meter.each(declared.chain(brought)) {
            let Some(&item) = file.scope.get(name.text.as_str()) else { continue };
            let Some(class) = self.class(item) else { continue };
            if seen.insert(item) {
                visit(name.text.as_str(), What::Item(item), takes_class(takes, class, root));
            }
        }
    }

    /// The members of `component`, each with whether a place takes it.
    fn members(&self, component: usize, takes: Takes, visit: &mut dyn FnMut(&'a str, What, bool)) {
        let Some(info) = self.components.get(component) else { return };
        let member = |m: Member| What::Member(component, m);
        let action_prop = |index: usize| info.props.get(index).is_some_and(|field| holds_action(&field.ty));
        for (index, field) in self.meter.each(info.prop_syntax.iter().enumerate()) {
            let taken = match takes {
                Takes::Read => true,
                Takes::Line | Takes::Runs { props: true, .. } => action_prop(index),
                _ => false,
            };
            visit(field.name.text.as_str(), member(Member::Prop(index)), taken);
        }
        let states = matches!(takes, Takes::Read | Takes::State | Takes::Held);
        for (index, state) in self.meter.each(info.state_syntax.iter().enumerate()) {
            visit(state.name.text.as_str(), member(Member::State(index)), states);
        }
        let derives = matches!(takes, Takes::Read | Takes::Held);
        for (index, derive) in self.meter.each(info.derive_syntax.iter().enumerate()) {
            visit(derive.name.text.as_str(), member(Member::Derive(index)), derives);
        }
        let actions = matches!(takes, Takes::Line | Takes::Runs { .. } | Takes::Action);
        for (index, action) in self.meter.each(info.action_syntax.iter().enumerate()) {
            visit(action.name.text.as_str(), member(Member::Action(index)), actions);
        }
        let mutations = matches!(takes, Takes::Read | Takes::Held | Takes::Pending);
        for (index, mutation) in self.meter.each(info.mutation_syntax.iter().enumerate()) {
            visit(mutation.name.text.as_str(), member(Member::Mutation(index)), mutations);
        }
        let asked = matches!(takes, Takes::Read | Takes::Pending | Takes::Asked);
        for (index, read) in self.meter.each(info.read_syntax.iter().enumerate()) {
            visit(read.name.text.as_str(), member(Member::Read(index)), asked);
        }
        // No place takes a task by name.
        for (index, task) in self.meter.each(info.task_syntax.iter().enumerate()) {
            visit(task.name.text.as_str(), member(Member::Task(index)), false);
        }
    }

    /// Each prop of a component.
    pub(super) fn props_of(&self, component: usize, visit: &mut dyn FnMut(&'a str, What)) {
        let Some(info) = self.components.get(component) else { return };
        for (index, field) in self.meter.each(info.prop_syntax.iter().enumerate()) {
            visit(field.name.text.as_str(), What::Member(component, Member::Prop(index)));
        }
    }

    /// Each field of a shape.
    pub(super) fn fields_of(&self, shape: usize, visit: &mut dyn FnMut(&'a str, What)) {
        let Some(info) = self.shapes.get(shape) else { return };
        for (index, field) in self.meter.each(info.syntax.fields.iter().enumerate()) {
            visit(field.name.text.as_str(), What::Field(shape, index));
        }
    }

    /// Each parameter of a callee, by its place in the signature.
    pub(super) fn takes_of(&self, callee: Callee, visit: &mut dyn FnMut(&'a str, What)) {
        self.parameters_of(callee, visit);
    }

    /// Each parameter of a callee, by its place in the signature: the one
    /// gathering of a callee's parameters.
    pub(super) fn parameters_of(&self, callee: Callee, visit: &mut dyn FnMut(&'a str, What)) {
        let (parameters, signature) = match callee {
            Callee::Function(at) => self.functions.get(at).map(|info| (&info.syntax.parameters, &info.signature)),
            Callee::Send(at) => self.sends.get(at).map(|info| (&info.syntax.parameters, &info.signature)),
            Callee::Extern(at) => self.externs.get(at).map(|info| (&info.syntax.parameters, &info.signature)),
            Callee::Event(at) => self.events.get(at).map(|info| (&info.syntax.parameters, &info.signature)),
        }
        .unzip();
        for parameter in self.meter.each(parameters.into_iter().flatten()) {
            let name = parameter.name.text.as_str();
            if let Some(&index) = signature.and_then(|signature| signature.by_name.get(name)) {
                visit(name, What::Parameter(callee, index));
            }
        }
    }

    /// The types in reach at `cx`, each only where the resolver finds it
    /// as that type there ([`Self::found_as`]): the type words, and the
    /// file's shapes, its own and brought in.
    pub(super) fn types_in_reach(&self, cx: &Cx<'a>, visit: &mut dyn FnMut(&'a str, What)) {
        self.types_declared(cx, &mut |name, what| {
            if self.found_as(cx, name, Space::Type, what) {
                visit(name, what);
            }
        });
    }

    /// The types declared in reach at `cx`, hidden or not: the candidates
    /// [`Self::types_in_reach`] keeps the found of.
    fn types_declared(&self, cx: &Cx<'a>, visit: &mut dyn FnMut(&'a str, What)) {
        for &word in self.meter.each(words::BUILT_IN_TYPES) {
            visit(word, What::Word("a type of the language"));
        }
        let Some(file) = self.files.get(cx.names()) else { return };
        // Each declaration once, however many `use` lines name it.
        let mut seen: HashSet<Item> = HashSet::new();
        let declared = file.syntax.declarations.iter().filter_map(declared_name); // unmetered: walked through `each` below
        let brought = file.syntax.uses.iter().flat_map(|used| used.names.iter().map(syn::UseName::local)); // unmetered: walked through `each` below
        for name in self.meter.each(declared.chain(brought)) {
            if let Some(&item @ (Item::Shape(_) | Item::TaggedEnum(_) | Item::TypeAlias(_))) = file.scope.get(name.text.as_str()) {
                if seen.insert(item) {
                    visit(name.text.as_str(), What::Item(item));
                }
            }
        }
    }

    /// The props of `component`, said in full, and the line that declares
    /// them.
    pub(super) fn props_listed(&self, component: usize) -> Option<Listing> {
        let info = self.components.get(component)?;
        let names = info.prop_syntax.iter().map(|field| field.name.text.as_str()); // unmetered: taken at most MAX_LISTED
        let declared = info.props_span.map(|at| Seen { file: info.file, at, note: format!("the props of `{}` are declared here", info.syntax.name.text) });
        Some(Listing::of("prop", "props", &info.syntax.name.text, names, info.prop_syntax.len(), declared))
    }

    /// The fields of a shape, said in full, and the line that declares it.
    pub(super) fn fields_listed(&self, shape: usize) -> Option<Listing> {
        let info = self.shapes.get(shape)?;
        let name = &info.syntax.name;
        let names = info.syntax.fields.iter().map(|field| field.name.text.as_str()); // unmetered: taken at most MAX_LISTED
        let declared = Some(Seen { file: info.file, at: name.span, note: format!("`{}` is declared here", name.text) });
        Some(Listing::of("field", "fields", &name.text, names, info.syntax.fields.len(), declared))
    }

    /// The parameters of a callee, said in full, and the line that
    /// declares it.
    pub(super) fn takes_listed(&self, callee: Callee) -> Option<Listing> {
        self.parameters_said(callee).map(|(listing, _)| listing)
    }

    /// The parameters of a callee alone, said in full, and the line that
    /// declares the callee: what a place that compares parameters only
    /// lists.
    pub(super) fn parameters_listed(&self, callee: Callee) -> Option<Listing> {
        self.parameters_said(callee).map(|(listing, _)| listing)
    }

    /// The one saying of a callee's parameters, which
    /// [`Self::takes_listed`] and [`Self::parameters_listed`] both read,
    /// and how many there are.
    fn parameters_said(&self, callee: Callee) -> Option<(Listing, usize)> {
        let owner = self.callee_name(callee);
        let (file, name, parameters) = match callee {
            Callee::Function(at) => self.functions.get(at).map(|info| (info.file, &info.syntax.name, &info.signature.parameters))?,
            Callee::Send(at) => self.sends.get(at).map(|info| (info.file, &info.syntax.name, &info.signature.parameters))?,
            Callee::Extern(at) => self.externs.get(at).map(|info| (info.file, &info.syntax.name, &info.signature.parameters))?,
            Callee::Event(at) => self.events.get(at).map(|info| (info.file, &info.syntax.name, &info.signature.parameters))?,
        };
        let names = parameters.iter().map(|parameter| parameter.name.text.as_str()); // unmetered: taken at most MAX_LISTED
        let declared = Some(Seen { file, at: name.span, note: format!("`{owner}` is declared here") });
        Some((Listing::of("parameter", "parameters", &owner, names, parameters.len(), declared), parameters.len()))
    }

    /// The states and the derives of the root, said in full, in the order
    /// declared: states first.
    pub(super) fn held_listed(&self) -> Option<Listing> {
        let info = self.components.get(self.root)?;
        let states = info.state_syntax.iter().map(|state| state.name.text.as_str()); // unmetered: taken at most MAX_LISTED
        let derives = info.derive_syntax.iter().map(|derive| derive.name.text.as_str()); // unmetered: as above
        let mutations = info.mutation_syntax.iter().map(|mutation| mutation.name.text.as_str()); // unmetered: as above
        let count = info.state_syntax.len().saturating_add(info.derive_syntax.len()).saturating_add(info.mutation_syntax.len());
        let names = states.chain(derives).chain(mutations);
        Some(Listing::of("state, derive or mutation", "states, derives and mutations", &info.syntax.name.text, names, count, None))
    }
}

/// Whether a place takes a declaration at the top of a file of `class`:
/// the one description of that for each place, which its set and a read a
/// file lacks both read. `root` is whether the place is in the root, where
/// alone a line makes a send.
pub(super) fn takes_class(takes: Takes, class: Class, root: bool) -> bool {
    match takes {
        Takes::Read => matches!(class, Class::Fact | Class::Resource),
        Takes::Call => matches!(class, Class::Function | Class::Shape),
        Takes::Line => root && class == Class::Send,
        Takes::Component => class == Class::Component,
        Takes::Element => matches!(class, Class::Component | Class::Tag),
        Takes::Extern => class == Class::Extern,
        Takes::Sent => class == Class::Send,
        // `pending` asks of a mutation or a resource, members of the root;
        // so do `refresh` and `current`.
        Takes::Pending | Takes::Asked => false,
        Takes::Source => class == Class::Source,
        Takes::State | Takes::Runs { .. } | Takes::Action | Takes::Held => false,
    }
}

/// Whether a place takes a word of the language: `since` where a value is
/// called for (outside steps, which it does not reach), and a request on a
/// line, and where something runs that takes one, in the root alone.
fn takes_word(takes: Takes, word: ValueWord, root: bool, in_steps: bool) -> bool {
    match takes {
        Takes::Read => false,
        Takes::Call => word == ValueWord::Since && !in_steps,
        Takes::Line | Takes::Runs { requests: true, .. } => root && word.is_request(),
        Takes::Runs { requests: false, .. } => false,
        Takes::State
        | Takes::Action
        | Takes::Component
        | Takes::Element
        | Takes::Extern
        | Takes::Sent
        | Takes::Pending
        | Takes::Asked
        | Takes::Source
        | Takes::Held => false,
    }
}

/// Whether a prop's type is an action: run on a line, or by a tap.
pub(super) fn holds_action(ty: &Ty) -> bool {
    match ty {
        Ty::Action(_) => true,
        Ty::Optional(inner) => matches!(inner.as_ref(), Ty::Action(_)),
        _ => false,
    }
}

/// Where a declaration at the top of a file is, for a message that says
/// what a name is: a library the compiler ships as a `use` line names it,
/// "from `"nux/store"`", and any other file by its name, "declared in
/// `paywall.pr`". The one saying of it.
pub(super) fn declared_where(path: &str, library: bool) -> String {
    if library { format!("{} `\"{path}\"`", words::FROM) } else { format!("declared in `{path}{}`", words::SOURCE_EXTENSION) }
}

/// Whether what the resolver found is the declared name `what`.
pub(super) fn found_is(found: Found, what: What) -> bool {
    match (found, what) {
        (Found::Local(_), What::Receives(_) | What::Row(_) | What::Let(_)) => true,
        (Found::Member(found), What::Member(_, member)) => found == member,
        (Found::Item(found), What::Item(item)) => found == item,
        _ => false,
    }
}

/// Where the resolver looks for a name a place reads: among the types
/// where a type is written, and among every name elsewhere.
pub(super) fn space(reads: Reads) -> Space {
    match reads {
        Reads::Name(..) => Space::Value,
        Reads::Type(_) => Space::Type,
    }
}

/// The name a declaration at the top of a file declares. A `theme`
/// declares none: its tokens are names of their own. Nor does a `font`:
/// its name is quoted text.
pub(super) fn declared_name(declaration: &syn::Declaration) -> Option<&syn::Name> {
    Some(match declaration {
        syn::Declaration::Component(component) => &component.name,
        syn::Declaration::Shape(shape) => &shape.name,
        syn::Declaration::Enum(decl) => &decl.name,
        syn::Declaration::TypeAlias(alias) => &alias.name,
        syn::Declaration::Resource(resource) => &resource.name,
        syn::Declaration::Send(send) => &send.name,
        syn::Declaration::Function(function) => &function.name,
        syn::Declaration::Derive(derive) => &derive.name,
        syn::Declaration::Style(style) => &style.name,
        syn::Declaration::Event(event) => &event.name,
        syn::Declaration::Tag(tag) => &tag.name,
        syn::Declaration::Operation(_)
        | syn::Declaration::Theme(_)
        | syn::Declaration::Font(_)
        | syn::Declaration::Keyframes(_)
        | syn::Declaration::Haptic(_) => return None,
    })
}

/// Whether `id` is one of the name-resolution refusals owned by this
/// module (`use.missing`, `name.unknown`, `type.unknown`). Their edits
/// bring an unresolved name or misspelled name into reach and intentionally
/// let the checker surface a second mistake beneath or around that name,
/// so they are not held to the whole-program edit trial
/// ([`super::edits_tried`]).
pub(super) fn is_name_resolution_edit(id: &str) -> bool {
    id == USE_MISSING.id || id == NAME_UNKNOWN.id || id == TYPE_UNKNOWN.id
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The checker's sources, each by its file's name.
    const CHECK: [(&str, &str); 30] = [
        ("animator.rs", include_str!("animator.rs")),
        ("capabilities.rs", include_str!("capabilities.rs")),
        ("expected.rs", include_str!("expected.rs")),
        ("expr.rs", include_str!("expr.rs")),
        ("flow.rs", include_str!("flow.rs")),
        ("gradient.rs", include_str!("gradient.rs")),
        ("graph.rs", include_str!("graph.rs")),
        ("headings.rs", include_str!("headings.rs")),
        ("filter.rs", include_str!("filter.rs")),
        ("lacks.rs", include_str!("lacks.rs")),
        ("look.rs", include_str!("look.rs")),
        ("media.rs", include_str!("media.rs")),
        ("meter.rs", include_str!("meter.rs")),
        ("motion.rs", include_str!("motion.rs")),
        ("mod.rs", include_str!("mod.rs")),
        ("names.rs", include_str!("names.rs")),
        ("near.rs", include_str!("near.rs")),
        ("operations.rs", include_str!("operations.rs")),
        ("recording.rs", include_str!("recording.rs")),
        ("router.rs", include_str!("router.rs")),
        ("rules.rs", include_str!("rules.rs")),
        ("scope.rs", include_str!("scope.rs")),
        ("shadow.rs", include_str!("shadow.rs")),
        ("steps.rs", include_str!("steps.rs")),
        ("svg.rs", include_str!("svg.rs")),
        ("symbol.rs", include_str!("symbol.rs")),
        ("tags.rs", include_str!("tags.rs")),
        ("test.rs", include_str!("test.rs")),
        ("types.rs", include_str!("types.rs")),
        ("view.rs", include_str!("view.rs")),
    ];

    /// What only the owner, [`Checker::unknown_name`], writes: the ask of
    /// [`Checker::lacked`], and the two ids of a name nothing in reach is
    /// named.
    const OWNED: [&str; 3] = [".lacked(", "NAME_UNKNOWN", "TYPE_UNKNOWN"];

    /// The function a line of code declares, if it declares one.
    fn declares(code: &str) -> Option<&str> {
        let at = code.match_indices("fn ").map(|(at, _)| at).find(|&at| at == 0 || code[..at].ends_with(' '))?;
        let rest = &code[at + 3..];
        let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
        (end > 0).then(|| &rest[..end])
    }

    /// The places outside the owner its doc names, as `file` `function`.
    fn named_outside() -> Vec<(String, String)> {
        let source = include_str!("near.rs");
        let owner = source.find("    pub(super) fn unknown_name(").expect("the owner is declared");
        let doc: Vec<&str> = source[..owner].lines().rev().take_while(|line| line.trim_start().starts_with("///") || line.trim_start().starts_with("#[")).collect();
        let mut named = Vec::new();
        for line in doc.iter().rev() {
            let Some(item) = line.trim_start().strip_prefix("/// - `") else { continue };
            let mut ticked = item.split('`');
            if let (Some(file), Some(_), Some(function)) = (ticked.next(), ticked.next(), ticked.next()) {
                named.push((file.to_string(), function.to_string()));
            }
        }
        named
    }

    /// Only the owner asks whether a `use` is lacked or says a name is
    /// unknown, except the places its doc names, each of which does.
    #[test]
    fn only_the_owner_asks_lacked_or_says_a_name_is_unknown() {
        let modules = include_str!("mod.rs");
        for line in modules.lines() {
            let declared = line.strip_prefix("pub(crate) ").unwrap_or(line);
            if let Some(module) = declared.strip_prefix("mod ").and_then(|rest| rest.strip_suffix(';')) {
                let file = format!("{module}.rs");
                assert!(CHECK.iter().any(|(name, _)| *name == file), "{file} is not read by this test");
            }
        }
        let mut found: Vec<(String, String)> = Vec::new();
        let mut written = Vec::new();
        for (file, source) in CHECK {
            if file == "near.rs" {
                continue;
            }
            let mut function = "";
            for (index, line) in source.lines().take_while(|line| !line.starts_with("#[cfg(test)]")).enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                if let Some(declared) = declares(code) {
                    function = declared;
                }
                if OWNED.iter().any(|owned| code.contains(owned)) {
                    written.push(format!("{file}:{}: in `{function}`: {}", index + 1, line.trim()));
                    let place = (file.to_string(), function.to_string());
                    if !found.contains(&place) {
                        found.push(place);
                    }
                }
            }
        }
        let named = named_outside();
        let unnamed: Vec<&String> = written.iter().filter(|line| !named.iter().any(|(file, function)| line.starts_with(&format!("{file}:")) && line.contains(&format!("in `{function}`")))).collect();
        assert!(unnamed.is_empty(), "outside the owner, and not named in its doc:\n{}", unnamed.iter().map(|line| line.as_str()).collect::<Vec<_>>().join("\n"));
        let unused: Vec<&(String, String)> = named.iter().filter(|place| !found.contains(place)).collect();
        assert!(unused.is_empty(), "named in the owner's doc, and no longer outside it: {unused:?}");
        assert!(named.len() >= 5, "the owner's doc names {named:?}");
    }

    #[test]
    fn a_candidate_is_another_case_the_same_words_or_one_edit_away() {
        for (word, name) in [
            ("Offer_due", "offer_due"),
            ("offerDue", "offer_due"),
            ("OfferDue", "offer_due"),
            ("offer-due", "offer_due"),
            ("offer_due", "offerDue"),
            ("offer_duee", "offer_due"),
            ("offr_due", "offer_due"),
            ("offer_dux", "offer_due"),
            ("ofefr_due", "offer_due"),
            ("ofer_due", "offer_due"),
            ("hoem", "home"),
            ("cafe", "café"),
        ] {
            assert!(near(word, name), "{word} for {name}");
        }
        for (word, name) in [
            ("offer_due", "offer_due"),
            ("offer", "offer_due"),
            ("plan", "plans_x"),
            ("abcd", "badc"),
            ("aa", "aa"),
            ("___offer", "offer"),
            ("_offer_due_", "offerDue"),
        ] {
            assert!(!near(word, name), "{word} for {name}");
        }
        assert!(!judged("ab"));
        assert!(judged("abc"));
    }

    /// Letters whose small form is more than one character, or that are a
    /// capital and a small letter in one, compare as their whole small
    /// forms, and start a word where a capital does.
    #[test]
    fn letters_compare_as_their_whole_small_form() {
        for (word, name) in [
            ("STRAẞE", "straße"),
            ("Ǆungla", "ǆungla"),
            ("ǅungla", "ǆungla"),
            ("ΣΟΦΟΣ", "σοφοσ"),
            ("kniǆaǅep", "kniǆa_ǆep"),
            ("fooϒbarϒ", "foo_ϒbar_ϒ"),
            ("İii", "iii"),
            ("λόγοσ", "λόγος"),
        ] {
            assert!(near(word, name), "{word} for {name}");
        }
        for (word, name) in [
            ("İİİ", "iii"),
            ("offerİtem", "offer_item"),
            ("STRAẞE", "strasse"),
            ("ΣΟΦΟΣ", "σοφος"),
        ] {
            assert!(!near(word, name), "{word} for {name}");
        }
    }

    /// A capital starts a word after any character that is neither a
    /// capital nor a separator, whatever else it is: a digit of any
    /// script, another number, a mark, a letter with no case.
    #[test]
    fn a_capital_starts_a_word_after_any_character_but_a_capital_or_a_separator() {
        for (word, name) in [
            ("foo1Bar", "foo1_bar"),
            ("foo\u{661}Bar", "foo\u{661}_bar"),
            ("x\u{b2}Total", "x\u{b2}_total"),
            ("foo\u{345}Bar", "foo\u{345}_bar"),
            ("名前Bar", "名前_bar"),
            ("fooⅫbar", "foo_ⅻbar"),
        ] {
            assert!(near(word, name), "{word} for {name}");
        }
        for (word, name) in [
            ("ⅫBar", "ⅻ_bar"),
            ("HTTPServer", "http_server"),
            ("foo_Bar", "foo__bar"),
            ("foo-Bar", "foo-_bar"),
        ] {
            assert!(!near(word, name), "{word} for {name}");
        }
    }
}
