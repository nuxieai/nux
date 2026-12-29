//! Helpers shared by the checker's tests.
//!
//! - [`checked`] checks a program many times and requires the same result
//!   each time: `check` is a function, so nothing it gives may depend on
//!   the order a hash map happens to hold its keys in.
//! - [`placeholders`] walks the whole of a checked program, every type and
//!   every expression it holds, and lists each place that holds what a
//!   clean program never does.
//! - [`show`] writes an expression out with every name replaced by what
//!   it denotes, so a test can say what a value reads.
//! - [`assert_places`] holds every refusal of a wrong program to its
//!   place: each span lies inside its file and covers text.
//! - [`run_edit`] puts the edit a refusal carries in place and compiles
//!   the program again: the refusal it was the edit of must be gone, and
//!   the text the edit put in must not be a form of the table of forms
//!   from other languages. An edit within one line is shown by the text
//!   form as that line once the edit is in place. [`moved`] follows a
//!   place across a line the edit puts in before it.
//! - [`in_every_order`] compiles a program with its files handed in as
//!   given, reversed and in one other order, and requires the same
//!   refusals each time.
//! - [`is_option`] says whether a written type is an option by its
//!   outermost constructor, [`option_of`] wraps a type in one, and
//!   [`optional_type`] makes one of a type that is not one already.
//! - [`corpus_assets`] reads the rows of the files the mistake corpus's
//!   folder holds beside its `.pr` files.
//! - [`KITCHEN`] is a program with a name of every kind, [`KITCHEN_TESTS`]
//!   its test file, and [`kitchen`] and [`kitchen_tests`] the two with
//!   nothing written at their places, for the tests of what a place
//!   suggests and of what a refused line leaves behind.
#![allow(dead_code)]

pub mod refusals;

use primer_compile::{Asset, AssetKind, check};
use primer_compile::checked::{
    ActionDecl, AsWritten, Argument, AttributeDecl, ComponentId, ElementDecl, ForDecl, Press, Shown, ViewNode, Call, Case, Checked, ComponentDecl, DeriveDecl, EnumDecl, EnumId, EnumSet, Expr,
    Compared, ExprKind, ExternDecl, FactDecl, Field, FieldDecl, Fill, FunctionDecl, Key, MutationDecl, Part, ReadDecl,
    Pattern, Read, Request, ResourceDecl, SendDecl, ShapeDecl, SourceFile, StateDecl, Step, StepCase, TestDecl, TestDoes,
    TestStepDecl, To, TokenDecl, Ty, UseDecl, TaskDecl, Awaited, CallTestDecl, StepsDecl, StepsOf, Colors, EntryField, RouterCall,
};
use primer_compile::refusals::{ABOUT_A_WHOLE_FILE, Edit, Refusal, Refused, Stage};
use primer_compile::syntax::{Operator, Pos, Side, Span, Unit};

/// Whether a written type is an option by its outermost constructor: it
/// opens with `option<` and that `<` closes at its last character, so
/// `option<number>[]`, a list of options, is not one.
pub fn is_option(ty: &str) -> bool {
    let Some(inner) = ty.strip_prefix("option<") else { return false };
    let mut depth = 1usize;
    for (at, c) in inner.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return at + 1 == inner.len();
                }
            }
            _ => {}
        }
    }
    false
}

/// The option of a written type: `option<…>` around it, even when it is an
/// option already.
pub fn option_of(ty: &str) -> String {
    format!("option<{ty}>")
}

/// A written type as one that may be `none`: itself when it is an option
/// already ([`is_option`]), else its option ([`option_of`]).
pub fn optional_type(ty: &str) -> String {
    if is_option(ty) { ty.to_string() } else { option_of(ty) }
}

/// The files the folder of every case of the mistake corpus holds beside
/// its `.pr` files, as the compiler is handed them: the rows of
/// `fixtures/mistakes/assets.tsv`.
pub fn corpus_assets() -> &'static [Asset<'static>] {
    let dir = std::path::PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
    let path = dir.join("fixtures/mistakes/assets.tsv");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let text: &'static str = Box::leak(text.into_boxed_str());
    let rows: Vec<Asset<'static>> = text
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| {
            let cells: Vec<&'static str> = line.split('\t').collect();
            let number = |at: usize| cells.get(at).and_then(|cell| cell.parse::<u64>().ok()).unwrap_or_else(|| panic!("a short row: {line}"));
            let size = |at: usize| u32::try_from(number(at)).unwrap_or_else(|_| panic!("a size past 32 bits: {line}"));
            let kind = match cells.get(1).copied() {
                Some("picture") => AssetKind::Picture { width: size(3), height: size(4) },
                Some("video") => AssetKind::Video { width: size(3), height: size(4) },
                Some("font") => AssetKind::Font,
                Some("other") => AssetKind::Other,
                _ => panic!("a kind that is none of the four: {line}"),
            };
            Asset { path: cells[0], kind, bytes: number(2) }
        })
        .collect();
    Box::leak(rows.into_boxed_slice())
}

/// How many times [`checked`] checks a program.
pub const REPEATS: usize = 16;

/// Checks `files` [`REPEATS`] times and requires the same result each time.
pub fn checked(files: &[(&str, &str)], root: &str) -> Result<Checked, Refused> {
    checked_times(files, root, REPEATS)
}

pub fn checked_times(files: &[(&str, &str)], root: &str, times: usize) -> Result<Checked, Refused> {
    // The same refusal whatever order the files are handed in.
    let first = if files.len() > 1 { in_every_order(files, |files| charged(files, root)) } else { charged(files, root) };
    for _ in 1..times {
        assert!(charged(files, root) == first, "one program checked twice gave two results");
    }
    if let Err(refused) = &first {
        assert_places(refused, files, root);
    }
    first
}

/// `check`, requiring that it walked no two length trees with `==`, which
/// no meter pays for: the checker compares trees only through its own
/// charged walk ([`primer_compile::checked::Tree`]).
pub fn charged(files: &[(&str, &str)], root: &str) -> Result<Checked, Refused> {
    let before = primer_compile::checked::trees_walked();
    let answer = check(files, root);
    assert_eq!(primer_compile::checked::trees_walked(), before, "a check compared two length trees with `==`, which charges nothing");
    answer
}

/// Every place `refused` names lies inside its file's text, as handed in
/// or as the compiler ships it, and covers text: a refusal's own place,
/// its edit's, each other place, and a fault's place when it has one. A
/// refusal's place is empty, at its file's start, exactly when its kind is
/// one about a whole file ([`ABOUT_A_WHOLE_FILE`]). `root` is the root the
/// files were checked with.
pub fn assert_places(refused: &Refused, files: &[(&str, &str)], _root: &str) {
    for refusal in &refused.refusals {
        let about_a_whole_file = ABOUT_A_WHOLE_FILE.iter().any(|kind| kind.id == refusal.id);
        let whole = refusal.at == Span::new(Pos::new(1, 1), Pos::new(1, 1));
        let allows_specific = refusal.id == primer_compile::refusals::LIMIT_WORK.id;
        assert!(
            !about_a_whole_file || whole || allows_specific,
            "{refusal:#?} is of a kind about a whole file, and names a place in it"
        );
        let whole = whole && about_a_whole_file;
        let Some(text) = source_of(files, &refusal.file) else {
            // Only a program of no files is refused on a file not handed in.
            assert!(whole && files.is_empty(), "no file `{}` for {refusal:#?}", refusal.file);
            continue;
        };
        assert!(whole || covers(text, refusal.at), "{refusal:#?} does not cover text of `{}`", refusal.file);
        if let Some(edit) = &refusal.write {
            // An edit covers text, or puts text in at a place of the file.
            let puts_in = edit.at.start == edit.at.end && !edit.text.is_empty() && covers_place(text, edit.at.start);
            assert!(puts_in || covers(text, edit.at), "the edit of {refusal:#?} does not cover text");
        }
        for also in &refusal.also {
            let other = source_of(files, &also.file).unwrap_or_else(|| panic!("no file `{}` for {refusal:#?}", also.file));
            assert!(covers(other, also.at), "the other place of {refusal:#?} does not cover text");
        }
    }
    for fault in &refused.faults {
        if let Some(place) = &fault.place {
            let text = source_of(files, &place.file).unwrap_or_else(|| panic!("no file `{}` for {fault:#?}", place.file));
            assert!(covers(text, place.at), "{fault:#?} does not cover text of `{}`", place.file);
        }
    }
}

/// The text of the file `path` names: one of `files`, under its path with
/// or without `.pr`, or a library the compiler ships.
fn source_of<'f>(files: &[(&'f str, &'f str)], path: &str) -> Option<&'f str> {
    files
        .iter()
        .find(|(name, _)| name.strip_suffix(".pr").unwrap_or(name) == path)
        .map(|(_, text)| *text)
        .or_else(|| primer_compile::library(path))
}

/// Whether `at` starts before it ends and both ends are places in `text`:
/// on one of its lines, at most one column past the line's last
/// character.
pub fn covers(text: &str, at: Span) -> bool {
    at.start < at.end && covers_place(text, at.start) && covers_place(text, at.end)
}

/// Whether `pos` is a place in `text`: on one of its lines, at most one
/// column past that line's last character.
pub fn covers_place(text: &str, pos: Pos) -> bool {
    let line = text.split('\n').nth((pos.line as usize).wrapping_sub(1));
    line.is_some_and(|line| pos.column >= 1 && pos.column as usize <= line.chars().count() + 1)
}

/// `text` with `edit` put in place: the text the edit's span covers, by
/// line and column, replaced with the edit's text.
pub fn with_edit(text: &str, edit: &Edit) -> String {
    let offset = |pos: Pos| -> usize {
        let before: usize = text.split_inclusive('\n').take((pos.line as usize).saturating_sub(1)).map(str::len).sum();
        let line = text.get(before..).unwrap_or_default();
        let line = line.split('\n').next().unwrap_or_default();
        before + line.char_indices().nth((pos.column as usize).saturating_sub(1)).map_or(line.len(), |(at, _)| at)
    };
    let (start, end) = (offset(edit.at.start), offset(edit.at.end));
    assert!(start <= end && end <= text.len(), "{edit:?} is not a span of the text");
    format!("{}{}{}", &text[..start], edit.text, &text[end..])
}

/// Whether `text` with `edit` in place reads as well as `text` did on the
/// lines the edit writes: the reader refuses nothing on them, by id and
/// message, that it did not refuse on the lines the edit covered before.
/// An error says what the reader refused.
pub fn edit_reads(text: &str, edit: &Edit) -> Result<(), String> {
    let edited = with_edit(text, edit);
    let before = primer_compile::read(text).refusals;
    let after = primer_compile::read(&edited).refusals;
    let breaks = edit.text.matches('\n').count() as u32;
    let (first, last_before, last_after) = (edit.at.start.line, edit.at.end.line, edit.at.start.line + breaks);
    let on = |at: Span, last: u32| at.start.line <= last && at.end.line >= first;
    let held: Vec<(&str, &str)> = before.iter().filter(|refused| on(refused.at, last_before)).map(|refused| (refused.id, refused.message.as_str())).collect();
    let new: Vec<_> = after.iter().filter(|refused| on(refused.at, last_after) && !held.contains(&(refused.id, refused.message.as_str()))).collect();
    if new.is_empty() {
        Ok(())
    } else {
        let line = edited.lines().nth(first.saturating_sub(1) as usize).unwrap_or_default();
        Err(format!("leaves a line the reader refuses, `{line}`: {new:#?}"))
    }
}

/// Where `pos` is once `edit` is in place: moved by the lines and columns
/// the edit puts in or takes out before it, or left where it is when the
/// edit is after it.
pub fn moved(pos: Pos, edit: &Edit) -> Pos {
    let (start, end) = (edit.at.start, edit.at.end);
    if (pos.line, pos.column) < (end.line, end.column) {
        return pos;
    }
    let breaks = edit.text.matches('\n').count() as u32;
    let line = pos.line + breaks - (end.line - start.line);
    if pos.line != end.line {
        return Pos::new(line, pos.column);
    }
    let last = edit.text.rsplit('\n').next().unwrap_or_default().chars().count() as u32;
    let column = if breaks == 0 { start.column + last } else { 1 + last } + (pos.column - end.column);
    Pos::new(line, column)
}

/// The orders a test hands a program's files in: as given, reversed, and
/// sorted by a fixed hash of their paths.
pub fn orders<'f>(files: &[(&'f str, &'f str)]) -> Vec<Vec<(&'f str, &'f str)>> {
    let given = files.to_vec();
    let mut reversed = given.clone();
    reversed.reverse();
    let mut shuffled = given.clone();
    shuffled.sort_by_key(|(path, _)| path.bytes().fold(0x9e37_79b9_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)));
    vec![given, reversed, shuffled]
}

/// What no order of the files handed in may change: the whole refusal,
/// every field of it in its order, and its text and JSON forms, the text
/// form written with the files in that order.
fn refused_key<T>(answer: &Result<T, Refused>, files: &[(&str, &str)]) -> Option<(Refused, String, String)> {
    answer.as_ref().err().map(|refused| (refused.clone(), refused.text(files), refused.json()))
}

/// Compiles `files` with `compile` in each of [`orders`], requires the same
/// refusal each time, every field of it and both its forms
/// ([`refused_key`]), and gives the answer for the files as given.
pub fn in_every_order<T>(files: &[(&str, &str)], compile: impl Fn(&[(&str, &str)]) -> Result<T, Refused>) -> Result<T, Refused> {
    let mut answers = orders(files).into_iter().map(|order| (compile(&order), order));
    let (first, given) = answers.next().expect("the order given");
    let want = refused_key(&first, &given);
    for (answer, order) in answers {
        let paths: Vec<&str> = order.iter().map(|(path, _)| *path).collect();
        assert_eq!(refused_key(&answer, &order), want, "with the files in the order {paths:?}");
    }
    first
}

/// Runs the edit `refusal` carries, when it carries one, by the contract
/// of an edit ([`primer_compile::foreign`]): puts it in place in the file the
/// refusal names, in `files`, and compiles them again with `compile`. The
/// text it puts in is no form of the table, and no refusal of the same id
/// may start where `refusal` did. It promises nothing about the rest of
/// the line. Gives the files as edited and what compiling them gave, for
/// the caller to hold to more: where the program held only that one
/// mistake, that they compile, and equal the program written by hand.
pub fn run_edit<T>(
    files: &[(&str, &str)],
    refusal: &Refusal,
    compile: impl Fn(&[(&str, &str)]) -> Result<T, Refused>,
) -> Option<(Vec<(String, String)>, Result<T, Refused>)> {
    let edit = refusal.write.as_ref()?;
    let edited: Vec<(String, String)> = files
        .iter()
        .map(|(path, text)| {
            let named = path.strip_suffix(".pr").unwrap_or(path) == refusal.file;
            (path.to_string(), if named { with_edit(text, edit) } else { text.to_string() })
        })
        .collect();
    assert!(edited.iter().zip(files).any(|((_, edited), (_, text))| edited != text), "the edit of {refusal:#?} changes nothing");
    let form = primer_compile::foreign::TABLE.iter().find(|row| row.form == edit.text);
    assert!(form.is_none(), "the edit of {refusal:#?} puts in a form of the table: {form:#?}");
    if let Some((_, text)) = files.iter().find(|(path, _)| path.strip_suffix(".pr").unwrap_or(path) == refusal.file) {
        if let Err(problem) = edit_reads(text, edit) {
            panic!("the edit of {refusal:#?} {problem}");
        }
    }
    assert_written_line(files, &edited, refusal, edit);
    let handed: Vec<(&str, &str)> = edited.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let answer = compile(&handed);
    if let Err(refused) = &answer {
        let start = moved(refusal.at.start, edit);
        let again = refused.refusals.iter().find(|other| other.id == refusal.id && other.file == refusal.file && other.at.start == start);
        assert!(again.is_none(), "the edit of {refusal:#?} leaves it in place: {again:#?}");
    }
    Some((edited, answer))
}

/// The text form shows an edit within one line as the line `edited`
/// holds there once the edit is in place, past its indentation: the text
/// after `write:` is that line. Held where the line holds no control
/// character, which the text form spells out.
fn assert_written_line(files: &[(&str, &str)], edited: &[(String, String)], refusal: &Refusal, edit: &Edit) {
    if edit.at.start.line != edit.at.end.line || edit.text.contains('\n') {
        return;
    }
    let named = |path: &str| path.strip_suffix(".pr").unwrap_or(path) == refusal.file;
    let Some((_, text)) = edited.iter().find(|(path, _)| named(path)) else { return };
    let Some(line) = text.lines().nth((edit.at.start.line as usize).saturating_sub(1)) else { return };
    let expected = line.trim_start_matches([' ', '\t']);
    if expected.chars().any(char::is_control) {
        return;
    }
    let one = Refused { refusals: vec![refusal.clone()], faults: Vec::new(), more: 0, stage: Stage::Reading, ran_out: false };
    let rendered = one.text(files);
    let written = rendered.lines().find_map(|line| line.strip_prefix("  write:")).unwrap_or_else(|| panic!("no `write:` in:\n{rendered}"));
    assert_eq!(written.strip_prefix(' ').unwrap_or(written), expected, "the text form of {refusal:#?}:\n{rendered}");
}

/// A program that must check clean: the same each time, and whole.
pub fn clean(files: &[(&str, &str)], root: &str) -> Checked {
    match checked(files, root) {
        Ok(program) => {
            assert_whole(&program);
            program
        }
        Err(refusals) => panic!("expected the program to check clean, found {refusals:#?}"),
    }
}

/// As [`clean`], checked once: for programs too large to check more often.
pub fn clean_once(files: &[(&str, &str)], root: &str) -> Checked {
    match check(files, root) {
        Ok(program) => {
            assert_whole(&program);
            program
        }
        Err(refusals) => panic!("expected the program to check clean, found {refusals:#?}"),
    }
}

/// A program that must be refused, the same way each time.
pub fn refused(files: &[(&str, &str)], root: &str) -> Vec<Refusal> {
    match checked(files, root) {
        Ok(_) => panic!("expected refusals, and the program checked clean"),
        Err(refused) => refused.refusals,
    }
}

pub fn assert_whole(program: &Checked) {
    let found = placeholders(program);
    assert!(found.is_empty(), "a clean program holds what only a refused one may: {found:#?}");
}

/// Every place in `program` that holds what a clean program never does.
///
/// It visits every type and every expression a [`Checked`] holds. Each
/// struct is taken apart field by field and each enum case by case, with
/// no `..` and no `_` case, so a field or a case added to the checked
/// program without a visit here does not compile.
///
/// What it requires:
///
/// - Nothing stands for a refused value ([`Ty::Refused`] or
///   [`ExprKind::Refused`]), and every `none` is of an optional type.
/// - Every declaration that holds a value has a core type, and no action
///   but in a prop's own `action` or `action(T)`.
/// - Every expression's type is core.
/// - Every type a call of a function fills is core, and the call's type
///   is what the function gives.
pub fn placeholders(program: &Checked) -> Vec<String> {
    let Checked {
        files,
        root: _,
        enums,
        sets,
        shapes,
        resources,
        externs,
        sends,
        functions,
        facts,
        fact_order: _,
        components,
        needs_server: _,
        bytes: _,
        tokens,
        keyframes: _, // each key a value written out, which the checker worked out (`check::motion`)
        steps,
        call_tests,
        // Copies of what each view `match` matched, walked where its view
        // holds it.
        matched: _,
        media_steps: _,
        media_summary: _,
        media_only_steps: _,
        runtime_folder_pictures: _,
        runtime_folder_videos: _,
        previews,
        people: _,
        goal: _,
        ..
    } = program;
    let mut walk = Walk { program, found: Vec::new() };
    for TokenDecl { name, colors } in tokens {
        if !colors_written(colors) {
            walk.found.push(format!("token {}: the colors {colors:?}", name.text));
        }
    }
    for preview in previews {
        for prop in &preview.props {
            walk.expr(&format!("preview \"{}\"", preview.name.text), &prop.value);
        }
    }
    for SourceFile { path: _, shipped: _, external: _, handed: _ } in files {}
    for EnumDecl { values: _, set: _ } in enums {}
    // Past `values`, a set holds only the index of them the crate keeps.
    for EnumSet { values: _, .. } in sets {}
    for ShapeDecl { file: _, span: _, name, label: _, fields, defaulted_fields: _, holds_entry: _, depth: _, in_files: _ } in shapes {
        walk.fields(&format!("shape {}", name.text), fields);
    }
    for ResourceDecl { file: _, span: _, name, ty, from: _, needs: _ } in resources {
        if !resource_type(ty) {
            walk.found.push(format!("resource {}: the type {ty:?}", name.text));
        }
    }
    for ExternDecl { file: _, span: _, name, parameters, place: _, answer, source, handed: _, needs: _ } in externs {
        let at = format!("{} {}", if *source { "source" } else { "send" }, name.text);
        walk.parameters(&at, parameters);
        // A send answers a shape; a source any type a state holds, or
        // none, which each read of it writes.
        let held = match answer {
            Some(Ty::Shape(_)) => true,
            Some(ty) => *source && resource_type(ty),
            None => *source,
        };
        if !held {
            walk.found.push(format!("{at}: an answer of the type {answer:?}"));
        }
    }
    for SendDecl { file: _, span: _, name, parameters, place: _, handed: _, needs: _ } in sends {
        let at = format!("send {}", name.text);
        walk.parameters(&at, parameters);
    }
    for declared in functions {
        walk.function(declared);
    }
    for FactDecl { file: _, span: _, name, ty, value, server: _ } in facts {
        let at = format!("fact {}", name.text);
        walk.core(&at, ty);
        walk.expr(&at, value);
    }
    for component in components {
        walk.component(component);
    }
    for StepsDecl { file: _, span: _, of, locals, parameters: _, awaited, steps, answer } in steps {
        let at = match of {
            StepsOf::Extern(ext) => format!("steps of {}", program.externs.get(ext.0).map_or("?", |declared| declared.name.text.as_str())),
            StepsOf::Send(send) => format!("steps of {}", program.sends.get(send.0).map_or("?", |declared| declared.name.text.as_str())),
        };
        for ty in locals {
            walk.core(&at, ty);
        }
        for Awaited { local: _, ext: _, ty, scope: _, media_asset: _ } in awaited {
            walk.core(&at, ty);
        }
        walk.steps(&at, steps);
        if let Some(answer) = answer {
            walk.expr(&at, answer);
        }
    }
    for CallTestDecl { file: _, span: _, name, call: _, called: _, fields, steps } in call_tests {
        let at = format!("test {:?}", name.text);
        for field in fields {
            walk.expr(&at, field);
        }
        for TestStepDecl { span: _, does, timing: _ } in steps {
            walk.test_step(&at, does);
        }
    }
    walk.found
}

struct Walk<'p> {
    program: &'p Checked,
    found: Vec<String>,
}

impl Walk<'_> {
    fn core(&mut self, at: &str, ty: &Ty) {
        if !core(ty) {
            self.found.push(format!("{at}: the type {ty:?}"));
        }
    }

    fn fields(&mut self, at: &str, fields: &[FieldDecl]) {
        for FieldDecl { span: _, name, ty, rules: _, label: _ } in fields {
            self.core(&format!("{at} {}", name.text), ty);
        }
    }

    /// A send's or a source's parameters: core, or with no type, which a
    /// call states ([`Ty::Stated`], or its `?`).
    fn parameters(&mut self, at: &str, fields: &[FieldDecl]) {
        for FieldDecl { span: _, name, ty, rules: _, label: _ } in fields {
            if !matches!(bare(ty), Ty::Stated) {
                self.core(&format!("{at} {}", name.text), ty);
            }
        }
    }

    /// A function's parameters and what it gives: each a function's type.
    fn function(&mut self, declared: &FunctionDecl) {
        let FunctionDecl { file: _, span: _, name, parameters, returns, body } = declared;
        let at = format!("fn {}", name.text);
        for FieldDecl { span: _, name: parameter, ty, rules: _, label: _ } in parameters {
            if !signature_type(ty) {
                self.found.push(format!("{at}({}): the type {ty:?}", parameter.text));
            }
        }
        if !signature_type(returns) {
            self.found.push(format!("{at} gives the type {returns:?}"));
        }
        self.expr(&at, body);
    }

    fn component(&mut self, component: &ComponentDecl) {
        let ComponentDecl {
            file: _,
            span: _,
            name,
            root: _,
            explicitly_exported: _,
            transferable: _,
            props,
            states,
            derives,
            mutations,
            reads,
            value_order: _,
            actions,
            router,
            hearings: _,
            tasks,
            view,
            tests,
            animator,
            host_tags: _,
            recording: _,
            slot: _,
            slots: _,
            uses_has_slot: _,
            slot_fill: _,
            slot_uses: _,
        } = component;
        let name = &name.text;
        for (_, _, one) in animator.iter().flat_map(|animator| animator.moves()) {
            if let Some(when) = &one.when {
                let at = format!("{name} animator move");
                if when.ty != Ty::Boolean {
                    self.found.push(format!("{at}: a `when` of the type {:?}", when.ty));
                }
                self.expr(&at, when);
            }
        }
        if !component.root && !mutations.is_empty() {
            self.found.push(format!("{name}: mutations in a component other than the root"));
        }
        for MutationDecl { span: _, name: mutation, ty, mode: _, then, then_takes_value: _, else_action, else_takes_failure: _, refreshes } in mutations {
            if !matches!(ty, Ty::Shape(_)) {
                self.found.push(format!("{name} mutation {}: the type {ty:?}", mutation.text));
            }
            if then.is_some_and(|then| then >= actions.len()) {
                self.found.push(format!("{name} mutation {}: a then past the actions", mutation.text));
            }
            if else_action.is_some_and(|else_action| else_action >= actions.len()) {
                self.found.push(format!("{name} mutation {}: an else past the actions", mutation.text));
            }
            if refreshes.iter().any(|&read| read >= reads.len()) || !refreshes.windows(2).all(|pair| pair[0] < pair[1]) {
                self.found.push(format!("{name} mutation {}: refreshes {refreshes:?} of {} reads", mutation.text, reads.len()));
            }
        }
        if !component.root && !reads.is_empty() {
            self.found.push(format!("{name}: resources that ask a source in a component other than the root"));
        }
        for ReadDecl { span: _, name: read, source, ty, arguments, when, server: _, transient: _, retry, prepared, count, media_asset: _ } in reads {
            let at = format!("{name} resource {}", read.text);
            if *count && (*prepared || when.is_some() || retry.is_some()) {
                self.found.push(format!("{at}: a count, prepared or with a `when`/`retry`"));
            }
            if let Some(policy) = retry
                && !policy.is_valid()
            {
                self.found.push(format!("{at}: invalid retry policy {policy:?}"));
            }
            match self.program.externs.get(source.0) {
                Some(declared) if declared.source && declared.answer.as_ref().is_none_or(|answer| answer == ty) => {}
                _ => self.found.push(format!("{at}: asks {source:?}, which is no source answering {ty:?}")),
            }
            self.arguments(&at, arguments);
            if *prepared && (when.is_some() || self.program.externs.get(source.0).is_none_or(|declared| declared.place != Side::Server)) {
                self.found.push(format!("{at}: prepared, with a `when` or a source that is not the server's"));
            }
            if let Some(when) = when {
                if when.ty != Ty::Boolean {
                    self.found.push(format!("{at}: a `when` of the type {:?}", when.ty));
                }
                self.expr(&at, when);
            }
        }
        if !component.root && !tests.is_empty() {
            self.found.push(format!("{name}: tests in a component other than the root"));
        }
        for TestDecl { file: _, span: _, name: test, take: _, steps, devices: _, unnamed: _, settings: _, duration_ms: _ } in tests {
            let at = format!("{name} test {:?}", test.text);
            for TestStepDecl { span: _, does, timing: _ } in steps {
                self.test_step(&at, does);
            }
        }
        for FieldDecl { span: _, name: prop, ty, rules: _, label: _ } in props {
            if !prop_type(ty) {
                self.found.push(format!("{name} prop {}: the type {ty:?}", prop.text));
            }
        }
        for (index, StateDecl { span: _, name: state, ty, value, persist: _ }) in states.iter().enumerate() {
            let at = format!("{name} state {}", state.text);
            // The router a `routes` table declares holds the stack, a type
            // of its own.
            let holds_router = router.as_ref().is_some_and(|router| router.state == index) && *ty == Ty::Router;
            if !holds_router {
                self.core(&at, ty);
            }
            self.expr(&at, value);
        }
        for DeriveDecl { span: _, name: derive, ty, value, server: _ } in derives {
            let at = format!("{name} derive {}", derive.text);
            self.core(&at, ty);
            self.expr(&at, value);
        }
        for ActionDecl { span: _, name: action, receives, steps, writes: _, home: _, needs: _ } in actions {
            let at = format!("{name} action {}", action.text);
            self.fields(&at, receives);
            self.steps(&at, steps);
        }
        if let Some(router) = router {
            if !component.root {
                self.found.push(format!("{name}: a router in a component other than the root"));
            }
            for route in &router.routes {
                let at = format!("{name} stack route {}", route.name.text);
                self.fills(&at, route.component, &route.fills, None);
            }
        }
        for TaskDecl { span: _, name: task, when, key, schedule: _, action, only_here: _, phone: _, starts: _, once: _, waits, open, within: _, otherwise: _, needs_server: _, needs: _ } in tasks {
            let at = format!("{name} task {}", task.text);
            self.expr(&at, when);
            if !matches!(when.ty, Ty::Boolean) {
                self.found.push(format!("{at}: a when of {:?}", when.ty));
            }
            if let Some(key) = key {
                self.expr(&at, key);
            }
            for (what, condition) in [("a waiting condition", waits), ("a clock-open waiting condition", open)] {
                self.expr(&at, condition);
                if !matches!(condition.ty, Ty::Boolean) {
                    self.found.push(format!("{at}: {what} of {:?}", condition.ty));
                }
                // The compiler's rule, which the loader leaves to it.
                if reads_fact_outside_since(self.program, derives, condition) {
                    self.found.push(format!("{at}: {what} that reads a fact outside `since`"));
                }
            }
            if *action >= actions.len() {
                self.found.push(format!("{at}: an action past the actions"));
            }
        }
        let at = format!("{name} view");
        self.view(&at, component, view);
    }

    /// One step of a test: each value core, each given value written out
    /// to the type of what it gives.
    fn test_step(&mut self, at: &str, does: &TestDoes) {
        match does {
            TestDoes::Given { read, key, value } => {
                self.expr(at, read);
                self.expr(at, value);
                let gives = match (key, &read.ty) {
                    (None, ty) => Some(ty.clone()),
                    // Each field below the key of a map, or below a row that
                    // is itself a shape, of a shape the program declares.
                    (Some(given), row @ (Ty::Map { key: Key::Enum(_), .. } | Ty::Shape(_))) => {
                        let mut ty = match row {
                            Ty::Map { value, .. } if given.key.is_some() => Some(value.as_ref().clone()),
                            Ty::Shape(_) if given.key.is_none() => Some(row.clone()),
                            _ => None,
                        };
                        for &field in &given.fields {
                            ty = match ty {
                                Some(Ty::Shape(shape)) => self.program.shapes.get(shape.0).and_then(|declared| declared.fields.get(field)).map(|field| field.ty.clone()),
                                _ => None,
                            };
                        }
                        ty
                    }
                    (Some(_), _) => None,
                };
                match gives {
                    Some(ty) if core(&ty) => {}
                    _ => self.found.push(format!("{at}: a given of the type {:?} keyed {key:?}", read.ty)),
                }
            }
            TestDoes::Answers { ext: _, ty, parts } => {
                // A shape's fields, or the one value of any other type.
                let carried = match ty {
                    Ty::Shape(shape) => self.program.shapes.get(shape.0).map_or(0, |declared| declared.fields.len()),
                    _ => 1,
                };
                if carried != parts.len() {
                    self.found.push(format!("{at}: {} parts for an answer that carries {carried}", parts.len()));
                }
                for part in parts {
                    self.expr(at, part);
                }
            }
            TestDoes::AnswersWritten { ext: _, value } => self.written(at, value),
            TestDoes::Fails { ext: _, code, reason: _, message: _ } => {
                if *code >= 5 {
                    self.found.push(format!("{at}: a failure code past the five"));
                }
            }
            TestDoes::ExpectAsked { mutation: _, name: _, failed: _, not: _ } => {}
            TestDoes::ExpectRead { read: _, name: _, is: _, not: _ } => {}
            TestDoes::Tap(element)
            | TestDoes::TapTwice(element)
            | TestDoes::Press(element)
            | TestDoes::SwipeElement { element, .. }
            | TestDoes::Flick { element, .. }
            | TestDoes::Scroll { element, .. }
            | TestDoes::ScrollTo { element, .. }
            | TestDoes::Drag { element, .. }
            | TestDoes::Type(element, _)
            | TestDoes::Slide(element, _)
            | TestDoes::Select(element, _)
            | TestDoes::ExpectHas(element)
            | TestDoes::ExpectMissing(element)
            | TestDoes::ExpectText { element, words: _ } => {
                if element.on.is_empty() {
                    self.found.push(format!("{at}: an element on no component"));
                }
            }
            TestDoes::ExpectState { read, equal: _, value } => {
                self.core(at, &read.ty);
                self.expr(at, value);
            }
            TestDoes::ExpectStateIs { read, .. } => {
                self.core(at, &read.ty);
            }
            TestDoes::ExpectSaved { state: _, name: _, at: _, equal: _, value } => self.expr(at, value),
            TestDoes::ExpectSavedIs { .. } => {}
            TestDoes::ExpectSent { send, fields } => {
                let declared = self.program.sends.get(send.0).map_or(0, |declared| declared.parameters.len());
                for field in fields {
                    if field.parameter >= declared {
                        self.found.push(format!("{at}: a field past the {declared} parameters of its send"));
                    }
                    match &field.value {
                        Compared::Written(value) => self.expr(at, value),
                        // As written: checked when the step runs.
                        Compared::Stated { .. } => {}
                        Compared::Answer(_) => self.found.push(format!("{at}: a send's field compared with what a host answers")),
                    }
                }
            }
            TestDoes::ExpectNotSent(_)
            | TestDoes::ExpectNotCalled(_)
            | TestDoes::ExpectHaptic { .. }
            | TestDoes::ExpectNotHaptic(_)
            | TestDoes::ExpectStatusBar(_)
            | TestDoes::ExpectHomeBar(_) => {}
            TestDoes::ExpectCalled { ext, fields } => {
                let declared = self.program.externs.get(ext.0).map_or(0, |declared| declared.parameters.len());
                for field in fields {
                    if field.parameter >= declared {
                        self.found.push(format!("{at}: a parameter past the {declared} of its send"));
                    }
                    match &field.value {
                        Compared::Written(value) => self.expr(at, value),
                        Compared::Stated { .. } => {}
                        Compared::Answer(key) => {
                            self.expr(at, &key.call);
                            if !matches!(key.call.kind, ExprKind::Read(Read::Resource(_))) {
                                self.found.push(format!("{at}: a host's key read of what no host answers"));
                            }
                            self.core(at, &key.ty);
                        }
                    }
                }
            }
            TestDoes::Heard { fields, .. } => {
                for field in fields {
                    self.expr(at, field);
                }
            }
            TestDoes::ClockTo(_)
            | TestDoes::ClockBy(_)
            | TestDoes::Wait(_)
            | TestDoes::Provide(_)
            | TestDoes::AppCloses
            | TestDoes::AppOpens
            | TestDoes::Offline
            | TestDoes::Online
            | TestDoes::Size { .. }
            | TestDoes::Scheme { .. }
            | TestDoes::Motion { .. }
            | TestDoes::TextSize(_)
            | TestDoes::On(_)
            | TestDoes::ExpectEntry(_)
            | TestDoes::Swipe
            | TestDoes::SwipeBack
            | TestDoes::PullSheet { .. }
            | TestDoes::Back
            | TestDoes::Navigate { .. }
            | TestDoes::PressKey(_)
            | TestDoes::Focus(_)
            | TestDoes::Blur(_)
            | TestDoes::ExpectFocused(_)
            | TestDoes::ExpectOwed(_)
            | TestDoes::ExpectHeld(_)
            | TestDoes::ExpectEnded => {}
        }
    }

    /// What a route's row or a use gives each prop of `presented`: one
    /// fill for each, of its type. On a use, `holder` is the component
    /// whose view holds it, whose action or action prop an action fill
    /// names.
    fn fills(&mut self, at: &str, presented: ComponentId, fills: &[Fill], holder: Option<&ComponentDecl>) {
        let props: Vec<Ty> =
            self.program.components.get(presented.0).map(|presented| presented.props.iter().map(|prop| prop.ty.clone()).collect()).unwrap_or_default();
        if props.len() != fills.len() {
            self.found.push(format!("{at}: {} fills for {} props", fills.len(), props.len()));
        }
        for (fill, prop) in fills.iter().zip(&props) {
            self.fill(at, fill, prop);
            match (fill, holder) {
                (Fill::Request { .. }, Some(_)) => self.found.push(format!("{at}: a use hands a request")),
                (Fill::Prop { .. }, None) => self.found.push(format!("{at}: a row hands an action prop")),
                (Fill::Action { action, leading, .. }, Some(holder)) => match holder.actions.get(*action) {
                    Some(action) if action.receives.len() >= leading.len() => {}
                    _ => self.found.push(format!("{at}: a use hands action {action} {} values", leading.len())),
                },
                (Fill::Prop { prop, leading, .. }, Some(holder)) => match holder.props.get(*prop).map(|prop| &prop.ty) {
                    Some(Ty::Action(takes)) if takes.len() >= leading.len() => {}
                    _ => self.found.push(format!("{at}: a use hands prop {prop} {} values", leading.len())),
                },
                _ => {}
            }
        }
    }

    /// Each node of a view of `component`.
    fn view(&mut self, at: &str, component: &ComponentDecl, nodes: &[ViewNode]) {
        for node in nodes {
            self.node(at, component, node);
        }
    }

    fn node(&mut self, at: &str, component: &ComponentDecl, node: &ViewNode) {
        match node {
            ViewNode::Element(element) => self.element(at, component, element),
            ViewNode::Use(used) => self.used(at, component, used),
            ViewNode::For(ForDecl { span: _, name, index: _, list, item, key, row, body, inline }) => {
                let at = format!("{at} for {}", name.text);
                if list.ty != Ty::List(Box::new(item.clone())) {
                    self.found.push(format!("{at}: a list of the type {:?} for items of the type {item:?}", list.ty));
                }
                self.expr(&at, list);
                self.expr(&at, key);
                if *inline {
                    for child in body {
                        self.node(&at, component, child);
                    }
                } else {
                    self.used(&at, component, row);
                }
            }
            ViewNode::If { span: _, keep: _, condition, written: _, then, otherwise } => {
                if condition.ty != Ty::Boolean {
                    self.found.push(format!("{at}: an `if` of the type {:?}", condition.ty));
                }
                self.expr(at, condition);
                for side in std::iter::once(then).chain(otherwise) {
                    if matches!(**side, ViewNode::If { .. }) {
                        self.found.push(format!("{at}: an `if` as a side of an `if`"));
                    }
                    self.node(at, component, side);
                }
            }
            ViewNode::Match { span: _, chosen: _, arm, cases } => {
                if arm.ty != Ty::Number {
                    self.found.push(format!("{at}: a `match`'s arm of the type {:?}", arm.ty));
                }
                self.expr(at, arm);
                for case in cases {
                    if matches!(*case.shows, ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_)) {
                        self.found.push(format!("{at}: a case of a `match` that shows no element or use"));
                    }
                    self.node(at, component, &case.shows);
                }
            }
            ViewNode::Children { fallback, .. } => {
                for child in fallback {
                    self.node(at, component, child);
                }
            }
        }
    }

    /// A use of a component in a view of `component`, alone or as each row
    /// of a `for`.
    fn used(&mut self, at: &str, component: &ComponentDecl, used: &UseDecl) {
        let UseDecl {
            span: _,
            name,
            component: presented,
            id,
            shared_element,
            fills,
            attributes,
            scheme: _,
            server: _,
            children,
            named_slots,
            overrides,
            slot_fill: _,
            slot_target: _,
            named_slot_targets: _,
            placement_carrier: _,
        } = used;
        for ov in overrides {
            for AttributeDecl { span: _, name, value, from: _, disabled, lines: _ } in &ov.attributes {
                self.whole_sides(at, &name.text);
                self.shown(at, value);
                if disabled.is_some() {
                    self.found.push(format!("{at}: override attribute {} has a disabled look", name.text));
                }
            }
        }
        if let Some(shared) = shared_element {
            self.shown(at, shared);
        }
        let at = match id {
            Some(id) => format!("{at} {} {:?}", name.text, id.text),
            None => format!("{at} {}", name.text),
        };
        if self.program.components.get(presented.0).is_none_or(|presented| presented.name.text != name.text) {
            self.found.push(format!("{at}: uses component {presented:?}"));
        }
        self.fills(&at, *presented, fills, Some(component));
        for AttributeDecl { span: _, name, value, from: _, disabled, lines: _ } in attributes {
            self.whole_sides(&at, &name.text);
            self.shown(&at, value);
            if disabled.is_some() {
                self.found.push(format!("{at}: a look while disabled on a use"));
            }
        }
        for child in children {
            self.node(&at, component, child);
        }
        for slot_fill in named_slots {
            for child in &slot_fill.nodes {
                self.node(&at, component, child);
            }
        }
    }

    fn element(&mut self, at: &str, component: &ComponentDecl, element: &ElementDecl) {
        let ElementDecl { span: _, tag, id, shared_element, anchor: _, overlay, focus, blur, content, attributes, class: _, disabled, press, swiperight, swipeleft, swipeup: _, swipedown: _, swipe_mode: _, swipe_threshold: _, drag_cross_axis: _, scroll_axis: _, input, toggle: _, slider: _, select: _, option: _, progress: _, appearance: _, scheme: _, status_bar, home_bar, picture: _, picture_placeholder: _, picture_choices: _, runtime_picture, video: _, canvas, symbol: _, svg: _, face: _, face_from: _, raw_border_widths: _, run_inherited: _, run_own_attributes: _, animation: _, enter_animation: _, exit_animation: _, animationend, animationcue, transitionend: _, scroll_timeline: _, drag_timeline: _, part: _, roles: _, run: _, joins: _, exit_joins: _, graphics_keys: _, children, tags: _, shader: _, shader_effects: _, shader_paint: _, model3d: _, scene3d, app: _, scroll: _ } = element;
        if let Some(ov) = overlay {
            if let Some(d) = &ov.dismiss {
                self.press(&at, component, d);
            }
        }
        if let Some(f) = focus {
            self.expr(&at, f.expr());
        }
        if let Some(b) = blur {
            self.press(&at, component, b);
        }
        if let Some(shared) = shared_element {
            self.shown(at, shared);
        }
        if let Some(bar) = status_bar {
            self.shown(at, bar);
        }
        if let Some(bar) = home_bar {
            self.shown(at, bar);
        }
        let at = match id {
            Some(id) => format!("{at} {} {:?}", tag.text, id.text),
            None => format!("{at} {}", tag.text),
        };
        if let Some(content) = content {
            self.expr(&at, content.expr());
        }
        if let Some(runtime) = runtime_picture {
            self.expr(&at, &runtime.expr);
        }
        if let Some(canvas) = canvas {
            for input in &canvas.inputs {
                if let primer_compile::checked::CanvasInputValue::Value(shown) = &input.value {
                    self.shown(&at, shown);
                }
            }
        }
        if let Some(scene3d) = scene3d {
            for opt in [&scene3d.paused, &scene3d.time_scale, &scene3d.exposure, &scene3d.resolution_scale] {
                if let Some(shown) = opt {
                    self.shown(&at, shown);
                }
            }
            if let Some(primer_compile::checked::Scene3dEnvironment::Bound(expr)) = &scene3d.environment {
                self.expr(&at, expr);
            }
            for input in &scene3d.inputs {
                if let primer_compile::checked::Scene3dInputValue::Value(shown) = &input.value {
                    self.shown(&at, shown);
                }
            }
        }
        if let Some(disabled) = disabled {
            self.shown(&at, disabled);
        }
        for AttributeDecl { span: _, name, value, from: _, disabled, lines: _ } in attributes {
            self.whole_sides(&at, &name.text);
            self.shown(&at, value);
            if let Some(disabled) = disabled {
                self.shown(&at, disabled);
            }
        }
        // An `input`'s edits hand their action one value more: the text.
        if let Some(input) = input {
            self.expr(&at, input.value.expr());
            if let Some(placeholder) = &input.placeholder {
                self.expr(&at, placeholder.expr());
            }
            if let Some(Press::Action { span: _, action, arguments } | Press::Prop { span: _, prop: action, arguments }) = &input.change {
                for argument in arguments {
                    self.expr(&at, argument);
                }
                if let Some(Press::Action { .. }) = &input.change
                    && component.actions.get(*action).is_none_or(|action| action.receives.len() != arguments.len() + 1)
                {
                    self.found.push(format!("{at}: `change` runs action {action} with {} values and the text", arguments.len()));
                }
            }
        }
        let submit = input.as_ref().and_then(|input| input.submit.as_ref());
        for press in [press.as_ref(), swiperight.as_ref(), swipeleft.as_ref(), submit, animationend.as_ref(), animationcue.as_ref()].into_iter().flatten() {
            self.press(&at, component, press);
        }
        self.view(&at, component, children);
    }

    fn press(&mut self, at: &str, component: &ComponentDecl, press: &Press) {
        match press {
            Press::Action { span: _, action, arguments } => match component.actions.get(*action) {
                Some(action) if action.receives.len() == arguments.len() => {
                    for argument in arguments {
                        self.expr(at, argument);
                    }
                }
                _ => self.found.push(format!("{at}: `press` runs action {action} with {} values", arguments.len())),
            },
            Press::Prop { span: _, prop, arguments } => match component.props.get(*prop).map(|prop| &prop.ty) {
                Some(Ty::Action(takes)) if takes.len() == arguments.len() => {
                    for argument in arguments {
                        self.expr(at, argument);
                    }
                }
                _ => self.found.push(format!("{at}: `press` calls prop {prop} with {} values", arguments.len())),
            },
        }
    }

    /// A `padding` or `margin` past the checker, which places each side
    /// on its own longhand.
    fn whole_sides(&mut self, at: &str, name: &str) {
        if ["padding", "margin"].contains(&name) {
            self.found.push(format!("{at}: `{name}` held whole past the checker"));
        }
    }

    fn shown(&mut self, at: &str, shown: &Shown) {
        match shown {
            Shown::Bound(expr) | Shown::Fixed(expr) => self.expr(at, expr),
            Shown::Percent(percent) => {
                if !percent.is_finite() {
                    self.found.push(format!("{at}: a share of {percent}"));
                }
            }
            Shown::Color(colors) => {
                if !colors_written(colors) {
                    self.found.push(format!("{at}: the colors {colors:?}"));
                }
            }
            // Each side's text is one the run-time half reads.
            Shown::Gradient(texts) => {
                let sides = [texts.light.as_str(), texts.dark.as_deref().unwrap_or(&texts.light)];
                if sides.iter().any(|text| primer_plan::property::gradient::drawn_from(text).is_none()) {
                    self.found.push(format!("{at}: a gradient its reader does not read: {texts:?}"));
                }
            }
            Shown::Shadow(texts) | Shown::InsetShadow(texts) => {
                let sides = [texts.light.as_str(), texts.dark.as_deref().unwrap_or(&texts.light)];
                if sides.iter().any(|text| primer_plan::property::shadow::part(text, primer_plan::property::ShadowPart::Color).is_none()) {
                    self.found.push(format!("{at}: a shadow its reader does not read: {texts:?}"));
                }
            }
            Shown::Filter(texts) => {
                let sides = [texts.light.as_str(), texts.dark.as_deref().unwrap_or(&texts.light)];
                if sides.iter().any(|text| primer_plan::property::filter::part(text, primer_plan::property::FilterPart::Blur).is_none()) {
                    self.found.push(format!("{at}: a filter its reader does not read: {texts:?}"));
                }
            }
            Shown::BackdropFilter(texts) => {
                let sides = [texts.light.as_str(), texts.dark.as_deref().unwrap_or(&texts.light)];
                if sides.iter().any(|text| primer_plan::property::filter::part(text, primer_plan::property::FilterPart::BackdropBlur).is_none()) {
                    self.found.push(format!("{at}: a backdrop-filter its reader does not read: {texts:?}"));
                }
            }
            Shown::Keyword(word) => {
                if word.is_empty() {
                    self.found.push(format!("{at}: an empty word"));
                }
            }
            Shown::Token(_) | Shown::Unset => {}
            Shown::Transition(eased) => {
                for one in eased {
                    if !(one.duration.is_finite() && one.duration >= 0.0 && one.delay.is_finite() && one.delay >= 0.0) {
                        self.found.push(format!("{at}: a transition of {one:?}"));
                    }
                }
                // The checker keeps one transition for each property named,
                // so a list is no longer than the names a transition takes.
                let mut named: Vec<&str> = eased.iter().map(|one| one.property.as_str()).collect();
                named.sort_unstable();
                if named.windows(2).any(|pair| pair[0] == pair[1]) {
                    self.found.push(format!("{at}: a transition list naming a property twice: {named:?}"));
                }
            }
            // The checker places each side on its own longhand.
            Shown::Sides(sides) => self.found.push(format!("{at}: sides held whole past the checker: {sides:?}")),
            Shown::Length(calc) => {
                if calc.folded().is_some() {
                    self.found.push(format!("{at}: a length that reads no inset, left for the machine: {calc:?}"));
                }
            }
            // The checker places each side on its own longhand.
            Shown::Apart(parts) => self.found.push(format!("{at}: sides held apart past the checker: {parts:?}")),
            Shown::InsetShadow(_) => {}
            Shown::Chosen { condition, then, otherwise } => {
                if condition.ty != Ty::Boolean {
                    self.found.push(format!("{at}: a `class=` chosen by the type {:?}", condition.ty));
                }
                self.expr(at, condition);
                self.shown(at, then);
                self.shown(at, otherwise);
            }
        }
    }

    /// What a route gives a prop of type `prop`.
    fn fill(&mut self, at: &str, fill: &Fill, prop: &Ty) {
        let action_prop = matches!(prop, Ty::Action(_));
        match fill {
            Fill::Value(value) => {
                if !action_prop {
                    self.expr(at, value);
                    return;
                }
                let Expr { span: _, ty, kind } = value;
                self.found.push(format!("{at}: an action prop is given {kind:?} of the type {ty:?}"));
            }
            Fill::Action { span: _, action: _, leading } => {
                if !action_prop {
                    self.found.push(format!("{at}: an action given to a prop of the type {prop:?}"));
                }
                for value in leading {
                    self.expr(at, value);
                }
            }
            Fill::Request { span: _, request } => {
                if !action_prop {
                    self.found.push(format!("{at}: a request given to a prop of the type {prop:?}"));
                }
                self.request(at, request);
            }
            Fill::Prop { span: _, prop: _, leading } => {
                if !action_prop {
                    self.found.push(format!("{at}: an action prop given to a prop of the type {prop:?}"));
                }
                for value in leading {
                    self.expr(at, value);
                }
            }
        }
    }

    fn request(&mut self, at: &str, request: &Request) {
        let _ = at;
        match request {
            Request::Exit => {}
        }
    }

    /// The arguments of an extern or a send.
    fn arguments(&mut self, at: &str, arguments: &[Argument]) {
        for Argument { span: _, to: _, value } in arguments {
            self.expr(at, value);
        }
    }

    fn steps(&mut self, at: &str, steps: &[Step]) {
        for step in steps {
            match step {
                Step::Assign { span: _, state: _, value } => self.expr(at, value),
                Step::If { span: _, condition, then, otherwise } => {
                    self.expr(at, condition);
                    self.steps(at, then);
                    if let Some(otherwise) = otherwise {
                        self.steps(at, otherwise);
                    }
                }
                Step::Match { span: _, subject, cases } => {
                    self.expr(at, subject);
                    for StepCase { span: _, pattern: _, steps, bindings: _ } in cases {
                        self.steps(at, steps);
                    }
                }
                Step::Request { span: _, request } => self.request(at, request),
                Step::SendInto { span: _, mutation: _, ext: _, arguments } => self.arguments(at, arguments),
                Step::Clear { span: _, mutation: _ } | Step::Refresh { span: _, read: _ } | Step::Fire { span: _, trigger: _ } => {}
                Step::Haptic { span: _, preset, intensity } => {
                    self.expr(at, preset);
                    if let Some(intensity) = intensity {
                        self.expr(at, intensity);
                    }
                }
                Step::Let { span: _, local: _, value, ty } => {
                    self.core(at, ty);
                    self.expr(at, value);
                }
                Step::Send { span: _, send: _, arguments } => self.arguments(at, arguments),
                Step::Action { span: _, action: _, arguments } | Step::Prop { span: _, prop: _, arguments } => {
                    for value in arguments {
                        self.expr(at, value);
                    }
                }
            }
        }
    }

    /// A test's answer as written: each value in it written out.
    fn written(&mut self, at: &str, value: &AsWritten) {
        match value {
            AsWritten::Fixed(expr) => self.expr(at, expr),
            AsWritten::Case(_) | AsWritten::None => {}
            AsWritten::List(items) => {
                for item in items {
                    self.written(at, item);
                }
            }
            AsWritten::Fields(fields) => {
                for (_, item) in fields {
                    self.written(at, item);
                }
            }
        }
    }

    fn expr(&mut self, at: &str, expr: &Expr) {
        let Expr { span: _, ty, kind } = expr;
        if !core(ty) && !of_the_router(ty) {
            self.found.push(format!("{at}: {kind:?} has the type {ty:?}"));
        }
        self.inside(at, kind, ty);
    }

    /// What an expression holds, and what is wrong with its own kind.
    fn inside(&mut self, at: &str, kind: &ExprKind, ty: &Ty) {
        match kind {
            ExprKind::Refused => self.found.push(format!("{at}: what stands for a refused value")),
            ExprKind::None => {
                if !matches!(ty, Ty::Optional(_)) {
                    self.found.push(format!("{at}: `none` of the type {ty:?}"));
                }
            }
            ExprKind::Number(_) | ExprKind::Boolean(_) | ExprKind::Text(_) | ExprKind::Duration(_) => {}
            ExprKind::Read(read) => match read {
                Read::Prop(_)
                | Read::State(_)
                | Read::Derive(_)
                | Read::Parameter(_)
                | Read::Fact(_)
                | Read::Resource(_)
                | Read::Value { of: _, value: _ }
                | Read::Mutation(_)
                | Read::Asked(_)
                | Read::Let(_)
                | Read::Matched(_)
                | Read::AppOpen => {}
            },
            ExprKind::Template(parts) => {
                for part in parts {
                    match part {
                        Part::Text(_) => {}
                        Part::Value(value) => self.expr(at, value),
                    }
                }
            }
            ExprKind::List(items) => {
                for item in items {
                    self.expr(at, item);
                }
            }
            ExprKind::Field { of, field } => match field {
                Field::Shape { shape: _, index: _ } => self.expr(at, of),
                Field::Entry(_) => self.expr(at, of),
            },
            ExprKind::Index { of, index } => {
                self.expr(at, of);
                self.expr(at, index);
            }
            ExprKind::Unwrap(inner) | ExprKind::Not(inner) | ExprKind::Negative(inner) | ExprKind::As(inner) | ExprKind::Given { value: inner, .. } => self.expr(at, inner),
            ExprKind::Call(call) => self.call(at, call, ty),
            ExprKind::IsVariant { value, .. } => self.expr(at, value),
            ExprKind::Binary { operator: _, left, right } => {
                self.expr(at, left);
                self.expr(at, right);
            }
            ExprKind::If { condition, then, otherwise } => {
                self.expr(at, condition);
                self.expr(at, then);
                self.expr(at, otherwise);
            }
            ExprKind::Match { value, cases } => {
                self.expr(at, value);
                for Case { span: _, pattern, value, declares: _, bindings: _ } in cases {
                    match pattern {
                        Pattern::None
                        | Pattern::NotGiven
                        | Pattern::Else
                        | Pattern::Enum { .. }
                        | Pattern::Text(_)
                        | Pattern::Number(_)
                        | Pattern::TaggedVariant { .. } => {}
                    }
                    self.expr(at, value);
                }
            }
        }
    }

    /// A call, of type `ty`.
    fn call(&mut self, at: &str, call: &Call, ty: &Ty) {
        match call {
            Call::Shape { shape: _, spread, fields } => {
                if let Some(base) = spread.as_deref() {
                    self.expr(at, base);
                }
                for field in fields {
                    if let primer_compile::checked::ShapeField::Explicit(expr) = field {
                        self.expr(at, expr);
                    }
                }
            }
            Call::Pending(_) | Call::Failed(_) | Call::Failure(_) | Call::ReadPending(_) | Call::ReadFailed(_) | Call::ReadFailure(_) | Call::Current(_) | Call::Env(_) | Call::HasSlot(_) => {}
            Call::BuiltinLength(of)
            | Call::BuiltinAbs(of)
            | Call::BuiltinParseInt(of)
            | Call::BuiltinParseNumber(of)
            | Call::BuiltinRound { value: of, .. }
            | Call::BuiltinSum { list: of, .. }
            | Call::BuiltinSortBy { list: of, .. } => self.expr(at, of),
            Call::BuiltinParseDigits { text, width } => {
                self.expr(at, text);
                self.expr(at, width);
            }
            Call::BuiltinMap { list, body, .. }
            | Call::BuiltinFilter { list, body, .. }
            | Call::BuiltinFind { list, body, .. }
            | Call::BuiltinAny { list, body, .. }
            | Call::BuiltinAll { list, body, .. }
            | Call::BuiltinCount { list, body, .. } => {
                self.expr(at, list);
                self.expr(at, body);
            }
            Call::TaggedVariant { arguments, .. } => {
                for arg in arguments {
                    self.expr(at, arg);
                }
            }
            Call::BuiltinContains { list, value }
            | Call::BuiltinRemove { list, value }
            | Call::BuiltinAppend { list, value }
            | Call::BuiltinToggle { list, value } => {
                self.expr(at, list);
                self.expr(at, value);
            }
            Call::Router(router) => match router {
                RouterCall::New => {}
                RouterCall::Top { router } | RouterCall::Depth { router } => self.expr(at, router),
                RouterCall::Path { route: _, values } => {
                    for value in values {
                        self.expr(at, value);
                    }
                }
                RouterCall::Change { router, place, .. } => {
                    self.expr(at, router);
                    if let Some(place) = place {
                        self.expr(at, place);
                    }
                }
                RouterCall::Query { entry, name: _ } => {
                    if *ty != Ty::Text || entry.ty != Ty::Entry {
                        self.found.push(format!("{at}: `query` of a {:?} gives {ty:?}", entry.ty));
                    }
                    self.expr(at, entry);
                }
            },
            Call::Since(of) => {
                let gives = match &of.ty {
                    Ty::Moment => Some(Ty::Duration),
                    Ty::Optional(inner) if **inner == Ty::Moment => Some(Ty::Optional(Box::new(Ty::Duration))),
                    Ty::Boolean => Some(Ty::Optional(Box::new(Ty::Duration))),
                    _ => None,
                };
                if gives.as_ref() != Some(ty) {
                    self.found.push(format!("{at}: `since` of a {:?} gives {ty:?}", of.ty));
                }
                self.expr(at, of);
            }
            Call::Valid { shape, of } => {
                if *ty != Ty::Boolean || of.ty != Ty::Shape(*shape) {
                    self.found.push(format!("{at}: `valid` of a {:?} gives {ty:?}", of.ty));
                }
                self.expr(at, of);
            }
            Call::Problem { shape, field, of } => {
                let held = self.program.shapes.get(shape.0).and_then(|declared| declared.fields.get(*field)).map(|field| field.ty.clone());
                if *ty != Ty::Optional(Box::new(Ty::Text)) || held.as_ref() != Some(&of.ty) {
                    self.found.push(format!("{at}: `problem` of a {:?} gives {ty:?}", of.ty));
                }
                self.expr(at, of);
            }
            Call::Function { function, arguments } => {
                let Some(declared) = self.program.functions.get(function.0) else {
                    self.found.push(format!("{at}: a call of no function"));
                    return;
                };
                let name = &declared.name.text;
                for Argument { span: _, to, value } in arguments {
                    let To::Parameter(index) = to;
                    match declared.parameters.get(*index).map(|parameter| parameter.ty.clone()) {
                        None => self.found.push(format!("{at}: an argument of `{name}` fills nothing")),
                        Some(declared) if core(&declared) => {}
                        Some(declared) => self.found.push(format!("{at}: an argument of `{name}` fills the type {declared:?}")),
                    }
                    self.expr(at, value);
                }
                if declared.returns != *ty {
                    self.found.push(format!("{at}: a call of `{name}` gives {ty:?}, and `{name}` gives {:?}", declared.returns));
                }
            }
        }
    }
}

/// A type with the enum a call hands in written in.
/// Whether `expr`, in a component with `derives`, reads a fact as it is:
/// `here`, a resource or a fact, itself or
/// through a derive, a fact's or a function's body, anywhere but inside a
/// `since`. What a `match` matched is read where a case name is read, and
/// where a case chooses by the value: a `case some(v)` that never reads
/// `v`, or a case that names a value. Each body is walked once, from a
/// list, so a chain of derives however long is followed to its end.
fn reads_fact_outside_since(program: &Checked, derives: &[DeriveDecl], expr: &Expr) -> bool {
    let mut seen_derives = std::collections::HashSet::new();
    let mut seen_facts = std::collections::HashSet::new();
    let mut seen_functions = std::collections::HashSet::new();
    // What each case name read so far stands for, by its id: the value its
    // `match` matched, met before any read of the name inside it.
    let mut matched: std::collections::HashMap<usize, &Expr> = std::collections::HashMap::new();
    let mut seen_matched = std::collections::HashSet::new();
    let mut left = vec![expr];
    while let Some(expr) = left.pop() {
        match &expr.kind {
            ExprKind::Number(_) | ExprKind::Boolean(_) | ExprKind::Text(_) | ExprKind::None | ExprKind::Duration(_) | ExprKind::Refused => {}
            ExprKind::Template(parts) => left.extend(parts.iter().filter_map(|part| match part {
                Part::Text(_) => None,
                Part::Value(value) => Some(value),
            })),
            ExprKind::List(items) => left.extend(items),
            ExprKind::Read(read) => match read {
                Read::AppOpen | Read::Resource(_) => return true,
                Read::Fact(fact) => {
                    if seen_facts.insert(fact.0) {
                        match program.facts.get(fact.0) {
                            Some(fact) => left.push(&fact.value),
                            None => return true,
                        }
                    }
                }
                Read::Derive(index) => {
                    if seen_derives.insert(*index) {
                        match derives.get(*index) {
                            Some(derive) => left.push(&derive.value),
                            None => return true,
                        }
                    }
                }
                Read::Prop(_)
                | Read::State(_)
                | Read::Parameter(_)
                | Read::Value { of: _, value: _ }
                | Read::Mutation(_)
                | Read::Asked(_)
                | Read::Let(_) => {}
                Read::Matched(id) => {
                    if seen_matched.insert(*id) {
                        left.extend(matched.get(id).copied().or_else(|| program.matched_subject(*id)));
                    }
                }
            },
            ExprKind::Field { of, field: _ } | ExprKind::Unwrap(of) | ExprKind::Not(of) | ExprKind::Negative(of) | ExprKind::As(of) | ExprKind::Given { value: of, .. } => {
                left.push(of)
            }
            ExprKind::Index { of, index } => left.extend([&**of, &**index]),
            ExprKind::IsVariant { value, .. } => left.push(value),
            ExprKind::Binary { operator: _, left: first, right } => left.extend([&**first, &**right]),
            ExprKind::If { condition, then, otherwise } => left.extend([&**condition, &**then, &**otherwise]),
            ExprKind::Match { value, cases } => {
                if cases.iter().any(chooses_by_value) {
                    left.push(value);
                }
                matched.extend(cases.iter().filter_map(|case| case.declares).map(|id| (id, &**value)));
                for case in cases {
                    for (id, _) in &case.bindings {
                        matched.insert(*id, &**value);
                    }
                }
                left.extend(cases.iter().map(|case| &case.value));
            }
            ExprKind::Call(call) => match call {
                Call::Since(_) => {}
                Call::Function { function, arguments } => {
                    if seen_functions.insert(function.0) {
                        left.extend(program.functions.get(function.0).map(|declared| &declared.body));
                    }
                    left.extend(arguments.iter().map(|argument| &argument.value));
                }
                Call::Shape { shape: _, spread, fields } => {
                    if let Some(base) = spread.as_deref() {
                        left.push(base);
                    }
                    left.extend(fields.iter().filter_map(primer_compile::checked::ShapeField::explicit));
                }
                Call::Valid { shape: _, of }
                | Call::Problem { shape: _, field: _, of }
                | Call::BuiltinLength(of)
                | Call::BuiltinAbs(of)
                | Call::BuiltinParseInt(of)
                | Call::BuiltinParseNumber(of)
                | Call::BuiltinRound { value: of, .. }
                | Call::BuiltinSum { list: of, .. }
                | Call::BuiltinSortBy { list: of, .. } => left.push(of),
                Call::BuiltinParseDigits { text, width } => {
                    left.push(text);
                    left.push(width);
                }
                Call::BuiltinMap { list, body, .. }
                | Call::BuiltinFilter { list, body, .. }
                | Call::BuiltinFind { list, body, .. }
                | Call::BuiltinAny { list, body, .. }
                | Call::BuiltinAll { list, body, .. }
                | Call::BuiltinCount { list, body, .. } => {
                    left.push(list);
                    left.push(body);
                }
                Call::TaggedVariant { arguments, .. } => left.extend(arguments),
                Call::BuiltinContains { list, value }
                | Call::BuiltinRemove { list, value }
                | Call::BuiltinAppend { list, value }
                | Call::BuiltinToggle { list, value } => {
                    left.push(list);
                    left.push(value);
                }
                Call::Router(RouterCall::Path { values, .. }) => left.extend(values),
                // A router is a value handed on: a call on one reads what
                // its router and its location read.
                Call::Router(RouterCall::Change { router, place, .. }) => {
                    left.push(router);
                    left.extend(place.as_deref());
                }
                Call::Router(RouterCall::Top { router } | RouterCall::Depth { router }) => left.push(router),
                Call::Router(RouterCall::Query { entry, .. }) => left.push(entry),
                Call::Router(RouterCall::New)
                | Call::Pending(_)
                | Call::Failed(_)
                | Call::Failure(_)
                | Call::ReadPending(_)
                | Call::ReadFailed(_)
                | Call::ReadFailure(_)
                | Call::Current(_)
                | Call::Env(_)
                | Call::HasSlot(_) => {}
            },
        }
    }
    false
}

/// Whether a case of a `match` reads the value matched for itself: a
/// `case some(v)` whose value never reads `v` reads whether it is there.
fn chooses_by_value(case: &Case) -> bool {
    match &case.pattern {
        Pattern::None | Pattern::NotGiven => false,
        Pattern::Else => case.declares.is_none_or(|id| !reads_case_name(&case.value, id)),
        Pattern::Enum { .. } | Pattern::Text(_) | Pattern::Number(_) | Pattern::TaggedVariant { .. } => true,
    }
}

/// Whether `expr` reads the case name `id` anywhere in it.
fn reads_case_name(expr: &Expr, id: usize) -> bool {
    let mut left = vec![expr];
    while let Some(expr) = left.pop() {
        if matches!(&expr.kind, ExprKind::Read(Read::Matched(read)) if *read == id) {
            return true;
        }
        expr.each_part(&mut |part| left.push(part));
    }
    false
}

fn bare(ty: &Ty) -> &Ty {
    match ty {
        Ty::Optional(inner) => inner,
        other => other,
    }
}

/// A core type: what a value has. No action, nothing refused.
fn core(ty: &Ty) -> bool {
    match ty {
        Ty::Number | Ty::Boolean | Ty::Text | Ty::Duration | Ty::Moment | Ty::Enum(_) | Ty::Shape(_) | Ty::TaggedEnum(_) => true,
        Ty::List(inner) | Ty::Optional(inner) => core(inner),
        Ty::Map { key: Key::Enum(_), value } => core(value),
        Ty::Action(_) | Ty::Router | Ty::Place | Ty::Entry | Ty::Params | Ty::Stated | Ty::Refused => false,
    }
}

/// A type the checker gives what the router reads and makes: the router
/// itself, a place `path` makes, an entry of the stack and its
/// parameters, and a list or an optional of them (`stack(nav)`,
/// `top(nav)`). An expression of the router's has one; no declaration
/// does but the router's own state.
fn of_the_router(ty: &Ty) -> bool {
    match ty {
        Ty::Router | Ty::Place | Ty::Entry | Ty::Params => true,
        Ty::List(inner) | Ty::Optional(inner) => of_the_router(inner),
        Ty::Number
        | Ty::Boolean
        | Ty::Text
        | Ty::Duration
        | Ty::Moment
        | Ty::Enum(_)
        | Ty::Shape(_)
        | Ty::TaggedEnum(_)
        | Ty::Map { .. }
        | Ty::Action(_)
        | Ty::Stated
        | Ty::Refused => false,
    }
}

/// A prop's type: core, or itself an action that takes core values.
fn prop_type(ty: &Ty) -> bool {
    core(ty) || matches!(ty, Ty::Action(takes) if takes.iter().all(core))
}

/// A type in a function's signature.
fn signature_type(ty: &Ty) -> bool {
    match ty {
        Ty::Number | Ty::Boolean | Ty::Text | Ty::Duration | Ty::Moment | Ty::Enum(_) | Ty::Shape(_) | Ty::TaggedEnum(_) => true,
        Ty::List(inner) | Ty::Optional(inner) => signature_type(inner),
        Ty::Map { key: Key::Enum(_), value } => signature_type(value),
        Ty::Action(_) | Ty::Router | Ty::Place | Ty::Entry | Ty::Params | Ty::Stated | Ty::Refused => false,
    }
}

/// A resource's type: core.
fn resource_type(ty: &Ty) -> bool {
    core(ty)
}

// ---- Writing a checked expression out --------------------------------------

/// `expr`, written with what each name denotes: `state:plan`,
/// `derive:catalog`, `read:who.plan`, `fn:count(event="x")`,
/// an enum's value quoted, `"annual"`. Every operator is bracketed.
pub fn show(program: &Checked, component: &ComponentDecl, expr: &Expr) -> String {
    Shower { program, component }.expr(expr)
}

/// An action's steps, one line each, indented under an `if`.
pub fn show_steps(program: &Checked, component: &ComponentDecl, steps: &[Step]) -> Vec<String> {
    let mut lines = Vec::new();
    Shower { program, component }.steps(steps, "", &mut lines);
    lines
}

pub fn show_fill(program: &Checked, component: &ComponentDecl, fill: &Fill) -> String {
    let shower = Shower { program, component };
    match fill {
        Fill::Value(value) => shower.expr(value),
        Fill::Action { action, leading, .. } => shower.action(*action, leading),
        Fill::Prop { prop, leading, .. } => shower.prop(*prop, leading),
        Fill::Request { request, .. } => shower.request(request),
    }
}

struct Shower<'a> {
    program: &'a Checked,
    component: &'a ComponentDecl,
}

impl Shower<'_> {
    fn enum_value(&self, of: EnumId, value: usize) -> String {
        format!("{:?}", self.program.members(of)[value])
    }

    fn action(&self, action: usize, arguments: &[Expr]) -> String {
        let name = &self.component.actions[action].name.text;
        if arguments.is_empty() {
            format!("action:{name}")
        } else {
            let shown: Vec<String> = arguments.iter().map(|value| self.expr(value)).collect();
            format!("action:{name}({})", shown.join(", "))
        }
    }

    fn prop(&self, prop: usize, arguments: &[Expr]) -> String {
        let name = &self.component.props[prop].name.text;
        if arguments.is_empty() {
            format!("prop:{name}")
        } else {
            let shown: Vec<String> = arguments.iter().map(|value| self.expr(value)).collect();
            format!("prop:{name}({})", shown.join(", "))
        }
    }

    fn request(&self, request: &Request) -> String {
        match request {
            Request::Exit => "exit".to_string(),
        }
    }

    fn arguments(&self, names: &[String], arguments: &[Argument]) -> String {
        let shown: Vec<String> = arguments
            .iter()
            .map(|argument| {
                let To::Parameter(index) = &argument.to;
                let name = names[*index].clone();
                format!("{name}={}", self.expr(&argument.value))
            })
            .collect();
        shown.join(", ")
    }

    fn steps(&self, steps: &[Step], indent: &str, lines: &mut Vec<String>) {
        for step in steps {
            match step {
                Step::Assign { state, value, .. } => {
                    lines.push(format!("{indent}state:{} = {}", self.component.states[*state].name.text, self.expr(value)));
                }
                Step::If { condition, then, otherwise, .. } => {
                    lines.push(format!("{indent}if {}", self.expr(condition)));
                    self.steps(then, &format!("{indent}  "), lines);
                    if let Some(otherwise) = otherwise {
                        lines.push(format!("{indent}else"));
                        self.steps(otherwise, &format!("{indent}  "), lines);
                    }
                }
                Step::Match { subject, cases, .. } => {
                    lines.push(format!("{indent}match {}", self.expr(subject)));
                    for case in cases {
                        lines.push(format!("{indent}  {}", self.pattern(&case.pattern)));
                        self.steps(&case.steps, &format!("{indent}    "), lines);
                    }
                }
                Step::Request { request, .. } => lines.push(format!("{indent}{}", self.request(request))),
                Step::SendInto { mutation, ext, arguments, .. } => {
                    let declared = &self.program.externs[ext.0];
                    let names: Vec<String> = declared.parameters.iter().map(|p| p.name.text.clone()).collect();
                    lines.push(format!(
                        "{indent}send mutation:{} = {}({})",
                        self.component.mutations[*mutation].name.text,
                        declared.name.text,
                        self.arguments(&names, arguments)
                    ));
                }
                Step::Clear { mutation, .. } => lines.push(format!("{indent}mutation:{} = none", self.component.mutations[*mutation].name.text)),
                Step::Refresh { read, .. } => lines.push(format!("{indent}refresh read:{}", self.component.reads[*read].name.text)),
                Step::Fire { trigger, .. } => lines.push(format!("{indent}fire {trigger}")),
                Step::Haptic { preset, intensity, .. } => match intensity {
                    Some(intensity) => lines.push(format!("{indent}haptic {} intensity={}", self.expr(preset), self.expr(intensity))),
                    None => lines.push(format!("{indent}haptic {}", self.expr(preset))),
                },
                Step::Let { local, value, .. } => lines.push(format!("{indent}let:{local} = {}", self.expr(value))),
                Step::Send { send, arguments, .. } => {
                    let declared = &self.program.sends[send.0];
                    let names: Vec<String> = declared.parameters.iter().map(|p| p.name.text.clone()).collect();
                    lines.push(format!("{indent}send:{}({})", declared.name.text, self.arguments(&names, arguments)));
                }
                Step::Action { action, arguments, .. } => lines.push(format!("{indent}{}", self.action(*action, arguments))),
                Step::Prop { prop, arguments, .. } => {
                    let shown: Vec<String> = arguments.iter().map(|value| self.expr(value)).collect();
                    lines.push(format!("{indent}prop:{}({})", self.component.props[*prop].name.text, shown.join(", ")));
                }
            }
        }
    }

    fn expr(&self, expr: &Expr) -> String {
        match &expr.kind {
            ExprKind::Refused => "refused".to_string(),
            ExprKind::Number(number) => format!("{number}"),
            ExprKind::Boolean(value) => format!("{value}"),
            ExprKind::Text(text) => format!("{text:?}"),
            ExprKind::None => "none".to_string(),
            ExprKind::Duration(duration) => {
                let unit = match duration.unit {
                    Unit::Milliseconds => "ms",
                    Unit::Seconds => "s",
                    Unit::Minutes => "m",
                    Unit::Hours => "h",
                    Unit::Days => "d",
                };
                format!("{}{unit}", duration.count)
            }
            ExprKind::Template(parts) => {
                let shown: String = parts
                    .iter()
                    .map(|part| match part {
                        Part::Text(text) => text.clone(),
                        Part::Value(value) => format!("${{{}}}", self.expr(value)),
                    })
                    .collect();
                format!("`{shown}`")
            }
            ExprKind::List(items) => {
                let shown: Vec<String> = items.iter().map(|item| self.expr(item)).collect();
                format!("[{}]", shown.join(", "))
            }
            ExprKind::Read(read) => match read {
                Read::Prop(prop) => format!("prop:{}", self.component.props[*prop].name.text),
                Read::State(state) => format!("state:{}", self.component.states[*state].name.text),
                Read::Derive(derive) => format!("derive:{}", self.component.derives[*derive].name.text),
                Read::Parameter(index) => format!("parameter:{index}"),
                Read::Fact(fact) => format!("fact:{}", self.program.facts[fact.0].name.text),
                Read::Resource(resource) => format!("resource:{}", self.program.resources[resource.0].name.text),
                Read::Value { of, value } => self.enum_value(*of, *value),
                Read::AppOpen => "app.open".to_string(),
                Read::Mutation(mutation) => format!("mutation:{}", self.component.mutations[*mutation].name.text),
                Read::Asked(read) => format!("read:{}", self.component.reads[*read].name.text),
                Read::Let(local) => format!("let:{local}"),
                Read::Matched(id) => format!("matched:{id}"),
            },
            ExprKind::Field { of, field } => {
                let name = match field {
                    Field::Shape { shape, index } => self.program.shapes[shape.0].fields[*index].name.text.clone(),
                    Field::Entry(EntryField::Id) => "id".to_string(),
                    Field::Entry(EntryField::Name) => "name".to_string(),
                    Field::Entry(EntryField::Params) => "params".to_string(),
                    Field::Entry(EntryField::Presented) => "presented".to_string(),
                    Field::Entry(EntryField::Param { name, .. }) => name.clone(),
                };
                format!("{}.{name}", self.expr(of))
            }
            ExprKind::Index { of, index } => format!("{}[{}]", self.expr(of), self.expr(index)),
            ExprKind::Unwrap(inner) => format!("{}!", self.expr(inner)),
            ExprKind::Call(Call::Function { function, arguments, .. }) => {
                let declared = &self.program.functions[function.0];
                let names: Vec<String> = declared.parameters.iter().map(|p| p.name.text.clone()).collect();
                format!("fn:{}({})", declared.name.text, self.arguments(&names, arguments))
            }
            ExprKind::Call(Call::Shape { shape, spread, fields }) => {
                let declared = &self.program.shapes[shape.0];
                let base_shown = spread.as_deref().map(|b| self.expr(b));
                let shown: Vec<String> = declared
                    .fields
                    .iter()
                    .zip(fields)
                    .map(|(field, value)| match value {
                        primer_compile::checked::ShapeField::Explicit(expr) => format!("{}={}", field.name.text, self.expr(expr)),
                        primer_compile::checked::ShapeField::Copied { field_name, .. } => {
                            format!("{}={}.{field_name}", field.name.text, base_shown.as_deref().unwrap_or("?"))
                        }
                    })
                    .collect();
                format!("{}({})", declared.name.text, shown.join(", "))
            }
            ExprKind::Call(Call::Pending(mutation)) => format!("pending({})", self.component.mutations[*mutation].name.text),
            ExprKind::Call(Call::Failed(mutation)) => format!("failed({})", self.component.mutations[*mutation].name.text),
            ExprKind::Call(Call::Failure(mutation)) => format!("failure({})", self.component.mutations[*mutation].name.text),
            ExprKind::Call(Call::ReadPending(read)) => format!("pending(read:{})", self.component.reads[*read].name.text),
            ExprKind::Call(Call::ReadFailed(read)) => format!("failed(read:{})", self.component.reads[*read].name.text),
            ExprKind::Call(Call::ReadFailure(read)) => format!("failure(read:{})", self.component.reads[*read].name.text),
            ExprKind::Call(Call::Current(read)) => format!("current(read:{})", self.component.reads[*read].name.text),
            ExprKind::Call(Call::Env(field)) => format!("env({field:?})"),
            ExprKind::Call(Call::HasSlot(slot)) => match slot {
                Some(name) => format!("has_slot({name})"),
                None => "has_slot()".to_owned(),
            },
            ExprKind::Call(Call::BuiltinLength(of)) => format!("length({})", self.expr(of)),
            ExprKind::Call(Call::BuiltinAbs(of)) => format!("abs({})", self.expr(of)),
            ExprKind::Call(Call::BuiltinParseDigits { text, width }) => format!("parse_digits({}, {})", self.expr(text), self.expr(width)),
            ExprKind::Call(Call::BuiltinParseInt(of)) => format!("parse_int({})", self.expr(of)),
            ExprKind::Call(Call::BuiltinParseNumber(of)) => format!("parse_number({})", self.expr(of)),
            ExprKind::Call(Call::BuiltinMap { list, body, .. }) => format!("map({}, {})", self.expr(list), self.expr(body)),
            ExprKind::Call(Call::BuiltinFilter { list, body, .. }) => format!("filter({}, {})", self.expr(list), self.expr(body)),
            ExprKind::Call(Call::BuiltinFind { list, body, .. }) => format!("find({}, {})", self.expr(list), self.expr(body)),
            ExprKind::Call(Call::BuiltinAny { list, body, .. }) => format!("any({}, {})", self.expr(list), self.expr(body)),
            ExprKind::Call(Call::BuiltinAll { list, body, .. }) => format!("all({}, {})", self.expr(list), self.expr(body)),
            ExprKind::Call(Call::BuiltinCount { list, body, .. }) => format!("count({}, {})", self.expr(list), self.expr(body)),
            ExprKind::Call(Call::TaggedVariant { of, variant, arguments }) => {
                let declared = &self.program.tagged_enums[of.0];
                let var = &declared.variants[*variant];
                if arguments.is_empty() {
                    format!("{}.{}", declared.name.text, var.name.text)
                } else {
                    let shown: Vec<String> = arguments.iter().map(|arg| self.expr(arg)).collect();
                    format!("{}.{}({})", declared.name.text, var.name.text, shown.join(", "))
                }
            }
            ExprKind::Call(Call::BuiltinContains { list, value }) => format!("contains({}, {})", self.expr(list), self.expr(value)),
            ExprKind::Call(Call::BuiltinRemove { list, value }) => format!("remove({}, {})", self.expr(list), self.expr(value)),
            ExprKind::Call(Call::BuiltinAppend { list, value }) => format!("append({}, {})", self.expr(list), self.expr(value)),
            ExprKind::Call(Call::BuiltinToggle { list, value }) => format!("toggle({}, {})", self.expr(list), self.expr(value)),
            ExprKind::Call(Call::BuiltinRound { value, digits }) => format!("round({}, {digits:?})", self.expr(value)),
            ExprKind::Call(Call::BuiltinSum { list, field }) => format!("sum({}, {field:?})", self.expr(list)),
            ExprKind::Call(Call::BuiltinSortBy { list, field, desc }) => format!("sort_by({}, {field:?}, {desc})", self.expr(list)),
            ExprKind::Call(Call::Since(of)) => format!("since({})", self.expr(of)),
            ExprKind::Call(Call::Valid { of, .. }) => format!("valid({})", self.expr(of)),
            ExprKind::Call(Call::Problem { of, .. }) => format!("problem({})", self.expr(of)),
            ExprKind::Call(Call::Router(router)) => match router {
                RouterCall::New => "router".to_string(),
                RouterCall::Path { route, values } => {
                    let shown: Vec<String> = values.iter().map(|value| self.expr(value)).collect();
                    format!("path:{route}({})", shown.join(", "))
                }
                RouterCall::Change { change, router, place } => {
                    let place = place.as_ref().map_or_else(String::new, |place| format!(", {}", self.expr(place)));
                    format!("{change:?}({}{place})", self.expr(router))
                }
                RouterCall::Top { router } => format!("top({})", self.expr(router)),
                RouterCall::Depth { router } => format!("depth({})", self.expr(router)),
                RouterCall::Query { entry, name } => format!("query({}, {name:?})", self.expr(entry)),
            },
            ExprKind::IsVariant { value, of, variant } => {
                let declared = &self.program.tagged_enums[of.0];
                format!("({} is {}.{})", self.expr(value), declared.name.text, declared.variants[*variant].name.text)
            }
            ExprKind::Not(inner) => format!("not {}", self.expr(inner)),
            ExprKind::Negative(inner) => format!("-{}", self.expr(inner)),
            ExprKind::As(inner) => format!("as({})", self.expr(inner)),
            ExprKind::Given { value, equal } => format!("({} {} none)", self.expr(value), if *equal { "==" } else { "!=" }),
            ExprKind::Binary { operator, left, right } => {
                format!("({} {} {})", self.expr(left), operator_text(*operator), self.expr(right))
            }
            ExprKind::If { condition, then, otherwise } => {
                format!("({} ? {} : {})", self.expr(condition), self.expr(then), self.expr(otherwise))
            }
            ExprKind::Match { value, cases } => {
                let shown: Vec<String> = cases.iter().map(|case| self.case(case)).collect();
                format!("match {} {{ {} }}", self.expr(value), shown.join("; "))
            }
        }
    }

    fn case(&self, case: &Case) -> String {
        format!("{} -> {}", self.pattern(&case.pattern), self.expr(&case.value))
    }

    fn pattern(&self, pattern: &Pattern) -> String {
        match pattern {
            Pattern::None | Pattern::NotGiven => "none".to_string(),
            Pattern::Else => "else".to_string(),
            Pattern::Enum { of, values } => {
                let members = self.program.members(*of);
                values.iter().map(|v| format!("{:?}", members.get(*v).map(String::as_str).unwrap_or("?"))).collect::<Vec<_>>().join(", ")
            }
            Pattern::Text(values) => values.iter().map(|v| format!("{v:?}")).collect::<Vec<_>>().join(", "),
            Pattern::Number(values) => values.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", "),
            Pattern::TaggedVariant { of, alts } => {
                let declared = &self.program.tagged_enums[of.0];
                alts.iter()
                    .map(|alt| format!("{}.{}", declared.name.text, declared.variants[alt.variant].name.text))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
    }
}

fn operator_text(operator: Operator) -> &'static str {
    match operator {
        Operator::Otherwise => "??",
        Operator::Or => "or",
        Operator::And => "and",
        Operator::Equal => "==",
        Operator::NotEqual => "!=",
        Operator::Less => "<",
        Operator::AtMost => "<=",
        Operator::Greater => ">",
        Operator::AtLeast => ">=",
        Operator::Add => "+",
        Operator::Subtract => "-",
        Operator::Multiply => "*",
        Operator::Divide => "/",
        Operator::Remainder => "%",
    }
}

/// A program with a name of every kind, for the tests of the sets a place
/// suggests from and of what a refused line leaves behind. `<NAME>` marks
/// where a place or a further declaration goes; `<NAME|text>` is `text`
/// unless a place is written there. Any other `<` opens an `enum<…>` or
/// an `option<…>`. Its
/// test file is [`KITCHEN_TESTS`].
pub const KITCHEN: &str = "\
routes nav
  home \"/\"
  thanks \"/thanks\"
<ROUTE>
event client opened()

<TOP>
shape Price
  amount: number
  label: option<string>
<FIELD>
derive launch_count = 3
resource catalog_size: number  needs client
resource prices: map(enum<\"annual\", \"monthly\">, number)  needs client
fn half_of(whole_number: number<FPARAM>): number = <FBODY|whole_number / 2>
send purchase(product_id: string<EPARAM>): Price  needs client
send log_it(): Price  needs client
send report(reason: string<SPARAM>)  needs server

component App
  state count = 1
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  mutation bought: Price
  derive doubled = count * 2
  derive price_value = Price(amount=1)
<APP>
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action finish
    exit
  action start(amount: number<RECV>)
    count = amount
    send bought = purchase(product_id=\"x\")
    send bought = log_it()
<START>
<ACTIONS>
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Card(title=\"t\", close_it=<HAND|finish>, size=1<GIVE>)
      if e.name == \"thanks\"
        <ROW|Done><HOW>
<CASE>

component Card
  props
    title: string
    close_it: action
    size: number
<PROPS>
  state open_count = 0
  derive shown_size = size
  action close_card
    close_it
<CARD>
  view
    column
      text title
      button id=\"close\" press=close_it label=\"Close\"
<VIEW>

component Done
<END>";

/// [`KITCHEN`]'s test file, `main.test.pr`, marked as it is.
pub const KITCHEN_TESTS: &str = "\
test \"it opens\"
  event opened
  expect route home
<TEST>";

/// [`KITCHEN`] with each marker's default written in: with
/// [`kitchen_tests`] beside it, a program that compiles.
pub fn kitchen() -> String {
    with_defaults(KITCHEN)
}

/// [`KITCHEN_TESTS`] with each marker's default written in.
pub fn kitchen_tests() -> String {
    with_defaults(KITCHEN_TESTS)
}

/// The kitchen's two files, with each marker's default written in.
pub fn kitchen_files() -> Vec<(String, String)> {
    vec![("main.pr".to_string(), kitchen()), ("main.test.pr".to_string(), kitchen_tests())]
}

/// `marked` with each marker's default written in.
fn with_defaults(marked: &str) -> String {
    let mut text = marked.to_string();
    let mut from = 0;
    while let Some(open) = text[from..].find('<').map(|at| from + at) {
        let close = open + text[open..].find('>').expect("a marker closes");
        let marker = text[open..=close].to_string();
        // An `enum<…>` or an `option<…>` written in place is no marker.
        if !marker[1..].starts_with(|c: char| c.is_ascii_uppercase()) || text[..open].ends_with("option") {
            from = close + 1;
            continue;
        }
        let default = marker.find('|').map_or("", |bar| &marker[bar + 1..marker.len() - 1]).to_string();
        text.replace_range(open..=close, &default);
        from = open + default.len();
    }
    text
}

/// Whether each color of `colors` is `#` and its digits, and a dark one,
/// when there is one, differs from the light.
fn colors_written(colors: &Colors) -> bool {
    let Colors { light, dark } = colors;
    light.starts_with('#') && dark.as_ref().is_none_or(|dark| dark.starts_with('#') && !dark.eq_ignore_ascii_case(light))
}

/// One choice `c ? a : b` the reader read: the whole of it, its
/// condition, its value after `?` and its value after `:`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub whole: Span,
    pub condition: Span,
    pub then: Span,
    pub otherwise: Span,
}

/// The words a choice prints itself with in the reader's tree.
const CHOICE_PRINTED: &str = "kind: If { condition: ";

/// Each choice in `file`, the tree the reader gives, found in the tree as
/// it prints itself: its derived `Debug` names every field of every form,
/// so a choice inside a form the reader gains is found with no change
/// here.
pub fn choices(file: &primer_compile::syntax::File) -> Vec<Choice> {
    let printed = format!("{file:?}");
    let mut found = Vec::new();
    let mut from = 0;
    // unmetered: a test's walk of a tree it printed, each choice once
    while let Some(at) = printed[from..].find(CHOICE_PRINTED).map(|at| from + at) {
        from = at + CHOICE_PRINTED.len();
        let whole_at = printed[..at].rfind("span: Span {").expect("a choice's span") + "span: ".len();
        let (condition, rest) = printed_expr(&printed, from);
        let (then, rest) = printed_expr(&printed, printed_after(&printed, rest, ", then: "));
        let (otherwise, _) = printed_expr(&printed, printed_after(&printed, rest, ", otherwise: "));
        found.push(Choice { whole: printed_span(&printed, whole_at), condition, then, otherwise });
    }
    found
}

/// Where `printed` goes on past `words`, which it has at `at`.
fn printed_after(printed: &str, at: usize, words: &str) -> usize {
    assert!(printed[at..].starts_with(words), "`{words}` at {at} of {printed}");
    at + words.len()
}

/// The span of the expression `printed` has at `at`, and where it goes
/// on past that expression.
fn printed_expr(printed: &str, at: usize) -> (Span, usize) {
    let span = printed_span(&printed, printed_after(printed, at, "Expr { span: "));
    let (mut depth, mut text, mut escaped) = (0usize, false, false);
    // unmetered: a test's walk of a tree it printed
    for (index, c) in printed[at..].char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if text => escaped = true,
            '"' => text = !text,
            _ if text => {}
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => {
                depth -= 1;
                if depth == 0 {
                    return (span, at + index + 1);
                }
            }
            _ => {}
        }
    }
    panic!("an expression that does not close at {at} of {printed}")
}

/// The span `printed` has at `at`: `Span { start: Pos { line: 1,
/// column: 2 }, end: Pos { line: 1, column: 5 } }`.
fn printed_span(printed: &str, at: usize) -> Span {
    let span = &printed[at..at + printed[at..].find("} }").expect("a span closes")];
    let numbers: Vec<u32> = span.split(|c: char| !c.is_ascii_digit()).filter(|part| !part.is_empty()).map(|part| part.parse().expect("a number")).collect();
    let [line, column, end_line, end_column] = numbers[..] else { panic!("a span of four numbers: {span}") };
    Span::new(Pos::new(line, column), Pos::new(end_line, end_column))
}

/// Where `pos` is in `text`, in bytes, counted as the reader counts
/// places.
fn byte_at(text: &str, pos: Pos) -> usize {
    let before: usize = text.split_inclusive('\n').take((pos.line as usize).saturating_sub(1)).map(str::len).sum();
    let line = text.get(before..).unwrap_or_default().split('\n').next().unwrap_or_default();
    before + line.char_indices().nth((pos.column as usize).saturating_sub(1)).map_or(line.len(), |(at, _)| at)
}

/// Where `mark` is in `text` between `from` and `to`, the bytes between a
/// choice's two values: brackets, spaces, line breaks and comment lines,
/// and the mark, outside every comment.
fn mark_between(text: &str, from: usize, to: usize, mark: char) -> usize {
    let mut at = from;
    // unmetered: the lines between two values of a choice
    for line in text[from..to].split_inclusive('\n') {
        let code = line.find("//").map_or(line, |comment| &line[..comment]);
        if let Some(found) = code.find(mark) {
            return at + found;
        }
        at += line.len();
    }
    panic!("no `{mark}` between {from} and {to}: `{}`", &text[from..to])
}

/// `text` with each of `choices` written in the old form, `if c then a
/// else b`, in its place.
pub fn written_old(text: &str, choices: &[Choice]) -> String {
    let mut changes: Vec<(usize, usize, &str)> = Vec::new();
    // unmetered: three changes for each choice
    for choice in choices {
        changes.push((byte_at(text, choice.whole.start), 0, "if "));
        changes.push((mark_between(text, byte_at(text, choice.condition.end), byte_at(text, choice.then.start), '?'), 1, "then"));
        changes.push((mark_between(text, byte_at(text, choice.then.end), byte_at(text, choice.otherwise.start), ':'), 1, "else"));
    }
    changes.sort_by(|a, b| b.0.cmp(&a.0));
    let mut old = text.to_string();
    // unmetered: the changes above, last first
    for (at, taken, put) in changes {
        old.replace_range(at..at + taken, put);
    }
    old
}

/// `text`, where `written` choices are written in the old form, with the
/// edit of each `value.if_then` refusal the reader gives put in place,
/// once more for each line the reader refused, as it refuses one value of
/// a line at a time. An error says what the reader did otherwise.
pub fn old_given_back(text: &str, written: usize) -> Result<String, String> {
    let mut text = text.to_string();
    // unmetered: one read for each choice at most, and one more
    for round in 0..=written {
        let refused = primer_compile::read(&text).refusals;
        let mut edits: Vec<Edit> = Vec::new();
        // unmetered: the refusals of one read
        for refusal in refused.iter().filter(|refusal| refusal.id == primer_compile::refusals::VALUE_IF_THEN.id) {
            edits.push(refusal.write.clone().ok_or_else(|| format!("`value.if_then` with no edit: {refusal:?}"))?);
        }
        if edits.is_empty() {
            return if round == 0 { Err(format!("the old form is not refused as `value.if_then`: {refused:?}")) } else { Ok(text) };
        }
        edits.sort_by_key(|edit| std::cmp::Reverse(edit.at.start));
        // unmetered: the edits of one read, last first
        for edit in &edits {
            text = with_edit(&text, edit);
        }
    }
    Err(format!("still refused as `value.if_then` after {written} edits:\n{text}"))
}

/// `text` without its round brackets.
fn unbracketed(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '(' | ')')).collect()
}

/// The tree the reader gives for `text`, as it prints itself with every
/// line and column left out, and each `match` as written left out
/// ([`without_choosers`]).
fn tree_anywhere(text: &str) -> String {
    let parsed = primer_compile::read(text);
    let printed = without_choosers(&format!("{:?} {:?}", parsed.file, parsed.refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>()));
    let mut kept = String::with_capacity(printed.len());
    let mut rest = printed.as_str();
    // unmetered: a test's walk of a tree it printed
    while let Some(at) = ["line: ", "column: "].iter().filter_map(|field| rest.find(field).map(|at| at + field.len())).min() {
        kept.push_str(&rest[..at]);
        rest = rest[at..].trim_start_matches(|c: char| c.is_ascii_digit());
    }
    kept.push_str(rest);
    kept
}

/// What the reader's tree `printed` prints, but for each `match` as its
/// author wrote it (`Chooser`), which keeps its cases' text as written,
/// brackets and all: the tree it reads is printed beside it.
fn without_choosers(printed: &str) -> String {
    const CHOOSER: &str = "chooser: Chooser { ";
    let mut kept = String::with_capacity(printed.len());
    let mut rest = printed;
    // unmetered: a test's walk of a tree it printed
    while let Some(at) = rest.find(CHOOSER) {
        kept.push_str(&rest[..at]);
        let (mut depth, mut text, mut escaped, mut end) = (0usize, false, false, rest.len());
        // unmetered: as above
        for (index, c) in rest[at..].char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' if text => escaped = true,
                '"' => text = !text,
                _ if text => {}
                '{' | '(' | '[' => depth += 1,
                '}' | ')' | ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = at + index + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = &rest[end..];
    }
    kept.push_str(rest);
    kept
}

/// Each choice of `text` written in the old form, `if c then a else b`, in
/// its place, one at a time and then all at once, and given back by the
/// edits of the `value.if_then` refusals the reader gives
/// ([`old_given_back`]), for a file the reader refuses no `value.if_then`
/// in already: the text it gives is `text` but for brackets
/// round a condition that is itself a choice, the reader reads it as it
/// read `text`, and, when the text is not `text` itself, `compiles` holds
/// it to what `text` compiled to. Each way written that fails is pushed
/// to `failures`, named by `name`; the answer is the number of ways
/// written.
pub fn choices_given_back(name: &str, text: &str, compiles: impl Fn(&str) -> Result<(), String>, failures: &mut Vec<String>) -> usize {
    let read = primer_compile::read(text);
    // A file the reader refuses `value.if_then` in already is left as it
    // is: the edits would give back its own old form with the ones written.
    if read.refusals.iter().any(|refusal| refusal.id == primer_compile::refusals::VALUE_IF_THEN.id) {
        return 0;
    }
    let choices = choices(&read.file);
    if choices.is_empty() {
        return 0;
    }
    let mut ways: Vec<Vec<Choice>> = choices.iter().map(|choice| vec![*choice]).collect();
    if choices.len() > 1 {
        ways.push(choices.clone());
    }
    let tree = tree_anywhere(text);
    // unmetered: each choice alone, and all of them at once
    for way in &ways {
        let old = written_old(text, way);
        let answer = old_given_back(&old, way.len()).and_then(|back| {
            if unbracketed(&back) != unbracketed(text) {
                return Err(format!("given back as\n{back}"));
            }
            if tree_anywhere(&back) != tree {
                return Err(format!("given back as another program:\n{back}"));
            }
            if back != text {
                compiles(&back).map_err(|refused| format!("given back as\n{back}\nwhich compiles otherwise: {refused}"))?;
            }
            Ok(())
        });
        if let Err(why) = answer {
            let at: Vec<String> = way.iter().map(|choice| format!("{}:{}", choice.whole.start.line, choice.whole.start.column)).collect();
            failures.push(format!("{name}, the choice at {} written old:\n{old}\n{why}", at.join(", ")));
        }
    }
    ways.len()
}

/// A choice by value written as a `match`, the old form: the file's text
/// with it so written (`old`), the text the edit of its `match.subject`
/// refusal is to give back (`back`), where that refusal stands, at the
/// value matched (`subject`), and what was written (`what`). A `match`
/// written with a comment inside its brackets (`comment`) is given no
/// edit, or one that keeps the comment: an edit gives back none of the
/// choice's comments, which the choice never had. A `match` written simply
/// (`simple`: its line one line, every case one line with at most one
/// line beneath it holding no `if`, `match` or `for`, no comment among
/// them) is given the edit; any other may be given none.
#[derive(Debug, Clone)]
pub struct MatchWritten {
    pub what: String,
    pub old: String,
    pub back: String,
    pub subject: Pos,
    pub comment: Option<String>,
    pub simple: bool,
}

/// Whether `line` is code that starts no `if`, `match` or `for` and is no
/// comment: what a case of a `match` written simply runs or shows.
fn plain_line(line: &str) -> bool {
    let text = line.trim_start();
    !text.starts_with("//") && !["if", "match", "for"].iter().any(|word| text == *word || text.starts_with(&format!("{word} ")))
}

/// The comment written inside a `match`'s brackets.
const BRACKETED_COMMENT: &str = "// written inside the brackets";

/// A value an old `match` names as a case, as written: a name, a number
/// or quoted text with nothing escaped, never `none`, `true` or `false`.
fn case_value(text: &str) -> bool {
    let quoted = text.len() >= 2 && text.starts_with('"') && text.ends_with('"') && !text[1..text.len() - 1].contains(['"', '\\']);
    let plain = !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    (quoted || plain) && !matches!(text, "none" | "true" | "false")
}

/// A value an old `match` takes, as written: a name or a field, read
/// tighter than a comparison.
fn subject_value(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic()) && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
}

/// `S == V` as written: the value compared and the value it is compared
/// with, when both are of the forms above.
fn compared(text: &str) -> Option<(&str, &str)> {
    let (subject, value) = text.split_once(" == ")?;
    (subject_value(subject) && case_value(value)).then_some((subject, value))
}

/// How deep `line` is indented, in spaces.
fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// `text` with lines `at..to` put in place of `with`.
fn lines_replaced(lines: &[&str], at: usize, to: usize, with: &[String]) -> String {
    let mut out: Vec<String> = lines[..at].iter().map(|line| (*line).to_string()).collect();
    out.extend(with.iter().cloned());
    out.extend(lines[to..].iter().map(|line| (*line).to_string()));
    out.join("\n")
}

/// Each choice by value of `text` written as the `match` it stood for
/// before a `match` took only a value that may be `none`, one at a time:
///
/// - a `derive` or a `let` whose whole value is a chain of choices that
///   compare one value, `plan == "annual" ? a : plan == "monthly" ? b : c`,
///   written as `match plan` with a case giving each value and an `else`
///   giving the last; given back with the chain on the line beneath the
///   `=`, as the edit puts it where the `match` stood;
/// - a chain of `if S == V` and `else if S == W` lines that ends with
///   `else`, written as `match S` with a case for each and an `else`, the
///   lines beneath each moved in two spaces; given back as written;
/// - the lines of the root's `for` over the stack, when every line beneath
///   it is an `if e.name == "paywall"` with one line beneath it, written as
///   `match e.name` with a case for each route, its name plain and then
///   after `case`; given back as written.
///
/// A value's `match` is written again with its value matched in brackets
/// over two lines, and again with its first case's value so written; a
/// chain's with its value matched so written. Each is given back the
/// same: the reader takes what is in brackets where it stands. Each is
/// written again with a comment inside its brackets, which no edit may
/// lose ([`MatchWritten::comment`]).
pub fn choices_by_value_as_matches(text: &str) -> Vec<MatchWritten> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut found = Vec::new();
    // Choices that are the whole value of a `derive` or a `let`.
    let chosen = choices(&primer_compile::read(text).file);
    let slice = |span: Span| -> &str { &text[byte_at(text, span.start)..byte_at(text, span.end)] };
    // unmetered: a test's walk of the choices of one file
    for choice in &chosen {
        if choice.whole.start.line != choice.whole.end.line || chosen.iter().any(|other| other.otherwise == choice.whole) {
            continue;
        }
        let line = lines[choice.whole.start.line as usize - 1];
        let head_end = byte_at(text, choice.whole.start) - byte_at(text, Pos::new(choice.whole.start.line, 1));
        let head = &line[..head_end];
        let Some(head) = head.strip_suffix(" = ") else { continue };
        let lead = &head[indent(head)..];
        if !(lead.starts_with("derive ") || lead.starts_with("let ")) || byte_at(text, choice.whole.end) - byte_at(text, Pos::new(choice.whole.start.line, 1)) != line.len() {
            continue;
        }
        // The chain: each comparison and its value, and the last value.
        let (mut cases, mut current, mut subject) = (Vec::new(), *choice, None);
        let last = loop {
            let Some((compared_subject, value)) = compared(slice(current.condition)) else { break None };
            if subject.is_some_and(|subject| subject != compared_subject) {
                break None;
            }
            subject = Some(compared_subject);
            cases.push((value, slice(current.then)));
            match chosen.iter().find(|inner| inner.whole == current.otherwise) {
                Some(inner) => current = *inner,
                None => break Some(slice(current.otherwise)),
            }
        };
        let (Some(last), Some(subject)) = (last, subject) else { continue };
        let pad = " ".repeat(indent(head));
        let mut old = vec![format!("{head} ="), format!("{pad}  match {subject}")];
        old.extend(cases.iter().map(|(value, given)| format!("{pad}    {value} -> {given}")));
        old.push(format!("{pad}    else -> {last}"));
        let chain: String = cases.iter().map(|(value, given)| format!("{subject} == {value} ? {given} : ")).collect::<String>() + last;
        let at = choice.whole.start.line as usize - 1;
        let what = format!("the value at {}:{}", choice.whole.start.line, choice.whole.start.column);
        let back = lines_replaced(&lines, at, at + 1, &[format!("{head} ="), format!("{pad}  {chain}")]);
        let matched_at = choice.whole.start.line + 1;
        // The value matched in brackets over two lines, and the first
        // case's value so written: each is read where it stands.
        let mut subject_bracketed = vec![format!("{head} ="), format!("{pad}  match ("), format!("{pad}    {subject})")];
        subject_bracketed.extend(old[2..].iter().cloned());
        let mut value_bracketed = vec![old[0].clone(), old[1].clone(), format!("{pad}    {} -> (", cases[0].0), format!("{pad}      {})", cases[0].1)];
        value_bracketed.extend(old[3..].iter().cloned());
        // And each so written with a comment inside the brackets.
        let mut subject_commented = subject_bracketed.clone();
        subject_commented.insert(2, format!("{pad}    {BRACKETED_COMMENT}"));
        let mut value_commented = value_bracketed.clone();
        value_commented.insert(3, format!("{pad}      {BRACKETED_COMMENT}"));
        let subject_at = Pos::new(matched_at, (pad.len() + 2 + "match ".len() + 1) as u32);
        let bracketed_at = Pos::new(matched_at + 1, (pad.len() + 4 + 1) as u32);
        let ways = [
            ("its value matched in brackets over two lines", subject_bracketed, bracketed_at, None),
            ("its first case's value in brackets over two lines", value_bracketed, subject_at, None),
            ("its value matched in brackets with a comment inside", subject_commented, Pos::new(matched_at + 2, bracketed_at.column), Some(BRACKETED_COMMENT.to_string())),
            ("its first case's value in brackets with a comment inside", value_commented, subject_at, Some(BRACKETED_COMMENT.to_string())),
        ];
        for (written, way, subject, comment) in ways {
            found.push(MatchWritten { what: format!("{what}, {written}"), old: lines_replaced(&lines, at, at + 1, &way), back: back.clone(), subject, comment, simple: false });
        }
        // Written simply when no value it gives is a choice of its own.
        let simple = cases.iter().map(|(_, given)| *given).chain([last]).all(|given| !given.trim_start_matches('(').starts_with("if ")); // unmetered: a test's walk of one chain
        found.push(MatchWritten { what, old: lines_replaced(&lines, at, at + 1, &old), back, subject: subject_at, comment: None, simple });
    }
    // The block beneath line `at`: the lines indented deeper than it.
    let block = |at: usize| -> usize {
        let depth = indent(lines[at]);
        let mut end = at + 1;
        // unmetered: a test's walk of one file's lines
        while end < lines.len() && !lines[end].trim().is_empty() && indent(lines[end]) > depth {
            end += 1;
        }
        end
    };
    // unmetered: a test's walk of one file's lines
    for at in 0..lines.len() {
        let line = lines[at];
        let depth = indent(line);
        let pad = " ".repeat(depth);
        // A chain of `if` lines that ends with `else`.
        if let Some((subject, value)) = line.trim_start().strip_prefix("if ").and_then(compared) {
            let (mut old, mut next, mut closed) = (vec![format!("{pad}match {subject}"), format!("{pad}  {value}")], at, false);
            // Whether every block is one line that starts no choice.
            let mut simple = true;
            loop {
                let end = block(next);
                if end == next + 1 {
                    break;
                }
                simple &= end == next + 2 && plain_line(lines[next + 1]);
                old.extend(lines[next + 1..end].iter().map(|inner| format!("  {inner}")));
                next = end;
                let Some(following) = lines.get(next).filter(|following| indent(following) == depth) else { break };
                match following.trim_start() {
                    "else" => {
                        old.push(format!("{pad}  else"));
                        let end = block(next);
                        simple &= end == next + 2 && plain_line(lines[next + 1]);
                        old.extend(lines[next + 1..end].iter().map(|inner| format!("  {inner}")));
                        closed = end > next + 1;
                        next = end;
                        break;
                    }
                    other => match other.strip_prefix("else if ").and_then(compared) {
                        Some((again, value)) if again == subject => old.push(format!("{pad}  {value}")),
                        _ => break,
                    },
                }
            }
            if closed {
                // And with the value matched in brackets over two lines.
                let mut bracketed = vec![format!("{pad}match ("), format!("{pad}  {subject})")];
                bracketed.extend(old[1..].iter().cloned());
                // And with a comment inside the brackets.
                let mut commented = bracketed.clone();
                commented.insert(1, format!("{pad}  {BRACKETED_COMMENT}"));
                found.push(MatchWritten {
                    what: format!("the `if` chain at {}, its value matched in brackets over two lines", at + 1),
                    old: lines_replaced(&lines, at, next, &bracketed),
                    back: text.to_string(),
                    subject: Pos::new(at as u32 + 2, (depth + 2 + 1) as u32),
                    comment: None,
                    simple: false,
                });
                found.push(MatchWritten {
                    what: format!("the `if` chain at {}, its value matched in brackets with a comment inside", at + 1),
                    old: lines_replaced(&lines, at, next, &commented),
                    back: text.to_string(),
                    subject: Pos::new(at as u32 + 3, (depth + 2 + 1) as u32),
                    comment: Some(BRACKETED_COMMENT.to_string()),
                    simple: false,
                });
                found.push(MatchWritten {
                    what: format!("the `if` chain at {}", at + 1),
                    old: lines_replaced(&lines, at, next, &old),
                    back: text.to_string(),
                    subject: Pos::new(at as u32 + 1, (depth + "match ".len() + 1) as u32),
                    comment: None,
                    simple,
                });
            }
        }
        // The lines beneath the `for` over the stack.
        let Some(item) = line.trim_start().strip_prefix("for ").and_then(|rest| rest.split_once(" in stack(")).map(|(item, _)| item) else { continue };
        let end = block(at);
        let inner = depth + 2;
        let prefix = format!("if {item}.name == \"");
        let mut routes = Vec::new();
        let mut row = at + 1;
        // unmetered: a test's walk of one file's lines
        while row + 1 < end && indent(lines[row]) == inner && indent(lines[row + 1]) == inner + 2 && (row + 2 == end || indent(lines[row + 2]) == inner) {
            let Some(route) = lines[row].trim_start().strip_prefix(prefix.as_str()).and_then(|rest| rest.strip_suffix('"')) else { break };
            if !case_value(route) || route.contains(['.', '-']) {
                break;
            }
            routes.push((route, lines[row + 1]));
            row += 2;
        }
        if routes.is_empty() || row != end {
            continue;
        }
        let pad = " ".repeat(inner);
        // unmetered: the routes of one `for`
        let simple = routes.iter().all(|(_, shown)| plain_line(shown));
        for word in ["", "case "] {
            let mut old = vec![format!("{pad}match {item}.name")];
            // unmetered: the routes of one `for`
            for (route, shown) in &routes {
                old.push(format!("{pad}  {word}{route}"));
                old.push(format!("  {shown}"));
            }
            found.push(MatchWritten {
                what: format!("the pages beneath the `for` at {}, each written `{word}paywall`", at + 1),
                old: lines_replaced(&lines, at + 1, end, &old),
                back: text.to_string(),
                subject: Pos::new(at as u32 + 2, (inner + "match ".len() + 1) as u32),
                comment: None,
                simple,
            });
        }
    }
    found
}

/// `text` with each chain of `if` lines that ends with an `else if`
/// closed by an `else` beneath it that runs the lines that `else if` runs:
/// chains for [`choices_by_value_as_matches`] to write as a `match`.
pub fn chains_closed(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut at = 0;
    // unmetered: a test's walk of one file's lines
    while at < lines.len() {
        let line = lines[at];
        out.push(line.to_string());
        at += 1;
        if !line.trim_start().starts_with("else if ") {
            continue;
        }
        let depth = indent(line);
        let start = at;
        // unmetered: as above
        while at < lines.len() && !lines[at].trim().is_empty() && indent(lines[at]) > depth {
            out.push(lines[at].to_string());
            at += 1;
        }
        let closed = lines.get(at).is_some_and(|next| indent(next) == depth && next.trim_start().starts_with("else"));
        if !closed && at > start {
            out.push(format!("{}else", " ".repeat(depth)));
            out.extend(lines[start..at].iter().map(|inner| (*inner).to_string()));
        }
    }
    out.join("\n")
}
