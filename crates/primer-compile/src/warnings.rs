//! Every warning the compiler gives, with its id and the fix it names, in
//! one table. A warning is something the compiler found in a program that
//! compiles: it fails nothing, the program's plan is written and its tests
//! run, and it names its place and its fix as a refusal does. No other
//! file spells a warning's id.
//!
//! Warnings are found where the plan is finished, from the checked program
//! and the plan's tables ([`of`]). A program the compiler refuses has none,
//! refused as it is checked or as its plan is written. They travel beside
//! the compiler's result, never inside it ([`crate::emit_with_warnings`]).
//!
//! The word an author reads for one is written here once ([`WORD`] and the
//! names beside it): the forms that print warnings, `nux check` and
//! `nux explain` read it from here.

use std::borrow::Cow;
use std::cmp::Ordering;

use primer_plan::Tables;

use crate::check::meter::{self, Meter};
use crate::checked::Checked;
use crate::hashed::HashMap;
use crate::limits::MAX_WARNINGS;
use crate::read::Judge;
use crate::refusals::{Edit, File, Mark, Place, Seen};
use crate::syntax::{Pos, Span};

mod exit_animation_placement;
mod keyframes_off_frame;
mod keyframes_quantize_alone;
mod media_empty;
pub(crate) mod media_unused_resource;
mod move_nothing_flies;
mod move_transfer_breaks;
mod mutation_dead_none;
mod mutation_unhandled_failure;
mod operation_unused_need;
mod svg_group_opacity;
mod system_fake_keyboard;
mod system_fake_os_sheet;
mod system_fake_permission_alert;
mod system_ui_shared;
mod take_unused;
mod target_web_only;
mod text_ellipsis_wraps;
pub(crate) mod unused_component;
mod web_checkout_slot_missing;
mod web_product_missing_web_id;

pub use unused_component::{SvgMetrics, UnusedComponent};

/// The word an author reads for a warning, `()` for one and `(plural)`
/// for many, as a literal a `concat!` can take: what [`WORD`] and the
/// names beside it are, and what a table of fixed text elsewhere writes it
/// with.
#[doc(hidden)]
#[macro_export]
macro_rules! warning_word {
    () => {
        "warning"
    };
    (plural) => {
        "warnings"
    };
}

/// The word for one warning.
pub const WORD: &str = crate::warning_word!();

/// The word for more than one.
pub const PLURAL: &str = crate::warning_word!(plural);

/// The field of a compiled program's JSON form that lists its warnings.
pub const FIELD: &str = crate::warning_word!(plural);

/// The field of a compiled program's JSON form that counts the warnings
/// found and not listed.
pub const MORE_FIELD: &str = concat!("more_", crate::warning_word!(plural));

/// One kind of warning, a row that teaches: its stable id, the rule of the
/// language behind it, the fix a place of it names when it has none of its
/// own, a small program that gets it, and the same program with the fix
/// made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    pub id: &'static str,
    /// The rule, in one or two sentences, in the language's own words. It
    /// is printed once for each id in a run.
    pub rule: &'static str,
    /// The kind's general fix, for a place that knows no more than the
    /// rule.
    pub fix: &'static str,
    /// The least program that gets this warning, and only it, and the
    /// place it is given at.
    pub warned: Example,
    /// `warned` with the fix made and nothing else changed: it compiles
    /// with no warning, its root and its other files the same.
    pub quiet: &'static [File],
}

/// A program that gets one kind's warning: its files and root, the place
/// the warning is given at, and the folder's other files, handed in beside
/// the files of both the warned program and the quiet one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Example {
    pub files: &'static [File],
    pub root: &'static str,
    pub at: Mark,
    pub assets: &'static [crate::Asset<'static>],
    pub targets: &'static [&'static str],
}

/// One place the compiler warns about: the file, the text it is about, the
/// kind's id, a message about this place, and what to do: the Nux to put
/// in place when the compiler knows it ([`Edit`]), what to do otherwise,
/// and the other places that explain it. The fields of a refusal, less the
/// count of others like it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub id: &'static str,
    /// The path of the file, as handed in or as a `use` names a shipped
    /// library, without `.pr`.
    pub file: String,
    pub at: Span,
    pub message: String,
    /// The Nux to put in place, in the warning's own file, when the
    /// compiler knows it.
    pub write: Option<Edit>,
    /// What to do, for this place.
    pub fix: String,
    /// Other places that explain it.
    pub also: Vec<Place>,
}

impl Warning {
    /// Whether its `fix` is its kind's general one, which the text form
    /// shows beside an edit only when there is no edit.
    pub fn general(&self) -> bool {
        kind_of(self.id).is_some_and(|kind| kind.fix == self.fix)
    }
}

/// What a compile warns about: the warnings listed, sorted by file path
/// and place, and how many more were found and not listed. What is listed
/// and what is counted is decided by one function, [`listed`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Warnings {
    pub warnings: Vec<Warning>,
    pub more: usize,
}

impl Warnings {
    /// Whether nothing was found.
    pub fn is_empty(&self) -> bool {
        self.warnings.is_empty() && self.more == 0
    }
}

// A kind is admitted only if every program it fires on has an edit that is right for what the author meant. A warning cannot be silenced, so one that fires on a program the author meant as written is a bug in the kind.
/// Every kind of warning, in the order their finders run ([`FINDERS`]).
pub const ALL: &[Kind] = &[move_nothing_flies::KIND, move_transfer_breaks::KIND, svg_group_opacity::KIND, keyframes_off_frame::KIND, keyframes_quantize_alone::KIND, take_unused::KIND, text_ellipsis_wraps::KIND, exit_animation_placement::KIND, media_empty::KIND, media_unused_resource::KIND, unused_component::KIND, web_product_missing_web_id::KIND, web_checkout_slot_missing::KIND, system_fake_permission_alert::KIND, system_fake_os_sheet::KIND, system_fake_keyboard::KIND, target_web_only::KIND, operation_unused_need::KIND, mutation_unhandled_failure::KIND, mutation_dead_none::KIND];

/// The kind with this id.
pub fn kind_of(id: &str) -> Option<Kind> {
    ALL.iter().copied().find(|kind| kind.id == id) // unmetered: the table's rows
}

/// What looks for one kind's warnings: given the checked program, the
/// tables of its finished plan and a meter of the warnings' own, it gives
/// what it found, each charged to the meter as it is found. Once the meter
/// runs out it stops and gives what it found so far: a warning never
/// refuses a program.
type Finder = fn(&Checked, &Tables, &Meter) -> Vec<Warned>;

/// Each kind's finder, in the order of [`ALL`]. A kind is a file of its own
/// under `src/warnings/`, declared as a module of this one, holding its row
/// and its finder; its finder is listed here at its row's place in [`ALL`].
/// It is admitted when its row meets every test of the table
/// (`tests/warnings.rs`, and `nux-cli`'s tests of `nux check` and
/// `nux explain`), and every loop of it charges the meter as the
/// emitter's do.
const FINDERS: &[Finder] = &[move_nothing_flies::find, move_transfer_breaks::find, svg_group_opacity::find, keyframes_off_frame::find, keyframes_quantize_alone::find, take_unused::find, text_ellipsis_wraps::find, exit_animation_placement::find, media_empty::find, media_unused_resource::find, unused_component::find, web_product_missing_web_id::find, web_checkout_slot_missing::find, system_fake_permission_alert::find, system_fake_os_sheet::find, system_fake_keyboard::find, target_web_only::find, operation_unused_need::find, mutation_unhandled_failure::find, mutation_dead_none::find];

/// A warning as it is found, its file and the files of its other places
/// named by position, as a refusal is ([`crate::refusals::Raised`]). A
/// path is written out only into the warnings [`listed`] lists.
pub(crate) struct Warned {
    pub file: usize,
    pub at: Span,
    pub kind: Kind,
    pub message: String,
    pub fix: Cow<'static, str>,
    pub write: Option<Edit>,
    pub also: Vec<Seen>,
}

/// The warnings of a program whose plan is finished: each kind's finder
/// run over the program and the plan's tables, on a meter of their own,
/// so finding them never changes what the plan's own work allows; then
/// what is listed and what is counted ([`listed`]). `files` are the texts
/// the program was checked from, which each edit listed is judged against.
pub(crate) fn of(program: &Checked, tables: &Tables, files: &[(&str, &str)]) -> Warnings {
    let meter = Meter::new(meter::budget(program.bytes));
    let found: Vec<Warned> = FINDERS.iter().flat_map(|finder| finder(program, tables, &meter)).collect(); // unmetered: what each finder found, charged as it was found
    let path = |file: usize| program.files.get(file).map_or("", |file| file.path.as_str());
    listed(found, path, |file| crate::render::source(files, path(file)))
}

/// What is the same warning at the same place: the file's path, the place,
/// and the id.
type Same<'p> = (&'p str, Pos, Pos, &'static str);

/// The order warnings are listed in, total over what each says: by the
/// file's path, then the place, the id, the message, the fix, the edit and
/// the other places. It never reads the order the files were handed in or
/// the order the warnings were found.
fn order<'p>(one: &(&'p str, Warned), other: &(&'p str, Warned), path: &impl Fn(usize) -> &'p str) -> Ordering {
    fn said<'w>((file, warned): &'w (&str, Warned)) -> ((&'w str, Pos, Pos, &'static str), &'w str, &'w str, Option<(Pos, Pos, &'w str)>) {
        let at = (*file, warned.at.start, warned.at.end, warned.kind.id);
        (at, warned.message.as_str(), warned.fix.as_ref(), warned.write.as_ref().map(|edit| (edit.at.start, edit.at.end, edit.text.as_str())))
    }
    fn also<'w, 'p>(warned: &'w Warned, path: &impl Fn(usize) -> &'p str) -> Vec<(&'p str, Pos, Pos, &'w str)> {
        warned.also.iter().map(|seen| (path(seen.file), seen.at.start, seen.at.end, seen.note.as_str())).collect() // unmetered: what one warning holds
    }
    said(one).cmp(&said(other)).then_with(|| also(&one.1, path).cmp(&also(&other.1, path)))
}

/// What is listed of the warnings found, by these rules in this order:
///
/// a. Same id at the same place: one. Of warnings with one id at one
///    place of one file, the first in [`order`] is kept.
/// b. The first [`MAX_WARNINGS`] in [`order`] are listed, sorted by it,
///    and `more` counts the rest kept by rule a.
/// c. No edit is listed that the reader does not read: each listed edit is
///    put in place alone in its file's text, given by `text`, and read by
///    the reader the compile reads with ([`Judge`]); an edit after which
///    the reader refuses something on the lines it writes that it did not
///    refuse there before is dropped, and the warning keeps its fix. A
///    warning whose file's text is not given lists no edit.
///
/// What is listed is the same for every order the warnings were found in.
/// The work is linear in how many were found: each is looked up in one map
/// once, and only the [`MAX_WARNINGS`] listed are sorted.
pub(crate) fn listed<'p, 't>(found: Vec<Warned>, path: impl Fn(usize) -> &'p str, text: impl Fn(usize) -> Option<&'t str>) -> Warnings {
    let by_order = |one: &(&'p str, Warned), other: &(&'p str, Warned)| order(one, other, &path);
    // a. Same id at the same place: one.
    let mut kept: Vec<(&'p str, Warned)> = Vec::with_capacity(found.len()); // unmetered: what was found, charged as it was found
    let mut places: HashMap<Same<'p>, usize> = HashMap::new();
    for warned in found { // unmetered: as above
        let one = (path(warned.file), warned);
        let same: Same<'p> = (one.0, one.1.at.start, one.1.at.end, one.1.kind.id);
        match places.get(&same) {
            Some(&index) => {
                if let Some(held) = kept.get_mut(index).filter(|held| by_order(&one, held).is_lt()) {
                    *held = one;
                }
            }
            None => {
                places.insert(same, kept.len());
                kept.push(one);
            }
        }
    }
    // b. The first [`MAX_WARNINGS`], sorted; the rest counted. Keep `media.empty`
    //    and `media.unused_resource` ahead of other kinds when selecting past
    //    `MAX_WARNINGS` so Publish and `--strict-media` never lose media warnings
    //    behind 20 layout warnings.
    let more = kept.len().saturating_sub(MAX_WARNINGS);
    if kept.len() > MAX_WARNINGS {
        let by_priority = |one: &(&'p str, Warned), other: &(&'p str, Warned)| {
            let p_one = one.1.kind.id != media_empty::KIND.id && one.1.kind.id != media_unused_resource::KIND.id;
            let p_other = other.1.kind.id != media_empty::KIND.id && other.1.kind.id != media_unused_resource::KIND.id;
            p_one.cmp(&p_other).then_with(|| by_order(one, other))
        };
        kept.select_nth_unstable_by(MAX_WARNINGS, by_priority);
        kept.truncate(MAX_WARNINGS);
    }
    kept.sort_by(by_order); // unmetered: at most MAX_WARNINGS
    // c. Each edit listed reads, each file judged once.
    let mut judges: Vec<(usize, Option<Judge<'t>>)> = Vec::new();
    let mut warnings = Vec::with_capacity(kept.len()); // unmetered: at most MAX_WARNINGS
    for (file, warned) in kept { // unmetered: at most MAX_WARNINGS
        let write = warned.write.filter(|edit| {
            let at = match judges.iter().position(|(judged, _)| *judged == warned.file) { // unmetered: at most MAX_WARNINGS
                Some(at) => at,
                None => {
                    judges.push((warned.file, text(warned.file).map(Judge::new)));
                    judges.len().saturating_sub(1)
                }
            };
            judges.get(at).and_then(|(_, judge)| judge.as_ref()).is_some_and(|judge| judge.reads(edit))
        });
        let also = warned.also.into_iter().map(|seen| Place { file: path(seen.file).to_string(), at: seen.at, note: seen.note }).collect(); // unmetered: what one listed warning holds
        warnings.push(Warning { id: warned.kind.id, file: file.to_string(), at: warned.at, message: warned.message, write, fix: warned.fix.into_owned(), also });
    }
    Warnings { warnings, more }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    /// A program of two files, checked clean.
    const MAIN: &str = "use Card from \"card\"\n\nroutes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  state count = 1\n  state label = \"one\"\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Card\n";
    const CARD: &str = "component Card\n  state shown = true\n";
    const FILES: [(&str, &str); 2] = [("main.pr", MAIN), ("card.pr", CARD)];

    /// A kind for these tests alone: no finder gives it.
    const KIND: Kind = Kind {
        id: "test.local",
        rule: "A rule.",
        fix: "The kind's fix.",
        warned: Example { files: &[File { path: "main.pr", text: MAIN }], root: "main", at: Mark { file: "main", text: "count", nth: 0 }, assets: &[], targets: &[] },
        quiet: &[File { path: "main.pr", text: MAIN }],
    };

    /// A second kind, so two ids can share a place.
    const OTHER: Kind = Kind { id: "test.other", ..KIND };

    fn program() -> Checked {
        crate::check(&FILES, "main").unwrap_or_else(|refused| panic!("the program checks clean: {refused:#?}"))
    }

    /// The position of the file at `path` among the program's files.
    fn file(program: &Checked, path: &str) -> usize {
        program.files.iter().position(|file| file.path == path).unwrap_or_else(|| panic!("no file {path}"))
    }

    fn span(line: u32, column: u32, end: u32) -> Span {
        Span::new(Pos::new(line, column), Pos::new(line, end))
    }

    fn warned(file: usize, at: Span, kind: Kind, message: &str) -> Warned {
        Warned { file, at, kind, message: message.to_string(), fix: Cow::Borrowed(kind.fix), write: None, also: Vec::new() }
    }

    /// The warnings listed of `found` in the real program's files.
    fn list(program: &Checked, found: Vec<Warned>) -> Warnings {
        let path = |file: usize| program.files.get(file).map_or("", |file| file.path.as_str());
        listed(found, path, |file| crate::render::source(&FILES, path(file)))
    }

    fn placed(warnings: &Warnings) -> Vec<(String, u32, u32, &'static str)> {
        warnings.warnings.iter().map(|warning| (warning.file.clone(), warning.at.start.line, warning.at.start.column, warning.id)).collect()
    }

    /// Listed by file path, then place, then id, whatever order they were
    /// found in; the files' own order among the program's files is not read.
    #[test]
    fn warnings_are_sorted_by_path_and_place() {
        let program = program();
        let (main, card) = (file(&program, "main"), file(&program, "card"));
        let found = || vec![warned(main, span(7, 9, 14), KIND, "b"), warned(main, span(6, 9, 14), OTHER, "a"), warned(card, span(2, 9, 14), KIND, "c"), warned(main, span(6, 9, 14), KIND, "d")];
        let expected = vec![("card".to_string(), 2, 9, KIND.id), ("main".to_string(), 6, 9, KIND.id), ("main".to_string(), 6, 9, OTHER.id), ("main".to_string(), 7, 9, KIND.id)];
        let listed = list(&program, found());
        assert_eq!(placed(&listed), expected);
        assert_eq!(listed.more, 0);
        let mut reversed = found();
        reversed.reverse();
        assert_eq!(list(&program, reversed), listed);
    }

    /// One id at one place is listed once, the first by what it says; two
    /// ids at one place are two.
    #[test]
    fn one_warning_is_listed_for_each_id_and_place() {
        let program = program();
        let main = file(&program, "main");
        let at = span(9, 9, 14);
        let listed = list(&program, vec![warned(main, at, KIND, "second"), warned(main, at, KIND, "first"), warned(main, at, OTHER, "other")]);
        assert_eq!(listed.warnings.iter().map(|warning| (warning.id, warning.message.as_str())).collect::<Vec<_>>(), [(KIND.id, "first"), (OTHER.id, "other")]);
        assert_eq!(listed.more, 0);
    }

    /// Past the cap, the first [`MAX_WARNINGS`] by path and place are
    /// listed and the rest counted in `more`, a warning found twice at one
    /// place counted once.
    #[test]
    fn past_the_cap_the_rest_are_counted() {
        let program = program();
        let (main, card) = (file(&program, "main"), file(&program, "card"));
        let mut found: Vec<Warned> = (1..=30).rev().map(|line| warned(main, span(line, 1, 2), KIND, "main")).collect();
        found.extend((1..=5).map(|line| warned(card, span(line, 1, 2), KIND, "card")));
        found.push(warned(main, span(30, 1, 2), KIND, "again"));
        let listed = list(&program, found);
        assert_eq!(listed.warnings.len(), MAX_WARNINGS);
        assert_eq!(listed.more, 35 - MAX_WARNINGS);
        let expected: Vec<(String, u32)> = (1..=5).map(|line| ("card".to_string(), line)).chain((1..=15).map(|line| ("main".to_string(), line))).collect();
        assert_eq!(listed.warnings.iter().map(|warning| (warning.file.clone(), warning.at.start.line)).collect::<Vec<_>>(), expected);
        assert!(!listed.is_empty());
        assert!(list(&program, Vec::new()).is_empty());
    }

    /// An edit the reader reads is listed; one that leaves a line it
    /// refuses is dropped and the warning keeps its fix; one of a file
    /// whose text is not at hand is dropped too. The other places are
    /// named by their file's path.
    #[test]
    fn an_edit_the_reader_does_not_read_is_dropped_and_the_fix_kept() {
        let program = program();
        let (main, card) = (file(&program, "main"), file(&program, "card"));
        // The `1` of `state count = 1`.
        let at = span(9, 17, 18);
        let with = |text: &str| {
            let mut one = warned(main, at, KIND, "message");
            one.write = Some(Edit { at, text: text.to_string() });
            one.also = vec![Seen { file: card, at: span(2, 9, 14), note: "here".to_string() }];
            one
        };
        let read = list(&program, vec![with("2")]);
        assert_eq!(read.warnings[0].write, Some(Edit { at, text: "2".to_string() }));
        assert_eq!(read.warnings[0].also, vec![Place { file: "card".to_string(), at: span(2, 9, 14), note: "here".to_string() }]);
        let unread = list(&program, vec![with("(2")]);
        assert_eq!(unread.warnings[0].write, None);
        assert_eq!(unread.warnings[0].fix, KIND.fix);
        let path = |file: usize| program.files.get(file).map_or("", |file| file.path.as_str());
        let nothing = listed(vec![with("2")], path, |_| None);
        assert_eq!((nothing.warnings[0].write.as_ref(), nothing.warnings[0].fix.as_str()), (None, KIND.fix));
    }

    /// The finders of a program that compiles, run as the emitter runs
    /// them: with no kind, nothing.
    #[test]
    fn a_program_with_no_kind_to_find_has_no_warning() {
        let program = program();
        let header = crate::Header { app: "app", experience: "warnings", version: 1 };
        let (result, warnings) = crate::emit_with_warnings(&program, &FILES, &header);
        assert!(result.is_ok());
        assert_eq!(warnings, Warnings::default());
    }

    /// The text form with a kind in its table: each warning laid out as a
    /// refusal is, the word before the id; the rule of each id once; and
    /// the line naming `nux explain`, once for each id with a kind.
    #[test]
    fn a_warning_of_a_kind_shows_its_rule_and_names_nux_explain() {
        let program = program();
        let main = file(&program, "main");
        let mut first = warned(main, span(9, 9, 14), KIND, "about count");
        first.write = Some(Edit { at: span(9, 17, 18), text: "2".to_string() });
        let warnings = list(&program, vec![first, warned(main, span(10, 9, 14), OTHER, "about label")]);
        let kinds = |id: &str| [KIND, OTHER].into_iter().find(|kind| kind.id == id);
        let text = crate::render::warnings_text(&warnings, &FILES, kinds);
        let expected = "\
main.pr:9:9 warning test.local
  9 |   state count = 1
    |         ^^^^^
  about count
  write: state count = 2

main.pr:10:9 warning test.other
  10 |   state label = \"one\"
     |         ^^^^^
  about label
  fix: The kind's fix.

test.local: A rule.
test.other: A rule.

";
        assert_eq!(text, expected);
        assert_eq!(
            crate::render::warnings_explain(&warnings, kinds).as_deref(),
            Some("`nux explain test.local` shows a program that gets that warning and the same program without it; `nux explain` does the same for each other id whose rule is above.\n")
        );
        let json = crate::render::warnings_json(&warnings, kinds);
        assert!(json.starts_with("[{\"id\":\"test.local\",") && json.contains(",\"rule\":\"A rule.\"}"), "{json}");
        // With no kind, no rule and no line naming `nux explain`.
        assert!(crate::render::warnings_explain(&warnings, |_| None).is_none());
        assert!(!crate::render::warnings_text(&warnings, &FILES, |_| None).contains("A rule."));
    }
}
