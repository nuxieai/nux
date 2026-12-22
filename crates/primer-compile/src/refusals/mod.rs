//! Every refusal the compiler gives, with its id and the fix it names, in
//! one table. No other file spells a refusal's id.
//!
//! One mistake, one id: an id names what is wrong, in the language's
//! words, and two places share one only when one rule and one wrong and
//! right pair teach both. Each limit has an id of its own under `limit.`.
//!
//! The ids are the first language design's, the language redesign's new
//! ones (`specs/experience-language-redesign.md`, section 15) and one from
//! the machine document (section 4), each used for the refusal its
//! document describes. Every other id is proposed
//! here because no document has one, and is marked PROPOSED where it is
//! declared. How the ids were split from the broad ones before them, and
//! how they stand against the documents, is the appendix of
//! `plans/nux-error-reporting-plan.md`.

use std::borrow::Cow;
use std::cmp::Ordering;

use crate::hashed::HashMap;

use crate::limits::{MAX_REFUSALS, MAX_REPEATS};
use crate::read::Judge;
use crate::syntax::{Pos, Span};

/// One kind of refusal, a row that teaches: its stable id, the rule of
/// the language behind it, the remedy a place of it names when it has none
/// of its own yet, a small program refused with it, and the same program
/// corrected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    pub id: &'static str,
    /// What one mistake of this kind is, which decides how its refusals
    /// in one file are shown ([`shown`]).
    pub unit: Unit,
    /// The rule of the language, in one or two sentences, in the
    /// language's own words: what an agent carries to its next line. It is
    /// printed once for each id in a run.
    pub rule: &'static str,
    /// The kind's general remedy: what a place of it says when the
    /// compiler knows no more there than the rule. A kind raised at many
    /// places that differ in what to write ([`AT_EACH_PLACE`]) never
    /// gives it without an edit.
    pub fix: &'static str,
    /// The least program that is refused with this kind's id, and only
    /// with it, and the place that refusal covers.
    pub wrong: Example,
    /// `wrong` with the mistake corrected and nothing else changed: it
    /// compiles, its root the same.
    pub right: &'static [File],
}

/// What one mistake of a kind is, for what is shown ([`shown`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// Each place is a mistake. Refusals of the kind in one file that say
    /// the same, one id and one message, are one mistake written again:
    /// the first [`MAX_REPEATS`] are listed and the last of them counts
    /// the rest. Refusals that say different things, such as two names
    /// nothing declares, are different mistakes, and each is listed.
    Place,
    /// The mistake is how a whole file is written, such as its
    /// indentation in tabs or its blocks in braces, which the reader
    /// refuses at every line written so. Its refusals in one file are
    /// one: the first, with the next places as other places, counting
    /// the rest.
    File,
    /// The mistake is about the whole compile, not a place in a file: the
    /// root names no file handed in or declares no component, or the
    /// work ran out. Each is raised once at most, at the start of a file
    /// ([`ABOUT_A_WHOLE_FILE`]), and is always listed: it takes its place
    /// before the files share the cap.
    Compile,
}

/// A file of an example: its path as handed to the compiler, and its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct File {
    pub path: &'static str,
    pub text: &'static str,
}

/// A program refused with one kind's id: its files and root, the place the
/// refusal covers, the furthest stage that runs on it ([`Stage`]), and how
/// many spaces follow the text of the file `at` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Example {
    pub files: &'static [File],
    pub root: &'static str,
    pub at: Mark,
    pub stage: Stage,
    /// Spaces after the text of the file `at` names, as handed to the
    /// compiler: none but for a file past the longest the reader reads
    /// ([`LIMIT_SOURCE_BYTES`]), which a row cannot hold written out.
    pub padding: usize,
    /// The folder's other files, handed in beside the files of both the
    /// wrong program and the right one ([`crate::Asset`]): the pictures
    /// an `image` names. None for most kinds.
    pub assets: &'static [crate::Asset<'static>],
    /// The drawings handed in beside them, which the right program is
    /// handed too ([`crate::Drawing`]): the icons a `symbol` draws. None
    /// for most kinds.
    pub drawings: &'static [crate::Drawing<'static>],
    /// External `.pr` declaration library modules supplied beside the program's
    /// files, which the right program is handed too (`ExternalPackages`). None
    /// for most kinds.
    pub libraries: &'static [File],
    /// Whether this example is checked under the standalone target platform
    /// (`--standalone` / `platform = "standalone"`). False for most kinds.
    pub standalone: bool,
    /// Optional explicit [`crate::CatalogSpec`] override for this example.
    /// When `None`, falls back to `CatalogSpec::STANDALONE` if `standalone` is
    /// `true`, else `CatalogSpec::HOSTED`.
    pub catalog: Option<crate::CatalogSpec<'static>>,
    /// Optional explicit `[capabilities].required` list for this example.
    pub declared_capabilities: Option<&'static [&'static str]>,
}

/// The text a refusal covers, written by hand, never worked out by the
/// compiler: the file, as a refusal names it, the exact text, and which
/// occurrence of it in the file, from 0. Empty text marks a refusal about
/// a whole file, whose place is the file's start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub file: &'static str,
    pub text: &'static str,
    pub nth: usize,
}

impl Kind {
    /// The kind's general remedy, for a place that knows no more than
    /// the rule. Every call that raises a refusal takes a remedy, so a
    /// check does not compile without one; a refusal that carries this
    /// one says so ([`Refusal::general`]).
    pub fn remedy(self) -> Remedy {
        Remedy { text: Cow::Borrowed(self.fix), by: None, ways: 1 }
    }
}

/// Declares [`Written`] and the list of every one of its places, from one
/// list, so a place cannot be added to one and not the other.
macro_rules! written_places {
    ($($place:ident),* $(,)?) => {
        /// Each place of the compiler that writes a remedy of its own
        /// ([`Remedy::written`], [`Remedy::here`]): one name for each, which
        /// the refusal carries as data ([`Refusal::written`]). A test holds
        /// every one to a program that follows its remedy, matched with no
        /// arm for "anything else", so a place added here does not compile
        /// that test until it has its program.
        #[doc(hidden)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Written {
            $($place),*
        }

        impl Written {
            /// Every place, in the order declared.
            pub const ALL: &'static [Written] = &[$(Written::$place),*];
        }
    };
}

pub(self) use written_places;

pub(crate) mod helpers;
pub(crate) mod kinds;
mod written;

pub(crate) use helpers::*;
#[allow(unused_imports)]
pub(crate) use kinds::internal::*;
pub use kinds::public::*;

/// Every refusal kind listed for the references and `nux explain`, in its
/// declared `ORDER` (then module order for kinds without an `ORDER`).
pub const ALL: &[Kind] = &ordered::ALL;

mod ordered {
    #![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

    use super::{Kind, kinds};

    const COUNT: usize = kinds::ENTRIES.len();

    const fn comes_before(a: Option<u32>, b: Option<u32>) -> bool {
        match (a, b) {
            (Some(x), Some(y)) => x < y,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    const ORDER: [usize; COUNT] = {
        let mut indices = [0usize; COUNT];
        let mut init = 0;
        while init < COUNT {
            indices[init] = init;
            init += 1;
        }
        let mut i = 1;
        while i < COUNT {
            let index = indices[i];
            let key = kinds::ENTRIES[index].0;
            let mut j = i;
            while j > 0 && comes_before(key, kinds::ENTRIES[indices[j - 1]].0) {
                indices[j] = indices[j - 1];
                j -= 1;
            }
            indices[j] = index;
            i += 1;
        }
        indices
    };

    pub(super) const ALL: [Kind; COUNT] = {
        let mut out = [kinds::ENTRIES[0].1; COUNT];
        let mut i = 0;
        while i < COUNT {
            out[i] = kinds::ENTRIES[ORDER[i]].1;
            i += 1;
        }
        out
    };
}

/// A part of a value that a place holds to its own type: what a refused
/// value's path is made of ([`Refusal::path`]).
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathPart {
    /// An item of a list: a value of the type the list holds.
    Item,
    /// A branch of an `if`: the value of the place, when it is the one
    /// given.
    Branch,
    /// A case of a `match`, the same.
    Case,
}

/// What to do about one refusal: the `fix` it carries. Written at the
/// place that raises it. A remedy that is a fixed sentence is not copied
/// until its refusal is listed. A place gives either its kind's general
/// remedy ([`Kind::remedy`]) or one of its own ([`Remedy::written`],
/// [`Remedy::here`]), and the refusal says which ([`Refusal::general`]),
/// so a test holds every place of a kind in [`AT_EACH_PLACE`] to a remedy
/// of its own without reading the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remedy {
    text: Cow<'static, str>,
    /// The place that wrote it, for a remedy of a place's own.
    by: Option<Written>,
    /// How many ways of fixing it the sentence offers: one, unless it was
    /// written from a list of ways ([`Remedy::one_of`]).
    ways: usize,
}

impl Remedy {
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The bytes it allocated, which the place that made it charges: none
    /// for a fixed sentence.
    pub(crate) fn allocated(&self) -> usize {
        match &self.text {
            Cow::Borrowed(_) => 0,
            Cow::Owned(text) => text.len(),
        }
    }

    /// A remedy written for one place, `by`, with the program's own names
    /// in it.
    pub(crate) fn written(by: Written, text: String) -> Self {
        Self { text: Cow::Owned(text), by: Some(by), ways: 1 }
    }

    /// A remedy of one place, `by`, written whole, that offers `ways`
    /// ways to fix it: for a sentence whose ways are not a plain list.
    pub(crate) fn written_ways(by: Written, text: String, ways: usize) -> Self {
        Self { text: Cow::Owned(text), by: Some(by), ways: ways.max(1) }
    }

    /// A remedy of one place, `by`, that is a fixed sentence.
    pub(crate) const fn here(by: Written, text: &'static str) -> Self {
        Self { text: Cow::Borrowed(text), by: Some(by), ways: 1 }
    }

    /// A remedy of one place, `by`, that offers more than one way to fix
    /// it: its sentence is written from `ways`, joined with "or" between
    /// `lead` and `tail`, so it offers exactly the ways listed, and the
    /// refusal carries how many ([`Refusal::ways`]). A place that offers
    /// a way only where the checker would accept it leaves it out of the
    /// list otherwise.
    pub(crate) fn one_of(by: Written, lead: &str, ways: &[String], tail: &str) -> Self {
        let sentence = format!("{lead}{}{tail}", joined(ways));
        let mut chars = sentence.chars(); // unmetered: its first character is taken
        let first = chars.next().map(|first| first.to_uppercase().collect::<String>()).unwrap_or_default();
        Self { text: Cow::Owned(format!("{first}{}", chars.as_str())), by: Some(by), ways: ways.len().max(1) }
    }

    /// A remedy a row of the table of forms from other languages writes
    /// with the name given ([`crate::foreign`]): the table's own words,
    /// not a place of the compiler's.
    pub(crate) fn of_form(text: String) -> Self {
        Self { text: Cow::Owned(text), by: None, ways: 1 }
    }

    /// The place that wrote it, for a remedy of a place's own.
    pub(crate) const fn by(&self) -> Option<Written> {
        self.by
    }

    /// How many ways it offers.
    pub(crate) const fn ways(&self) -> usize {
        self.ways
    }

    fn into_text(self) -> String {
        self.text.into_owned()
    }
}

/// One place a program is refused: the file, the text that is wrong in
/// it, the kind's id, a message about this place, and what to do: the Nux
/// to put in place when the compiler knows it ([`Edit`]), what to do
/// otherwise, and the other places that explain it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub id: &'static str,
    /// The path of the file, as handed in or as a `use` names a shipped
    /// library, without `.pr`.
    pub file: String,
    /// The text that is wrong. It is empty only for a refusal about a
    /// whole file ([`ABOUT_A_WHOLE_FILE`]), at the file's start.
    pub at: Span,
    pub message: String,
    /// The Nux to put in place, when the compiler knows it.
    pub write: Option<Edit>,
    /// What to do, for this place.
    pub fix: String,
    /// Other places that explain it.
    pub also: Vec<Place>,
    /// How many more refusals in its file are the same mistake and are
    /// not listed: of its id with its message, or, for a kind whose
    /// mistake is a whole file ([`Unit::File`]), of its id. Each is
    /// counted here and not in [`Refused::more`].
    pub repeats: usize,
    /// The place of the compiler that wrote `fix`, when it is a remedy of
    /// that place's own: data a test reads, which neither form carries.
    #[doc(hidden)]
    pub written: Option<Written>,
    /// For a value refused inside a declared place, the parts from that
    /// place down to the value, outermost first: data a test reads, which
    /// neither form carries.
    #[doc(hidden)]
    pub path: Vec<PathPart>,
    /// How many ways of fixing it `fix` offers, each a different program:
    /// data a test reads, which neither form carries.
    #[doc(hidden)]
    pub ways: usize,
}

impl Refusal {
    /// Whether its `fix` is its kind's general remedy, the rule's own
    /// words, rather than one written for this place. The text form shows
    /// such a fix beside an edit only when there is no edit; the
    /// machine-readable form carries `fix` either way.
    pub fn general(&self) -> bool {
        kind_of(self.id).is_some_and(|kind| kind.fix == self.fix)
    }
}

/// Ways to fix a refusal, joined with "or": the words [`Remedy::one_of`]
/// writes its sentence from, which a message may say too.
pub(crate) fn joined(ways: &[String]) -> String {
    match ways.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, [only])) => format!("{only}, or {last}"),
        Some((last, rest)) => format!("{}, or {last}", rest.join(", ")), // unmetered: a place's own short list
    }
}

/// Text to put in place of a span of the refusal's own file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub at: Span,
    pub text: String,
}

/// Another place that explains a refusal, and what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub file: String,
    pub at: Span,
    pub note: String,
}

/// What a compile was refused with: the refusals listed, and the faults of
/// the compiler's own it met, each sorted by file path and place; how many
/// more of either were found and neither listed nor counted by a listed
/// refusal's `repeats`; the furthest stage that ran; and whether its work
/// ran out. What is listed and what is counted is decided by one
/// function, [`shown`], and is the same for every order the files are
/// handed in.
///
/// A fault takes its place in the one cap of [`MAX_REFUSALS`] with the
/// refusals, before the files share what is left, and `more` counts the
/// rest of both. How many were found is the refusals and faults listed,
/// their `repeats`, and `more`. A compile that met a fault is refused
/// whatever else it found, so every caller that handles a refusal handles
/// a fault too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub refusals: Vec<Refusal>,
    pub faults: Vec<Fault>,
    pub more: usize,
    pub stage: Stage,
    /// Whether `stage` ran out of work before it finished
    /// ([`LIMIT_WORK`]): what is listed was found before, and more may be
    /// refused once it is fixed. Set by the stage that ran out, never
    /// worked out from what is listed.
    pub ran_out: bool,
}

/// A fault of the compiler's own: a state it holds cannot happen, met as
/// it compiled a program, or a plan it wrote that its loader would not
/// take. It is not a refusal: nothing it names is wrong in the program,
/// and an author can do nothing about it but report it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    /// What failed, in the compiler's own words, for whoever fixes the
    /// compiler.
    pub detail: String,
    /// The place in the source the compiler was working on, when it was
    /// working on one.
    pub place: Option<Spot>,
}

/// A place in a file: its path, as a refusal names it, and the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spot {
    pub file: String,
    pub at: Span,
}

/// The furthest stage of the compiler that ran on a refused program, so
/// how far the compiler got. The checker runs on what the reader could
/// read, so a program the reader refused lines of is checked too; the
/// plan is written only for a program that checked clean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Reading the files: nothing was checked, as the root file was
    /// refused as a whole, or which of its components is the program was
    /// not read.
    Reading,
    /// Checking what the files say, with what the reader refused: no plan
    /// was written.
    Checking,
    /// Writing the plan of a program that checked clean.
    Writing,
}

impl Stage {
    /// Its name in the machine-readable form.
    pub fn name(self) -> &'static str {
        match self {
            Self::Reading => "reading",
            Self::Checking => "checking",
            Self::Writing => "writing",
        }
    }
}

/// A refusal as it is found, its file and the files of its other places
/// named by position. A path is written out only into the refusals
/// [`shown`] lists, and a remedy that is a fixed sentence is copied only
/// then, so however many refusals a long path has, it is copied at most
/// [`MAX_REFUSALS`] times for each.
pub(crate) struct Raised {
    pub file: usize,
    pub at: Span,
    pub kind: Kind,
    pub message: String,
    pub fix: Remedy,
    pub write: Option<Edit>,
    pub also: Vec<Seen>,
    /// The parts of a value refused inside a declared place
    /// ([`Refusal::path`]).
    pub path: Vec<PathPart>,
}

impl Raised {
    /// A refusal with no edit and no other place.
    pub fn new(file: usize, at: Span, kind: Kind, message: String, fix: Remedy) -> Self {
        Self { file, at, kind, message, fix, write: None, also: Vec::new(), path: Vec::new() }
    }

    /// What it allocated beyond itself, which the place that found it
    /// charges: its message, its remedy, its edit and its other places.
    pub fn allocated(&self) -> usize {
        let write = self.write.as_ref().map_or(0, |edit| edit.text.len());
        let also = self.also.iter().map(|seen| seen.note.len().saturating_add(1)).fold(0, usize::saturating_add); // unmetered: what this one refusal holds
        self.message.len().saturating_add(self.fix.allocated()).saturating_add(write).saturating_add(also)
    }
}

/// Another place that explains a refusal, its file named by position.
pub(crate) struct Seen {
    pub file: usize,
    pub at: Span,
    pub note: String,
}

/// A fault as it is met, its file named by position, as a [`Raised`] is.
pub(crate) struct Faulted {
    pub place: Option<(usize, Span)>,
    pub detail: String,
}

/// The place of a refusal about a whole file: its start, empty.
pub(crate) const WHOLE_FILE: Span = Span::new(Pos::new(1, 1), Pos::new(1, 1));

/// One of what [`shown`] takes: a refusal or a fault, with the path of its
/// file, none for a fault met at no place in the source.
struct Found<'p> {
    path: Option<&'p str>,
    one: One,
}

enum One {
    Refusal(Raised),
    Fault(Faulted),
}

/// What is the same place and the same refusal there ([`shown`], rule a):
/// the file's path, the place, and the id, or a fault's detail.
type Same<'p> = (Option<&'p str>, Pos, Pos, &'static str, Option<String>);

/// What is one mistake written again in one file ([`shown`], rule b):
/// the file's path, the id, and the message, but for a kind whose
/// mistake is a whole file ([`Unit::File`]).
type Again<'p, 'f> = (Option<&'p str>, &'static str, Option<&'f str>);

impl<'p> Found<'p> {
    /// Where it is: its place, or the start of no file for a fault met at
    /// no place.
    fn at(&self) -> (Pos, Pos) {
        match &self.one {
            One::Refusal(one) => (one.at.start, one.at.end),
            One::Fault(one) => one.place.map_or((Pos::default(), Pos::default()), |(_, at)| (at.start, at.end)),
        }
    }

    fn same(&self) -> Same<'p> {
        let (start, end) = self.at();
        match &self.one {
            One::Refusal(one) => (self.path, start, end, one.kind.id, None),
            One::Fault(one) => (self.path, start, end, "", Some(one.detail.clone())),
        }
    }

    /// Its kind's unit; a fault is a mistake of its own.
    fn unit(&self) -> Unit {
        match &self.one {
            One::Refusal(one) => one.kind.unit,
            One::Fault(_) => Unit::Place,
        }
    }

    /// Whether it is listed before the files share the cap: a refusal
    /// about the whole compile ([`Unit::Compile`]), or a fault of the
    /// compiler's own, which is never only counted while there is room.
    fn ahead(&self) -> bool {
        match &self.one {
            One::Refusal(one) => one.kind.unit == Unit::Compile,
            One::Fault(_) => true,
        }
    }

    /// The order everything is shown in, total over what each says: by
    /// the file's path (a fault at no place first), then the place, a
    /// refusal before a fault, then the id, the message or detail, the
    /// remedy, the edit and the other places. It never reads the order the
    /// files were handed in or the order things were found, so neither
    /// decides anything shown.
    fn order(&self, other: &Self, path: &impl Fn(usize) -> &'p str) -> Ordering {
        let seen = |found: &Self| {
            let also = match &found.one {
                One::Refusal(one) => one.also.as_slice(),
                One::Fault(_) => &[],
            };
            also.iter().map(|seen| (path(seen.file), seen.at.start, seen.at.end, seen.note.clone())).collect::<Vec<_>>() // unmetered: what one refusal holds
        };
        (self.path, self.at(), self.said())
            .cmp(&(other.path, other.at(), other.said()))
            .then_with(|| seen(self).cmp(&seen(other)))
    }

    /// What it says, in the order [`Found::order`] reads it.
    fn said(&self) -> (bool, &'static str, &str, &str, Option<(Pos, Pos, &str)>) {
        match &self.one {
            One::Refusal(one) => (false, one.kind.id, one.message.as_str(), one.fix.as_str(), one.write.as_ref().map(|edit| (edit.at.start, edit.at.end, edit.text.as_str()))),
            One::Fault(one) => (true, "", one.detail.as_str(), "", None),
        }
    }

}

/// What is shown of everything found: the reader's, the loader's and the
/// checker's refusals and the faults the emitter meets, already found
/// once for each place by the rules of each. Everything is found first,
/// then this one function decides what is listed and what is counted, by
/// these rules in this order:
///
/// a. Same id at the same place: one. Of refusals with one id at one
///    place of one file, and of faults with one detail at one place, the
///    first in [`Found::order`] is kept and the rest are not found again.
/// b. One mistake written again in one file is listed [`MAX_REPEATS`]
///    times. Refusals in one file with one id and one message are one
///    mistake ([`Unit::Place`]); the first [`MAX_REPEATS`] by place may be
///    listed, and the last one listed counts the rest of them in its
///    `repeats`. A kind whose mistake is how the whole file is written
///    ([`Unit::File`]) is listed once in a file, at its first place, with
///    the next places as other places and the rest counted.
/// c. A refusal about the whole compile ([`Unit::Compile`]) and a fault
///    of the compiler's own are listed first, each on its own: they take
///    their places in the cap of [`MAX_REFUSALS`] before the files share
///    it (past the cap, the first by [`Found::order`]). The rest of the
///    cap is shared by the files: what may be listed is taken from each
///    file in turn, the files in path order and from each its next in
///    place order, until the cap is reached, so one file with many does
///    not hide the others. What is listed is then sorted by file path and
///    place ([`Found::order`]).
/// d. `more` is how many were found (after rule a) and neither listed nor
///    counted by a `repeats`.
/// e. No edit is listed that the reader does not read: each listed
///    refusal's edit is put in place alone in its file's text, given by
///    `text`, and read by the reader the compile reads with ([`Judge`]); an
///    edit after which the reader refuses something on the lines it
///    writes that it did not refuse there before is dropped, and the
///    refusal keeps its fix. A refusal whose file's text is not given
///    lists no edit.
///
/// Each refusal names its file by position until it is listed, and only
/// those listed are written out with their file's path, given by `path`.
/// Nothing reads the order things were found or the files handed in, so
/// what is shown is the same for every order. The work is linear in how
/// many were found: each is looked up in two maps once, and only those
/// that may be listed are sorted, at most [`MAX_REFUSALS`] files and
/// [`MAX_REFUSALS`] of each.
pub(crate) fn shown<'p, 't>(refusals: Vec<Raised>, faults: Vec<Faulted>, path: impl Fn(usize) -> &'p str, text: impl Fn(usize) -> Option<&'t str>, stage: Stage) -> Refused {
    let order = |one: &Found<'p>, other: &Found<'p>| one.order(other, &path);
    // a. Same id at the same place: one.
    let mut found: Vec<Found<'p>> = Vec::with_capacity(refusals.len().saturating_add(faults.len()));
    let mut places: HashMap<Same<'p>, usize> = HashMap::new();
    let refusals = refusals.into_iter().map(|one| Found { path: Some(path(one.file)), one: One::Refusal(one) }); // unmetered: what was found, charged as it was found
    let faults = faults.into_iter().map(|one| Found { path: one.place.map(|(file, _)| path(file)), one: One::Fault(one) }); // unmetered: as above
    for one in refusals.chain(faults) { // unmetered: as above
        let same = one.same();
        match places.get(&same) {
            Some(&index) => {
                if let Some(kept) = found.get_mut(index).filter(|kept| order(&one, kept).is_lt()) {
                    *kept = one;
                }
            }
            None => {
                places.insert(same, found.len());
                found.push(one);
            }
        }
    }
    // b. One mistake written again in one file: each group's first
    // [`MAX_REPEATS`] by place, and how many it holds.
    let mut groups: Vec<Group> = Vec::new();
    let mut group_of: Vec<usize> = Vec::with_capacity(found.len());
    let mut again: HashMap<Again<'p, '_>, usize> = HashMap::new();
    for (index, one) in found.iter().enumerate() { // unmetered: as above
        let key = match &one.one {
            One::Refusal(refusal) if !one.ahead() => Some((one.path, refusal.kind.id, (refusal.kind.unit == Unit::Place).then_some(refusal.message.as_str()))),
            One::Refusal(_) | One::Fault(_) => None,
        };
        let group = match key.map(|key| (again.get(&key).copied(), key)) {
            Some((Some(group), _)) => group,
            Some((None, key)) => {
                again.insert(key, groups.len());
                groups.push(Group::new(one.unit()));
                groups.len().saturating_sub(1)
            }
            None => {
                groups.push(Group::new(one.unit()));
                groups.len().saturating_sub(1)
            }
        };
        group_of.push(group);
        if let Some(group) = groups.get_mut(group) {
            group.add(index, |a, b| found.get(a).zip(found.get(b)).is_some_and(|(a, b)| order(a, b).is_lt()));
        }
    }
    // c. What is listed first, then what may be listed, by file: up to
    // [`MAX_REPEATS`] of each group, one of a whole-file kind's; then the
    // first [`MAX_REFUSALS`] files by path, and the first [`MAX_REFUSALS`]
    // of each by place, taken in turn.
    let by_place = |a: &usize, b: &usize| match (found.get(*a), found.get(*b)) {
        (Some(a), Some(b)) => order(a, b),
        _ => a.cmp(b),
    };
    let mut ahead: Vec<usize> = Vec::new();
    let mut files: Vec<(Option<&'p str>, Vec<usize>)> = Vec::new();
    let mut file_of: HashMap<Option<&'p str>, usize> = HashMap::new();
    for group in &groups { // unmetered: one for each group, at most one for each found
        for index in group.listable() { // unmetered: at most MAX_REPEATS
            let Some(one) = found.get(index) else { continue };
            if one.ahead() {
                ahead.push(index);
                continue;
            }
            let file = *file_of.entry(one.path).or_insert_with(|| {
                files.push((one.path, Vec::new()));
                files.len().saturating_sub(1)
            });
            if let Some((_, listable)) = files.get_mut(file) {
                listable.push(index);
            }
        }
    }
    let by_path = |a: &(Option<&'p str>, Vec<usize>), b: &(Option<&'p str>, Vec<usize>)| a.0.cmp(&b.0);
    if files.len() > MAX_REFUSALS {
        files.select_nth_unstable_by(MAX_REFUSALS, by_path);
        files.truncate(MAX_REFUSALS);
    }
    files.sort_by(by_path); // unmetered: at most MAX_REFUSALS
    if ahead.len() > MAX_REFUSALS {
        ahead.select_nth_unstable_by(MAX_REFUSALS, by_place);
        ahead.truncate(MAX_REFUSALS);
    }
    for (_, listable) in &mut files { // unmetered: at most MAX_REFUSALS
        if listable.len() > MAX_REFUSALS {
            listable.select_nth_unstable_by(MAX_REFUSALS, by_place);
            listable.truncate(MAX_REFUSALS);
        }
        listable.sort_by(by_place); // unmetered: at most MAX_REFUSALS
    }
    let mut listed: Vec<usize> = ahead;
    for turn in 0..MAX_REFUSALS { // unmetered: at most MAX_REFUSALS turns
        let before = listed.len();
        if before == MAX_REFUSALS {
            break;
        }
        for (_, listable) in &files { // unmetered: at most MAX_REFUSALS
            if let Some(&index) = listable.get(turn).filter(|_| listed.len() < MAX_REFUSALS) {
                listed.push(index);
            }
        }
        if listed.len() == before || listed.len() == MAX_REFUSALS {
            break;
        }
    }
    listed.sort_by(by_place); // unmetered: at most MAX_REFUSALS
    // How many of each group are listed, and the last of them, which
    // counts the rest.
    let mut last: HashMap<usize, (usize, usize)> = HashMap::new();
    for &index in &listed { // unmetered: at most MAX_REFUSALS
        let Some(&group) = group_of.get(index) else { continue };
        let entry = last.entry(group).or_insert((0, index));
        *entry = (entry.0.saturating_add(1), index);
    }
    let mut counted = 0usize;
    let mut written: Vec<(usize, usize, Vec<(usize, Span)>)> = Vec::with_capacity(listed.len());
    for &index in &listed { // unmetered: at most MAX_REFUSALS
        let Some(group) = group_of.get(index).and_then(|&group| Some((group, groups.get(group)?))) else { continue };
        let (listed_of_group, last_of_group) = last.get(&group.0).copied().unwrap_or((0, index));
        let repeats = if last_of_group == index { group.1.count.saturating_sub(listed_of_group) } else { 0 };
        counted = counted.saturating_add(repeats);
        // A whole-file kind's next places, as other places.
        let next = match group.1.unit {
            Unit::File => group.1.first.iter().skip(1).filter_map(|next| next.and_then(|next| found.get(next))).filter_map(|next| match &next.one {
                One::Refusal(one) => Some((one.file, one.at)),
                One::Fault(_) => None,
            }).collect(), // unmetered: at most MAX_REPEATS
            Unit::Place | Unit::Compile => Vec::new(),
        };
        written.push((index, repeats, next));
    }
    let more = found.len().saturating_sub(listed.len()).saturating_sub(counted);
    let mut found: Vec<Option<Found<'p>>> = found.into_iter().map(Some).collect(); // unmetered: as above
    let mut refused = Refused { refusals: Vec::new(), faults: Vec::new(), more, stage, ran_out: false };
    // e. Each edit listed reads: the reader that read its file judges it
    // ([`Judge`]), each file once, and an edit it does not take is dropped,
    // the refusal keeping its fix. At most [`MAX_REFUSALS`] edits and as
    // many files, so at most twice [`MAX_REFUSALS`] reads, each of a text
    // under the reader's limit of length; none when no edit is listed.
    let mut judges: Vec<(usize, Option<Judge<'t>>)> = Vec::new();
    for (index, repeats, next) in written { // unmetered: at most MAX_REFUSALS
        let Some(one) = found.get_mut(index).and_then(Option::take) else { continue };
        match one.one {
            One::Refusal(one) => {
                let mut also: Vec<Place> = one
                    .also
                    .into_iter() // unmetered: what one listed refusal holds
                    .map(|seen| Place { file: path(seen.file).to_string(), at: seen.at, note: seen.note })
                    .collect();
                also.extend(next.into_iter().map(|(file, at)| Place { file: path(file).to_string(), at, note: AGAIN.to_string() })); // unmetered: at most MAX_REPEATS
                let write = one.write.filter(|edit| {
                    let at = match judges.iter().position(|(file, _)| *file == one.file) { // unmetered: at most MAX_REFUSALS
                        Some(at) => at,
                        None => {
                            judges.push((one.file, text(one.file).map(Judge::new)));
                            judges.len().saturating_sub(1)
                        }
                    };
                    judges.get(at).and_then(|(_, judge)| judge.as_ref()).is_some_and(|judge| judge.reads(edit))
                });
                let written = one.fix.by();
                let ways = one.fix.ways();
                refused.refusals.push(Refusal {
                    id: one.kind.id,
                    file: path(one.file).to_string(),
                    at: one.at,
                    message: one.message,
                    write,
                    fix: one.fix.into_text(),
                    also,
                    repeats,
                    written,
                    path: one.path,
                    ways,
                });
            }
            One::Fault(one) => refused.faults.push(Fault {
                detail: one.detail,
                place: one.place.map(|(file, at)| Spot { file: path(file).to_string(), at }),
            }),
        }
    }
    refused
}

/// The note of another place where a whole-file kind's mistake is
/// written ([`Unit::File`]).
const AGAIN: &str = "the same is written here";

/// Refusals that are one mistake written again in one file ([`shown`],
/// rule b), or one fault: how many there are, and the first
/// [`MAX_REPEATS`] by place.
struct Group {
    unit: Unit,
    count: usize,
    first: [Option<usize>; MAX_REPEATS],
}

impl Group {
    fn new(unit: Unit) -> Self {
        Self { unit, count: 0, first: [None; MAX_REPEATS] }
    }

    /// Counts `index`, and keeps it among the first by `before`.
    fn add(&mut self, index: usize, before: impl Fn(usize, usize) -> bool) {
        self.count = self.count.saturating_add(1);
        let mut carried = Some(index);
        for slot in &mut self.first { // unmetered: MAX_REPEATS slots
            match (*slot, carried) {
                (None, _) => {
                    *slot = carried;
                    return;
                }
                (Some(held), Some(new)) if before(new, held) => {
                    *slot = Some(new);
                    carried = Some(held);
                }
                _ => {}
            }
        }
    }

    /// What of it may be listed: its first [`MAX_REPEATS`], or the first
    /// of a whole-file kind.
    fn listable(&self) -> impl Iterator<Item = usize> + '_ {
        let listed = match self.unit {
            Unit::Place | Unit::Compile => MAX_REPEATS,
            Unit::File => 1,
        };
        self.first.iter().take(listed).flatten().copied()
    }
}

/// One refusal on its own, as a stage gives when it stops at a limit.
pub(crate) fn alone(kind: Kind, file: &str, at: Span, message: String, fix: Remedy, stage: Stage) -> Refused {
    let written = fix.by();
    let ways = fix.ways();
    let refusal = Refusal { id: kind.id, file: file.to_string(), at, message, write: None, fix: fix.into_text(), also: Vec::new(), repeats: 0, written, path: Vec::new(), ways };
    Refused { refusals: vec![refusal], faults: Vec::new(), more: 0, stage, ran_out: false }
}

/// One fault on its own, as the emitter gives when the loader refuses the
/// plan it wrote for what no rule of the language accounts for.
pub(crate) fn fault_alone(detail: String, place: Option<Spot>, stage: Stage) -> Refused {
    Refused { refusals: Vec::new(), faults: vec![Fault { detail, place }], more: 0, stage, ran_out: false }
}

/// The kind with this id: a row of [`ALL`], or of the table of forms from
/// other languages ([`crate::foreign::TABLE`]).
pub fn kind_of(id: &str) -> Option<Kind> {
    kinds().find(|kind| kind.id == id)
}

/// Every kind: [`ALL`], then each row of the table of forms from other
/// languages, as the kind it is.
pub fn kinds() -> impl Iterator<Item = Kind> {
    ALL.iter().copied().chain(crate::foreign::TABLE.iter().map(|row| row.kind))
}

/// Whether the reader gives refusals of this id: a kind of [`READ`], or a
/// row of the table of forms from other languages that one of the
/// reader's places looks up.
pub fn reader_gives(id: &str) -> bool {
    READ.iter().any(|kind| kind.id == id) || crate::foreign::row(id).is_some_and(|row| row.found.iter().any(|place| place.reader()))
}

/// What is shown ([`shown`]) as a function of what was found, held to its
/// rules over every list of a small alphabet up to a length, and over a
/// family of lists large enough to meet both caps.
#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    /// The files' paths by position, not in path order, so an order by
    /// position is caught.
    const PATHS: [&str; 3] = ["b", "a", "c"];

    /// The kinds: two whose mistake is a place, one whose mistake is the
    /// file, and one about the whole compile.
    const KINDS: [Kind; 4] = [NAME_UNKNOWN, TYPE_MISMATCH, SYNTAX_BAD_INDENT, LIMIT_WORK];

    /// The position of [`LIMIT_WORK`] in [`KINDS`].
    const COMPILE: usize = 3;

    /// One thing found: its file, line, kind, which of two messages, and
    /// whether it carries an edit.
    type Atom = (usize, u32, usize, usize, bool);

    fn raised(&(file, line, kind, message, edit): &Atom) -> Raised {
        let at = Span::new(Pos::new(line, 1), Pos::new(line, 4));
        let mut one = Raised::new(file, at, KINDS[kind], format!("message {message}"), KINDS[kind].remedy());
        one.write = edit.then(|| Edit { at, text: format!("edit {line}") });
        one
    }

    fn path(file: usize) -> &'static str {
        PATHS.get(file).copied().unwrap_or("")
    }

    fn show(atoms: &[Atom], faults: &[Option<(usize, u32)>]) -> Refused {
        let faults = faults.iter().map(|place| Faulted { place: place.map(|(file, line)| (file, Span::new(Pos::new(line, 1), Pos::new(line, 2)))), detail: "fault".to_string() }).collect();
        shown(atoms.iter().map(raised).collect(), faults, path, |_| None, Stage::Checking)
    }

    /// Every rule of [`shown`] that can be stated without it, for one
    /// list and the faults with it.
    fn holds(atoms: &[Atom], faults: &[Option<(usize, u32)>]) {
        let refused = show(atoms, faults);
        let listed = refused.refusals.len() + refused.faults.len();
        // a. One for each id and place: what was found, counted by hand.
        let mut distinct: Vec<(usize, u32, usize)> = atoms.iter().map(|&(file, line, kind, _, _)| (file, line, kind)).collect();
        distinct.sort_unstable();
        distinct.dedup();
        let mut fault_places = faults.to_vec();
        fault_places.sort_unstable();
        fault_places.dedup();
        let found = distinct.len() + fault_places.len();
        // Nothing shown twice.
        let mut seen: Vec<(&str, Pos, &str)> = refused.refusals.iter().map(|one| (one.file.as_str(), one.at.start, one.id)).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), refused.refusals.len(), "{atoms:?}: {refused:#?}");
        // At most the cap.
        assert!(listed <= MAX_REFUSALS, "{atoms:?}: {refused:#?}");
        // Shown, counted by a repeat, and more: everything found.
        let repeats: usize = refused.refusals.iter().map(|one| one.repeats).sum();
        assert_eq!(listed + repeats + refused.more, found, "{atoms:?}: {refused:#?}");
        // Every refusal about the whole compile and every fault is shown,
        // while they fit in the cap; they take their places first.
        let compile: Vec<&(usize, u32, usize)> = distinct.iter().filter(|atom| atom.2 == COMPILE).collect();
        let ahead = compile.len() + fault_places.len();
        if ahead <= MAX_REFUSALS {
            for &&(file, line, _) in &compile {
                assert!(refused.refusals.iter().any(|one| one.id == LIMIT_WORK.id && (one.file.as_str(), one.at.start.line) == (path(file), line)), "{atoms:?}: {refused:#?}");
            }
            assert_eq!(refused.faults.len(), fault_places.len(), "{atoms:?}: {refused:#?}");
        }
        let room = MAX_REFUSALS.saturating_sub(ahead);
        // Every file with a refusal at a place has one shown, when the
        // files are few enough for the room the cap leaves.
        let placed: Vec<&Atom> = atoms.iter().filter(|atom| atom.2 != COMPILE).collect();
        let mut files: Vec<usize> = placed.iter().map(|atom| atom.0).collect();
        files.sort_unstable();
        files.dedup();
        if files.len() <= room {
            for file in &files {
                assert!(refused.refusals.iter().any(|one| one.file == path(*file) && one.id != LIMIT_WORK.id), "{atoms:?}: {refused:#?}");
            }
        }
        // The first refusal of the program at a place, by path and place,
        // is shown, when there is room.
        if let Some(first) = placed.iter().map(|&&(file, line, _, _, _)| (path(file), line)).min().filter(|_| room > 0) {
            assert!(refused.refusals.iter().any(|one| one.id != LIMIT_WORK.id && (one.file.as_str(), one.at.start.line) == first), "{atoms:?}: {refused:#?}");
        }
        // Shown in order of path and place.
        let order: Vec<(&str, Pos, &str)> = refused.refusals.iter().map(|one| (one.file.as_str(), one.at.start, one.id)).collect();
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(order, sorted, "{atoms:?}");
        // One mistake written again is listed at most three times, and a
        // whole file's once.
        for one in &refused.refusals {
            let again = refused.refusals.iter().filter(|other| other.file == one.file && other.id == one.id && (one.id == SYNTAX_BAD_INDENT.id || other.message == one.message)).count();
            let most = if one.id == SYNTAX_BAD_INDENT.id { 1 } else { MAX_REPEATS };
            assert!(again <= most, "{atoms:?}: {refused:#?}");
        }
        // The same whatever order it was found in.
        let mut reversed = atoms.to_vec();
        reversed.reverse();
        let mut faults_reversed = faults.to_vec();
        faults_reversed.reverse();
        assert_eq!(show(&reversed, &faults_reversed), refused, "{atoms:?}");
        // Every turn of a short list; two of a long one.
        let turns: Vec<usize> = if atoms.len() <= 6 { (1..atoms.len()).collect() } else { vec![1, atoms.len() / 2] };
        for turn in turns {
            let mut turned = atoms.to_vec();
            turned.rotate_left(turn);
            assert_eq!(show(&turned, faults), refused, "{atoms:?} turned {turn}");
        }
    }

    /// Every list of up to three of an alphabet of 2 files, 2 lines, 3
    /// kinds, 2 messages and an edit or none; those of up to two also
    /// with a fault at no place, or one at a place.
    #[test]
    fn every_short_list_is_shown_by_the_rules() {
        let mut alphabet: Vec<Atom> = Vec::new();
        for file in 0..2 {
            for line in 1..=2 {
                for kind in 0..3 {
                    for message in 0..2 {
                        for edit in [false, true] {
                            alphabet.push((file, line, kind, message, edit));
                        }
                    }
                }
            }
            // A refusal about the whole compile is raised at the start of
            // a file, once.
            alphabet.push((file, 1, COMPILE, 0, false));
        }
        let fault_sets: [&[Option<(usize, u32)>]; 3] = [&[], &[None], &[Some((1, 2))]];
        let mut lists: Vec<Vec<Atom>> = vec![Vec::new()];
        for _ in 0..3 {
            let longer: Vec<Vec<Atom>> = lists.iter().filter(|list| list.len() == lists.last().map_or(0, Vec::len)).flat_map(|list| alphabet.iter().map(move |atom| [list.as_slice(), &[*atom]].concat())).collect();
            lists.extend(longer);
        }
        for list in &lists {
            for faults in fault_sets.iter().take(if list.len() < 3 { 3 } else { 1 }) {
                holds(list, faults);
            }
        }
    }

    /// Lists large enough to meet the cap and the repeats: each of the
    /// six pairs of a file and a kind found 0, 2, 4 or 30 times, on lines
    /// that follow each other, with one message or two; and with the work
    /// run out in the file last by path, and a fault.
    #[test]
    fn large_lists_are_shown_by_the_rules() {
        const COUNTS: [u32; 4] = [0, 2, 4, 30];
        for case in 0..COUNTS.len().pow(6) {
            for messages in [1, 2] {
                let mut atoms = Vec::new();
                let mut rest = case;
                for pair in 0..6 {
                    let count = COUNTS[rest % COUNTS.len()];
                    rest /= COUNTS.len();
                    let (file, kind) = (pair / 2, [0, 2][pair % 2]);
                    for line in 1..=count {
                        atoms.push((file, line, kind, (line as usize) % messages, line % 3 == 0));
                    }
                }
                holds(&atoms, &[]);
                if messages == 2 {
                    atoms.push((2, 1, COMPILE, 0, false));
                    holds(&atoms, &[Some((1, 40))]);
                }
            }
        }
    }

    /// Many files, each with mistakes, that sort before the root, whose
    /// work ran out: the work running out is listed, the cap holds, and
    /// so does the count.
    #[test]
    fn the_whole_compile_is_always_shown() {
        let paths: Vec<String> = (0..30).map(|file| format!("a{file:02}")).chain(["main".to_string()]).collect();
        let path = |file: usize| paths.get(file).map_or("", String::as_str);
        let root = paths.len() - 1;
        let mut found: Vec<Raised> = (0..root).flat_map(|file| (1..=3).map(move |line| (file, line))).map(|(file, line)| {
            Raised::new(file, Span::new(Pos::new(line, 1), Pos::new(line, 4)), NAME_UNKNOWN, format!("name {line}"), NAME_UNKNOWN.remedy())
        }).collect();
        found.push(Raised::new(root, WHOLE_FILE, LIMIT_WORK, "out".to_string(), LIMIT_WORK.remedy()));
        let refused = shown(found, Vec::new(), path, |_| None, Stage::Checking);
        assert_eq!(refused.refusals.len(), MAX_REFUSALS);
        assert!(refused.refusals.iter().any(|one| one.id == LIMIT_WORK.id && one.file == "main"), "{refused:#?}");
        assert_eq!(refused.refusals.len() + refused.more, root * 3 + 1);
    }

    /// One mistake written forty times in one file: three listed, the
    /// last counting the rest; forty different ones: the cap, nothing
    /// counted by a repeat. A whole file's mistake: one, with its next
    /// places.
    #[test]
    fn repeats_are_counted_and_different_mistakes_are_not() {
        let same: Vec<Atom> = (1..=40).map(|line| (0, line, 0, 0, false)).collect();
        let refused = show(&same, &[]);
        assert_eq!(refused.refusals.iter().map(|one| (one.at.start.line, one.repeats)).collect::<Vec<_>>(), [(1, 0), (2, 0), (3, 37)]);
        assert_eq!(refused.more, 0);
        let different: Vec<Raised> = (1..=40)
            .map(|line| Raised::new(0, Span::new(Pos::new(line, 1), Pos::new(line, 4)), NAME_UNKNOWN, format!("name {line}"), NAME_UNKNOWN.remedy()))
            .collect();
        let refused = shown(different, Vec::new(), path, |_| None, Stage::Checking);
        assert_eq!(refused.refusals.len(), MAX_REFUSALS);
        assert!(refused.refusals.iter().all(|one| one.repeats == 0));
        assert_eq!(refused.more, 40 - MAX_REFUSALS);
        let file: Vec<Atom> = (1..=40).map(|line| (0, line, 2, (line % 2) as usize, false)).collect();
        let refused = show(&file, &[]);
        assert_eq!(refused.refusals.len(), 1);
        let one = &refused.refusals[0];
        assert_eq!((one.at.start.line, one.repeats, one.also.iter().map(|place| place.at.start.line).collect::<Vec<_>>()), (1, 39, vec![2, 3]));
    }

    /// An edit is listed only when the reader reads the text it writes
    /// ([`Judge`]): one that leaves a line the reader refuses is dropped,
    /// and the refusal keeps its fix; with no text given, none is listed.
    #[test]
    fn an_edit_the_reader_does_not_read_is_dropped() {
        const TEXT: &str = "component App\n  state count = 1\n";
        // The `1`.
        let at = Span::new(Pos::new(2, 17), Pos::new(2, 18));
        let show = |write: &str, text: Option<&'static str>| {
            let mut one = Raised::new(0, at, TYPE_MISMATCH, "message".to_string(), TYPE_MISMATCH.remedy());
            one.write = Some(Edit { at, text: write.to_string() });
            shown(vec![one], Vec::new(), |_| "main", |_| text, Stage::Checking)
        };
        assert_eq!(show("2", Some(TEXT)).refusals[0].write, Some(Edit { at, text: "2".to_string() }));
        let unclosed = show("(2", Some(TEXT));
        assert_eq!(unclosed.refusals[0].write, None);
        assert!(unclosed.refusals[0].general());
        assert_eq!(show("2", None).refusals[0].write, None);
        // A span past the text is no edit of it.
        let past = Span::new(Pos::new(9, 1), Pos::new(9, 2));
        let mut one = Raised::new(0, at, TYPE_MISMATCH, "message".to_string(), TYPE_MISMATCH.remedy());
        one.write = Some(Edit { at: past, text: "2".to_string() });
        assert_eq!(shown(vec![one], Vec::new(), |_| "main", |_| Some(TEXT), Stage::Checking).refusals[0].write, None);
    }

    /// Every collected refusal kind file has a non-empty, unique id (including
    /// macro-computed ids that static scanning cannot evaluate).
    #[test]
    fn each_kind_file_has_a_unique_non_empty_id() {
        let mut seen: HashMap<&'static str, &'static str> = HashMap::new();
        for &(file, kind) in kinds::KIND_FILES {
            assert!(!kind.id.is_empty(), "{file} has an empty refusal id");
            if let Some(prev) = seen.insert(kind.id, file) {
                panic!("duplicate refusal id `{}` in {prev} and {file}", kind.id);
            }
        }
    }
}
