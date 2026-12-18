//! What a compile shows when it finds many refusals: one mistake written
//! again is listed three times and the rest counted, a mistake that is
//! how a whole file is written is listed once for the file, a file written
//! in another language is refused once, the cap is shared by the files,
//! and all of it is the same for every order the files are handed in
//! (`support::checked` compiles each program with more than one file in
//! three orders, and compares every field and both forms). Each edit a
//! listed refusal carries is right alone.

mod support;

use primer_compile::limits::{MAX_REFUSALS, MAX_REPEATS};
use primer_compile::refusals::{self, Refused, Stage};
use primer_compile::{Header, check, compile_with_tests_in};

const HEADER: Header<'static> = Header { app: "app", experience: "many", version: 1 };

/// How many were found: listed, counted by a listed refusal, and more.
fn found(refused: &Refused) -> usize {
    refused.refusals.len() + refused.faults.len() + refused.refusals.iter().map(|refusal| refusal.repeats).sum::<usize>() + refused.more
}

fn refused(files: &[(&str, &str)]) -> Refused {
    support::checked(files, "main").expect_err("refused")
}

/// Every listed refusal that carries an edit, put in place alone: its
/// refusal is gone ([`support::run_edit`]).
fn edits_are_right(files: &[(&str, &str)], refused: &Refused) -> usize {
    let mut run = 0;
    for refusal in &refused.refusals {
        if support::run_edit(files, refusal, |files| check(files, "main")).is_some() {
            run += 1;
        }
    }
    run
}

/// A file indented with tabs on every line: one refusal for the file, at
/// its first line, counting the rest, with an edit that writes the file
/// with two spaces a level; once it is in place, the file is the same
/// program written with spaces.
#[test]
fn tabs_on_every_line() {
    let spaced = "component App\n  state count = 1\n  derive next = count + 1\n  action add\n    count = count + 1\n";
    let tabbed = spaced.replace("  ", "\t");
    let refused = refused(&[("main.pr", &tabbed)]);
    assert_eq!(refused.refusals.len(), 1, "{refused:#?}");
    let one = &refused.refusals[0];
    assert_eq!((one.id, one.at.start.line, one.repeats, one.also.len()), ("syntax.bad_indent", 2, 3, 2), "{refused:#?}");
    let edit = one.write.as_ref().expect("an edit that writes the file with spaces");
    let edited = support::with_edit(&tabbed, edit);
    assert_eq!(edited, spaced);
    assert_eq!(check(&[("main.pr", &edited)], "main"), check(&[("main.pr", spaced)], "main"));
    assert!(check(&[("main.pr", &edited)], "main").is_ok());
    // In a second file, beside the root, the same.
    let refused = refused_in_two(&tabbed);
    assert_eq!(refused.refusals.iter().filter(|refusal| refusal.id == "syntax.bad_indent").count(), 1, "{refused:#?}");
}

/// `text` handed in as `other.pr` beside a root that reads nothing of it.
fn refused_in_two(text: &str) -> Refused {
    refused(&[("main.pr", "component App\n"), ("other.pr", &text.replace("component App", "component Other"))])
}

/// Indentation that mixes tabs and spaces, whose levels cannot be known,
/// is refused for the file with no edit.
#[test]
fn tabs_mixed_with_spaces_give_no_edit() {
    let mixed = "component App\n\tstate count = 1\n  derive next = count + 1\n\taction add\n\t  count = count + 1\n";
    let refused = refused(&[("main.pr", mixed)]);
    let indents: Vec<_> = refused.refusals.iter().filter(|refusal| refusal.id == "syntax.bad_indent").collect();
    assert_eq!(indents.len(), 1, "{refused:#?}");
    assert!(indents[0].write.is_none(), "{refused:#?}");
}

/// Braces around every block: one refusal for the file, at the first
/// brace, with the next two as other places, counting the rest.
#[test]
fn braces_on_every_block() {
    let source = "shape Plan {\n  id: string\n}\nshape Item {\n  name: string\n}\nfn twice(n: number): number {\n  n * 2\n}\ncomponent App {\n  state count = 1\n}\n";
    let refused = refused(&[("main.pr", source)]);
    assert_eq!(refused.refusals.len(), 1, "{refused:#?}");
    let one = &refused.refusals[0];
    assert_eq!(one.id, "foreign.open_brace");
    assert_eq!((one.at.start.line, one.repeats), (1, 3), "{refused:#?}");
    assert_eq!(one.also.iter().map(|place| place.at.start.line).collect::<Vec<_>>(), [4, 7], "{refused:#?}");
    assert_eq!(found(&refused), 4);
}

/// One mistake forty times, with nothing else: three listed, the last
/// counting the other thirty-seven, nothing more.
#[test]
fn one_mistake_forty_times() {
    let states: String = (0..40).map(|i| format!("  state s{i} = missing\n")).collect();
    let refused = refused(&[("main.pr", &format!("component App\n{states}"))]);
    let listed: Vec<_> = refused.refusals.iter().map(|refusal| (refusal.id, refusal.at.start.line, refusal.repeats)).collect();
    assert_eq!(listed, [("name.unknown", 2, 0), ("name.unknown", 3, 0), ("name.unknown", 4, 40 - MAX_REPEATS)], "{refused:#?}");
    assert_eq!(refused.more, 0);
}

/// Forty different names nothing declares are forty mistakes: none is
/// counted by another, the first twenty by place are listed, each at its
/// own name, and twenty are more.
#[test]
fn forty_different_unknown_names() {
    let states: String = (0..40).map(|i| format!("  state s{i} = gone{i}\n")).collect();
    let source = format!("component App\n{states}");
    let refused = refused(&[("main.pr", &source)]);
    assert_eq!(refused.refusals.len(), MAX_REFUSALS, "{refused:#?}");
    for (index, refusal) in refused.refusals.iter().enumerate() {
        assert_eq!((refusal.id, refusal.at.start.line, refusal.repeats), ("name.unknown", index as u32 + 2, 0), "{refused:#?}");
        assert!(refusal.write.is_none(), "{refused:#?}");
    }
    assert_eq!(refused.more, 40 - MAX_REFUSALS);
}

/// Five files, one with sixty mistakes and the others with one or two
/// each: every file has a refusal listed, the cap is held, and every
/// listed refusal's edit is right alone.
#[test]
fn five_files_one_with_sixty() {
    let sixty: String = (0..60).map(|i| format!("  state s{i} = gone{i}\n")).collect();
    let sixty = format!("component Sixty\n{sixty}");
    let near = |name: &str| format!("component {name}\n  state count = 1\n  derive next = cuont + 1\n");
    let (a, b, d) = (near("A"), near("B"), near("D"));
    let main = "component App\n  state total = 1\n  derive more = totl + 1\n  derive less = gone - 1\n";
    // The file of sixty is last by path, so the lookups for the names
    // near a declared one, made in path order, are not spent before it.
    let files = [("main.pr", main), ("a.pr", a.as_str()), ("b.pr", b.as_str()), ("sixty.pr", sixty.as_str()), ("d.pr", d.as_str())];
    let refused = refused(&files);
    assert_eq!(refused.refusals.len(), MAX_REFUSALS, "{refused:#?}");
    for (path, _) in &files {
        let file = path.trim_end_matches(".pr");
        assert!(refused.refusals.iter().any(|refusal| refusal.file == file), "no refusal of {file}: {refused:#?}");
    }
    assert_eq!(found(&refused), 60 + 3 + 2, "{refused:#?}");
    let places: Vec<_> = refused.refusals.iter().map(|refusal| (refusal.file.as_str(), refusal.at.start)).collect();
    let mut sorted = places.clone();
    sorted.sort();
    assert_eq!(places, sorted);
    assert!(edits_are_right(&files, &refused) >= 4, "{refused:#?}");
}

/// A file written in another language, which the root brings a name in
/// from: one refusal, about that file, and nothing about the name.
#[test]
fn a_file_in_another_language() {
    let helpers = "import { format } from \"./format\"\nexport function label(n) {\n  return format(n)\n}\nconst unit = 2\n";
    let main = "use label from \"helpers\"\ncomponent App\n  derive shown = label(1)\n";
    let refused = refused(&[("main.pr", main), ("helpers.pr", helpers)]);
    let listed: Vec<_> = refused.refusals.iter().map(|refusal| (refusal.id, refusal.file.as_str(), refusal.at.start.line)).collect();
    assert_eq!(listed, [("file.other_language", "helpers", 1)], "{refused:#?}");
    assert_eq!((refused.more, refused.stage), (0, Stage::Checking));
    // A file that starts with Nux is refused line by line.
    let started = format!("component Helper\n{helpers}");
    let refused = refused_in_two(&started);
    assert!(refused.refusals.iter().all(|refusal| refusal.id != "file.other_language"), "{refused:#?}");
}

/// Many misspellings spread over several files, past both the cap of
/// refusals and the cap of lookups: the same for every order, and each
/// edit listed is right alone.
#[test]
fn misspellings_over_several_files() {
    let file = |name: &str| {
        let states: String = (0..10).map(|i| format!("  state alpha{i} = {i}\n")).collect();
        let reads: String = (0..10).map(|i| format!("  derive d{i} = alpah{i} + 1\n")).collect();
        format!("component {name}\n{states}{reads}")
    };
    let (x, y, z) = (file("X"), file("Y"), file("Z"));
    let (kitchen, tests) = (support::kitchen(), support::kitchen_tests());
    let files = [("main.pr", kitchen.as_str()), ("main.test.pr", tests.as_str()), ("x.pr", x.as_str()), ("y.pr", y.as_str()), ("z.pr", z.as_str())];
    let refused = refused(&files);
    assert_eq!(refused.refusals.len(), MAX_REFUSALS, "{refused:#?}");
    assert!(refused.more > 0, "{refused:#?}");
    assert!(edits_are_right(&files, &refused) > 0, "{refused:#?}");
}

/// Every kind's wrong program with more than one file is refused the same
/// in every order.
#[test]
fn wrong_programs_of_many_files_in_every_order() {
    let mut programs = 0;
    for kind in refusals::kinds().filter(|kind| kind.wrong.files.len() > 1) {
        let files: Vec<(&str, &str)> = kind.wrong.files.iter().map(|file| (file.path, file.text)).collect();
        let _ = support::in_every_order(&files, |files| compile_with_tests_in(files, kind.wrong.assets, kind.wrong.drawings, kind.wrong.root, &HEADER));
        programs += 1;
    }
    assert!(programs > 0);
}
