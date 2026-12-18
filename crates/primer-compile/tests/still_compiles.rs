//! Programs the compiler on `main` accepts still compile, with the same
//! work. The fixture (`fixtures/still_compiles/accepted.txt`) was made by
//! running `still_generate` against the compiler on `main`: every operator
//! and form of expression up to two deep over typed values in reach, at
//! every kind of place that does or does not set a type, and of those the
//! ones it accepted, each with the work its check spent. Each program
//! now also reads the built-in `Failure` and `FailureCode`, which every
//! file has in reach: the work recorded was raised by the same 62 units
//! for every line when they arrived. Each root now also looks for the
//! resources that ask a source, once for their sources and once for what
//! they ask with: 2 units for every line, recorded when they arrived.
//! Each program now also looks for the sends with steps beneath them and
//! the tests at the top of its files: 15 units for every line, recorded
//! when they arrived. The root's own tests went when every test moved to a
//! test file, and the one unit of looking for them went with them, recorded
//! for every line then. Each program now also looks for a `routes` table
//! in each of its files and walks the root's states once for the router:
//! 5 units for every line, recorded when they arrived. Each program now
//! also looks for the events its files declare and the root's `on` lines,
//! and walks those lines for what they run: 4 units for every line,
//! recorded when they arrived. Each program now also looks over its styles
//! for a `::placeholder` no `input` takes, and over what that found: 2
//! units for every line, recorded when they arrived. Each root now also
//! walks its tasks' and entries' conditions whose reads are saved, for a
//! state that may not be saved, and over what that found: 2 units for
//! every line, recorded when they arrived. Each program now also walks its
//! root's actions once more for a `count` read after a `track` of its name
//! (`count.after_track`): 2 units for every line, recorded when they
//! arrived. The root's entries went when every way in became an `on` line
//! or a task, and the 3 units of looking for them and walking them went
//! with them, recorded for every line then. A derive's and a state's
//! program declared one resource more, of a type that went, and the 5
//! units of declaring it went with it, recorded for those lines then.
//! Each program now also works out how deep each shape's deepest value
//! is, the built-in shapes among them, once for the shapes and what they
//! hold and once in the order they hold one another
//! (`limit.type_nesting`): 27 units for every line, recorded when they
//! arrived.
//!
//! The `count.after_track` walk now first walks the root's reads for the
//! counts it reads, since a count is a read of the root: 1 unit for every
//! line, recorded when it arrived.
//!
//! A `fn` is now worked out from its body only, and the walk for the
//! functions a host answers, and which of them the server answers, went
//! with that form: 2 units for a program of no function, 8 for one of one
//! function, and 16 for the argument's two, one calling the other,
//! recorded for every line then.
//!
//! The root's old `routes` block went, with the requests that named its
//! rows, and the 2 units of looking for it and walking it went with them,
//! recorded for every line then.
//!
//! Each enum is now also of a set of its values, looked up by its values
//! in any order, and the sets of the failure codes and the roles are made
//! in their order before any type is read: 304 units for every line,
//! recorded when they arrived. When an enum's value became its word, the
//! failure codes and the roles were no longer made in their order before
//! any type is read, and 246 units went with that, recorded for every line
//! then.
//!
//! The fixture was made again when the old option forms stopped
//! compiling: `still` writes `option<T>` for a type that may be missing,
//! and its forms read an option with `some(…)` and `match`, and a list
//! with `first(…)` and `.at(…)`, where they read it with `??`, `?.` and
//! brackets. A plain value is no longer taken where an option is wanted,
//! nor beside an option among an `if`'s branches, a list's items or a
//! `match`'s cases, so the places of an `option<T>` type accept fewer
//! programs: 11891 where there were 21126.
//!
//! A program refused now is a value held to a type its place does not
//! set; one with other work changed what the accept path spends.
//!
//! Subsequent fixed per-program checker passes (top-level `goal`/`person`,
//! `canvas` component motion, slot/host-id/recording/media checks) raised
//! every program's work uniformly by 48 units with 0 programs refused,
//! recorded across all 11891 lines.

mod still;
mod support;

use std::collections::BTreeMap;
use std::io::Write;

const ACCEPTED: &str = include_str!("../fixtures/still_compiles/accepted.txt");

/// How many failures of each cause are shown.
const SHOWN: usize = 3;

#[test]
fn every_program_main_accepts_still_compiles_with_the_same_work() {
    let mut programs = 0;
    let mut refused: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut other_work: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in ACCEPTED.lines() {
        let accepted = still::Accepted::parse(line).unwrap_or_else(|| panic!("a line of the fixture reads: {line}"));
        programs += 1;
        let (compiled, work) = still::verdict(&accepted.program());
        match compiled {
            Err(refusals) => {
                let first = refusals.refusals.first().map_or_else(String::new, |refusal| format!("{} {}", refusal.id, refusal.message));
                let cause = format!("{} {}", accepted.place.name(), refusals.refusals.first().map_or("", |refusal| refusal.id));
                refused.entry(cause).or_default().push(format!("{line}  =>  {first}"));
            }
            Ok(()) if work != accepted.work => {
                let cause = format!("{} {:+}", accepted.place.name(), work as i64 - accepted.work as i64);
                other_work.entry(cause).or_default().push(line.to_string());
            }
            Ok(()) => {}
        }
    }
    let count = |by: &BTreeMap<String, Vec<String>>| by.values().map(Vec::len).sum::<usize>();
    let mut log = std::io::stderr();
    let _ = writeln!(log, "STILL programs={programs} refused={} other_work={}", count(&refused), count(&other_work));
    for (title, by) in [("REFUSED", &refused), ("WORK", &other_work)] {
        for (cause, lines) in by {
            let _ = writeln!(log, "{title} {cause}: {}", lines.len());
            for line in lines.iter().take(SHOWN) {
                let _ = writeln!(log, "    {line}");
            }
        }
    }
    assert!(programs > 0, "the fixture holds programs");
    assert!(refused.is_empty() && other_work.is_empty(), "{} programs main accepts are refused now, and {} spend other work", count(&refused), count(&other_work));
}

/// Each choice `c ? a : b` of each program the fixture holds, written in
/// the old form `if c then a else b` in its place, alone and then with
/// every other choice of its program, is given back by the edits of the
/// `value.if_then` refusals the reader gives
/// ([`support::choices_given_back`]): the same text but for brackets,
/// read as before, and a program that still compiles.
#[test]
fn each_choice_written_old_is_given_back() {
    let (mut programs, mut ways, mut failures) = (0, 0, Vec::new());
    for line in ACCEPTED.lines() {
        let accepted = still::Accepted::parse(line).unwrap_or_else(|| panic!("a line of the fixture reads: {line}"));
        let compiles = |back: &str| still::verdict(back).0.map_err(|refused| format!("{:?}", refused.refusals.first().map(|refusal| refusal.id)));
        let written = support::choices_given_back(line, &accepted.program(), compiles, &mut failures);
        ways += written;
        programs += usize::from(written > 0);
    }
    let mut log = std::io::stderr();
    let _ = writeln!(log, "STILL CHOICES WRITTEN OLD programs={programs} ways={ways}");
    assert!(ways > 0, "the fixture holds choices");
    assert!(failures.is_empty(), "{} choices written old and not given back, the first:\n{}", failures.len(), failures.iter().take(SHOWN).cloned().collect::<Vec<_>>().join("\n\n"));
}
