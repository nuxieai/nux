//! A [`Refused`] value written out for whoever reads it: as text, for a
//! person or an agent reading a terminal ([`Refused::text`]), and as one
//! JSON value, for a tool ([`Refused::json`]). Both are written from the
//! one value, so they say the same thing.
//!
//! The text form gives each refusal its place as `file:line:column` and
//! its id, the line it is on with carets under the terminal cells of the
//! text that is wrong, the message, and then the Nux to write there
//! (`write:`) when the compiler knows it, or what to do (`fix:`), one
//! line for each other place that explains it, and, when more refusals
//! in its file are the same mistake and are not listed, one line that
//! counts them ([`Refusal::repeats`]), then an empty line. An
//! edit within one line, of a file at hand, is shown as that whole line
//! with the edit in place and its indentation left out, so `write:` reads
//! as the line to write; an edit over several lines, or of a file not at
//! hand, is shown as the text it puts in. An edit that puts a whole line
//! in and takes nothing out (the `use` line a file lacks, which carries
//! its own line break) is shown as that line after `write:`, rather than
//! as the line it is put beside. Where that leaves nothing,
//! `write:` has nothing after it. A refusal about a whole file has no line
//! to show. After the refusals,
//! the rule of each id they name, once for each id, as `id: rule`, in the
//! order the ids first appear, then an empty line. A fault of the
//! compiler's own follows them: one sentence says the compiler itself
//! failed and that this is its mistake and not the program's, then each
//! fault has its place and line as a refusal has them, and its detail on
//! a line of its own (`detail:`), for whoever reports it. Then one line
//! counts the refusals and faults, or, when some found are not listed
//! (counted by a listed refusal's `repeats`, or in [`Refused::more`]), how
//! many of how many found are shown; and says how far the compiler got, and when the
//! check's work ran out ([`Refused::ran_out`]), that it stopped there and
//! more may follow. Every part of it is read from the value's own fields,
//! never worked out from which refusals are listed, since the cap may
//! leave any of them out. When a listed refusal's id has a kind, the last
//! line names `nux explain` with the first such id, as a command to copy,
//! and says it shows a program refused with that id and the same program
//! corrected; when the listed refusals name more than one id with a kind,
//! the same line says it does the same for each of the others. With no
//! such id the count is the last line.
//!
//! Each of those is one line, whatever the files or the value hold: every
//! piece of text the form prints from them (file names, the source line,
//! the message, the fix, the edit's text, each note, a rule, a fault's
//! detail) is printed as [`shown`] gives it, which spells out every
//! character that could steer a terminal or break a line.
//!
//! A program that compiles may have [`Warnings`], written by the same
//! code: each warning laid out as a refusal is, with the word for one
//! ([`crate::warnings::WORD`]) between its place and its id, then the rule
//! of each id once ([`Warnings::text`]); in JSON, a list of them, each with
//! a refusal's fields in a refusal's order, less `repeats`
//! ([`Warnings::json`]). Whoever prints them writes the count of them
//! ([`Warnings::count`]) and the line naming `nux explain`
//! ([`Warnings::explain`]) where its own count line goes.
//!
//! The JSON form is written here by hand, so the library takes no
//! dependency for it. Every string is escaped as JSON requires: quotes,
//! backslashes and control characters; any other character is written as
//! it is, in UTF-8.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::refusals::{Edit, Fault, Place, Refusal, Refused, Stage, kind_of};
use crate::syntax::{Pos, Span};
use crate::warnings::{self, Warning, Warnings};
use crate::words;

impl Refused {
    /// The refusals as text, with the lines of `files` they are on. Each
    /// file is a path and its text, as handed to [`crate::check`]; a
    /// shipped library's lines are found by its path.
    pub fn text(&self, files: &[(&str, &str)]) -> String {
        let mut out = String::new();
        for refusal in &self.refusals {
            refusal_text(&mut out, refusal, files);
            out.push('\n');
        }
        rules_text(&mut out, &self.refusals);
        faults_text(&mut out, &self.faults, files);
        let listed = self.refusals.len().saturating_add(self.faults.len());
        let repeats = self.refusals.iter().map(|refusal| refusal.repeats).fold(0, usize::saturating_add);
        let total = listed.saturating_add(repeats).saturating_add(self.more);
        // How many were found is read from the value: what is listed, the
        // count each listed refusal carries, and `more`.
        let count = if total > listed {
            format!("{listed} of {total} shown")
        } else {
            let refusals = counted(self.refusals.len(), "refusal", "refusals");
            match self.faults.len() {
                0 => refusals,
                faults if self.refusals.is_empty() => counted(faults, "compiler fault", "compiler faults"),
                faults => format!("{refusals} and {}", counted(faults, "compiler fault", "compiler faults")),
            }
        };
        let these = if total == 1 { "this is" } else { "these are" };
        let reached = match self.stage {
            Stage::Reading => format!("Read; the program is checked once {these} fixed."),
            Stage::Checking if self.ran_out => {
                format!("Read, and checked until the check's work ran out; more may be refused once {these} fixed.")
            }
            Stage::Checking => format!("Read and checked; the plan is written once {these} fixed."),
            Stage::Writing if self.refusals.is_empty() && !self.faults.is_empty() => {
                "Read and checked; the compiler failed as it wrote the plan.".to_string()
            }
            Stage::Writing => "Read and checked; refused as the plan was written.".to_string(),
        };
        let _ = writeln!(out, "{count}. {reached}");
        explain_text(&mut out, &self.refusals);
        out
    }

    /// The refusals as one JSON value: `{ "stage", "ran_out", "more",
    /// "refusals", "faults" }`, each refusal with its id, file, start and end, message,
    /// edit or `null`, fix, other places, how many more like it in its file
    /// are not listed (`repeats`), and its kind's rule (`null` for an id
    /// with no kind), and each fault with its detail and its place or
    /// `null`. How many were found is the refusals and faults listed,
    /// their `repeats`, and `more`.
    pub fn json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"stage\":");
        string(&mut out, self.stage.name());
        let _ = write!(out, ",\"ran_out\":{},\"more\":{},\"refusals\":[", self.ran_out, self.more);
        for (index, refusal) in self.refusals.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            refusal_json(&mut out, refusal);
        }
        out.push_str("],\"faults\":[");
        for (index, fault) in self.faults.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            fault_json(&mut out, fault);
        }
        out.push_str("]}");
        out
    }
}

/// `text` as the text form prints every piece of text ([`shown`]), for a
/// tool that says what it refuses in the same form.
pub fn printed(text: &str) -> String {
    shown(text)
}

/// `text` as the JSON form writes every string, quotes included, for a
/// tool that says what it refuses in the same form.
pub fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_add(2));
    string(&mut out, text);
    out
}

/// `count` and the noun, one or many.
fn counted(count: usize, one: &str, many: &str) -> String {
    if count == 1 { format!("1 {one}") } else { format!("{count} {many}") }
}

/// The file's name as an author knows it: its path and `.pr` for Nux
/// source files, or its path as written for `.luau` scripts, `.wgsl` shaders,
/// and `.glb`/`.gltf` 3D model files.
fn named(file: &str) -> String {
    let lower = file.to_ascii_lowercase();
    if lower.ends_with(words::SCRIPT_EXTENSION)
        || lower.ends_with(words::SHADER_EXTENSION)
        || lower.ends_with(".glb")
        || lower.ends_with(".gltf")
    {
        file.to_owned()
    } else {
        format!("{file}{}", words::SOURCE_EXTENSION)
    }
}

/// The text of `file`: one handed in, under its path with or without
/// `.pr`, or a library the compiler ships.
pub(crate) fn source<'f>(files: &[(&'f str, &'f str)], file: &str) -> Option<&'f str> {
    // A path handed in twice: the copy the checker read, whatever order
    // the files are in ([`crate::check`]).
    files
        .iter()
        .filter(|(path, _)| path.strip_suffix(words::SOURCE_EXTENSION).unwrap_or(path) == file)
        .min()
        .map(|(_, text)| *text)
        .or_else(|| crate::library(file))
}

fn place_text(file: &str, at: Pos) -> String {
    format!("{}:{}:{}", shown(&named(file)), at.line, at.column)
}

/// What a refusal and a warning are both laid out from, in the text form
/// and the JSON form: one code lays out both.
struct Laid<'a> {
    /// The word printed before the id: none for a refusal, and
    /// [`warnings::WORD`] for a warning.
    word: Option<&'static str>,
    id: &'a str,
    file: &'a str,
    at: Span,
    message: &'a str,
    write: Option<&'a Edit>,
    fix: &'a str,
    /// Whether `fix` is its kind's general one ([`Refusal::general`]).
    general: bool,
    also: &'a [Place],
    /// A refusal's count of more like it in its file; none for a warning,
    /// which has no such count.
    repeats: Option<usize>,
    /// Its kind's rule, for the JSON form.
    rule: Option<&'static str>,
}

impl<'a> Laid<'a> {
    fn refusal(refusal: &'a Refusal) -> Self {
        Self {
            word: None,
            id: refusal.id,
            file: &refusal.file,
            at: refusal.at,
            message: &refusal.message,
            write: refusal.write.as_ref(),
            fix: &refusal.fix,
            general: refusal.general(),
            also: &refusal.also,
            repeats: Some(refusal.repeats),
            rule: kind_of(refusal.id).map(|kind| kind.rule),
        }
    }

    fn warning(warning: &'a Warning, kind_of: impl Fn(&str) -> Option<warnings::Kind>) -> Self {
        let kind = kind_of(warning.id);
        Self {
            word: Some(warnings::WORD),
            id: warning.id,
            file: &warning.file,
            at: warning.at,
            message: &warning.message,
            write: warning.write.as_ref(),
            fix: &warning.fix,
            general: kind.is_some_and(|kind| kind.fix == warning.fix),
            also: &warning.also,
            repeats: None,
            rule: kind.map(|kind| kind.rule),
        }
    }
}

fn refusal_text(out: &mut String, refusal: &Refusal, files: &[(&str, &str)]) {
    laid_text(out, &Laid::refusal(refusal), files);
}

fn laid_text(out: &mut String, refusal: &Laid<'_>, files: &[(&str, &str)]) {
    let _ = match refusal.word {
        Some(word) => writeln!(out, "{} {word} {}", place_text(refusal.file, refusal.at.start), shown(refusal.id)),
        None => writeln!(out, "{} {}", place_text(refusal.file, refusal.at.start), shown(refusal.id)),
    };
    let line = line_of(files, refusal.file, refusal.at.start.line);
    source_line(out, refusal.at, line);
    let _ = writeln!(out, "  {}", shown(refusal.message));
    let _ = match refusal.write {
        Some(edit) if inserts_lines(edit) => {
            // Each line it puts in, on a line of its own, under the first.
            let mut lines = edit.text.split('\n').filter(|line| !line.is_empty());
            let first = lines.next().unwrap_or_default();
            let _ = writeln!(out, "  write: {}", shown(first));
            for line in lines {
                let _ = writeln!(out, "         {}", shown(line));
            }
            Ok(())
        }
        Some(edit) => {
            let line = if edit.at.start.line == refusal.at.start.line { line } else { line_of(files, refusal.file, edit.at.start.line) };
            let written = with_edit(edit, line).unwrap_or_else(|| edit.text.clone());
            if written.is_empty() { writeln!(out, "  write:") } else { writeln!(out, "  write: {}", shown(&written)) }
        }
        None => Ok(()),
    };
    // The fix, after the edit when it says what the edit does not: a
    // fix written for this place, or the only remedy there is.
    if refusal.write.is_none() || !refusal.general {
        let _ = writeln!(out, "  fix: {}", shown(refusal.fix));
    }
    for also in refusal.also {
        let _ = writeln!(out, "  {} {}", place_text(&also.file, also.at.start), shown(&also.note));
    }
    if let Some(repeats) = refusal.repeats.filter(|repeats| *repeats > 0) {
        let _ = writeln!(out, "  and {repeats} more like this in this file");
    }
}

/// Whether an edit puts whole lines in and takes nothing out: it covers
/// no text, and what it puts in holds a line break. The text form shows
/// such an edit as the lines it puts in, each on a line of its own.
fn inserts_lines(edit: &Edit) -> bool {
    edit.at.start == edit.at.end && edit.text.contains('\n')
}

/// Line `line` of `file`, counted from 1, when the file is at hand and
/// has it: the one place the text form finds a line.
fn line_of<'f>(files: &[(&'f str, &'f str)], file: &str, line: u32) -> Option<&'f str> {
    let index = usize::try_from(line).ok()?.checked_sub(1)?;
    source(files, file)?.lines().nth(index)
}

/// `line`, the line an edit starts on, with the edit put in place and its
/// indentation left out ([`crate::lines::indent_of`]): `None` when the
/// edit runs over several lines, ends before it starts, or the line is
/// not at hand. The edit's columns count the line's characters; a column
/// past its end is its end.
fn with_edit(edit: &Edit, line: Option<&str>) -> Option<String> {
    let line = line.filter(|_| edit.at.start.line == edit.at.end.line && edit.at.start.column <= edit.at.end.column)?;
    let chars: Vec<char> = line.chars().collect();
    let column = |pos: Pos| usize::try_from(pos.column).unwrap_or(usize::MAX).saturating_sub(1).min(chars.len());
    let (start, end) = (column(edit.at.start), column(edit.at.end));
    let kept = |range: &[char]| range.iter().collect::<String>();
    let written = format!("{}{}{}", kept(chars.get(..start)?), edit.text, kept(chars.get(end..)?));
    Some(written.get(crate::lines::indent_of(&written)..).unwrap_or_default().to_string())
}

/// The line `text` of a place `at`, with carets under the text it covers;
/// nothing for an empty place, or a line not at hand.
fn source_line(out: &mut String, at: Span, text: Option<&str>) {
    if let (Some(text), false) = (text, at.start == at.end) {
        let number = at.start.line.to_string();
        let gutter = " ".repeat(number.len());
        let _ = writeln!(out, "  {number} | {}", shown(text));
        let (before, under) = caret(at, text);
        let _ = writeln!(out, "  {gutter} | {}{}", " ".repeat(before), "^".repeat(under));
    }
}

/// The rule of each id the refusals name, once, in the order each id is
/// first named: `id: rule` on a line of its own, then an empty line. An id
/// with no kind in the table has no rule to print.
fn rules_text(out: &mut String, refusals: &[Refusal]) {
    rules_of(out, refusals.iter().map(|refusal| (refusal.id, kind_of(refusal.id).map(|kind| kind.rule))));
}

/// [`rules_text`] for any list: each id with its kind's rule, or none for
/// an id with no kind.
fn rules_of<'i>(out: &mut String, ids: impl Iterator<Item = (&'i str, Option<&'static str>)>) {
    let mut printed = false;
    let mut seen = BTreeSet::new();
    for (id, rule) in ids {
        if !seen.insert(id) {
            continue;
        }
        if let Some(rule) = rule {
            let _ = writeln!(out, "{}: {}", shown(id), shown(rule));
            printed = true;
        }
    }
    if printed {
        out.push('\n');
    }
}

/// The line that names `nux explain` with the first id the refusals name
/// that has a kind, in order of appearance, and, when they name another
/// id with a kind, says it does the same for each; nothing when no id
/// they name has a kind.
fn explain_text(out: &mut String, refusals: &[Refusal]) {
    let ids = refusals.iter().filter_map(|refusal| kind_of(refusal.id)).map(|kind| kind.id);
    if let Some(line) = explain_of(ids, "shows a program refused with that id and the same program corrected") {
        out.push_str(&line);
    }
}

/// [`explain_text`] for any list of ids that have a kind, the line saying
/// `shows` of the first.
fn explain_of<'i>(mut ids: impl Iterator<Item = &'i str>, shows: &str) -> Option<String> {
    let first = ids.next()?;
    let others = if ids.any(|id| id != first) { "; `nux explain` does the same for each other id whose rule is above" } else { "" };
    Some(format!("`nux explain {}` {shows}{others}.\n", shown(first)))
}

impl Warnings {
    /// The warnings as text, with the lines of `files` they are on: each
    /// laid out as a refusal is, the word before its id, then an empty
    /// line; then the rule of each id they name, once for each id, as
    /// `id: rule`, then an empty line. Nothing when there is none.
    pub fn text(&self, files: &[(&str, &str)]) -> String {
        warnings_text(self, files, warnings::kind_of)
    }

    /// The warnings as one JSON list: each with a refusal's fields in a
    /// refusal's order, less `repeats`, and its kind's rule.
    pub fn json(&self) -> String {
        warnings_json(self, warnings::kind_of)
    }

    /// What a count line says of the warnings found, listed or counted:
    /// that there are this many and that they fail nothing. Nothing when
    /// none was found.
    pub fn count(&self) -> Option<String> {
        let listed = self.warnings.len();
        let found = listed.saturating_add(self.more);
        let (one, many) = (warnings::WORD, warnings::PLURAL);
        match (found, self.more) {
            (0, _) => None,
            (1, _) => Some(format!("1 {one}, which fails nothing: read it above.")),
            (found, 0) => Some(format!("{found} {many}, which fail nothing: read them above.")),
            (found, _) => Some(format!("{found} {many}, {listed} shown above. They fail nothing.")),
        }
    }

    /// The line that names `nux explain` with the first id the warnings
    /// name that has a kind, and, when they name another, says it does
    /// the same for each, followed by a line break; nothing when no id
    /// they name has a kind.
    pub fn explain(&self) -> Option<String> {
        warnings_explain(self, warnings::kind_of)
    }
}

/// [`Warnings::text`], each id's kind found by `kind_of`.
pub(crate) fn warnings_text(warnings: &Warnings, files: &[(&str, &str)], kind_of: impl Fn(&str) -> Option<warnings::Kind>) -> String {
    let mut out = String::new();
    for warning in &warnings.warnings {
        laid_text(&mut out, &Laid::warning(warning, &kind_of), files);
        out.push('\n');
    }
    rules_of(&mut out, warnings.warnings.iter().map(|warning| (warning.id, kind_of(warning.id).map(|kind| kind.rule))));
    out
}

/// [`Warnings::json`], each id's kind found by `kind_of`.
pub(crate) fn warnings_json(warnings: &Warnings, kind_of: impl Fn(&str) -> Option<warnings::Kind>) -> String {
    let mut out = String::from("[");
    for (index, warning) in warnings.warnings.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        laid_json(&mut out, &Laid::warning(warning, &kind_of));
    }
    out.push(']');
    out
}

/// [`Warnings::explain`], each id's kind found by `kind_of`.
pub(crate) fn warnings_explain(warnings: &Warnings, kind_of: impl Fn(&str) -> Option<warnings::Kind>) -> Option<String> {
    let ids = warnings.warnings.iter().filter_map(|warning| kind_of(warning.id)).map(|kind| kind.id);
    let shows = format!("shows a program that gets that {} and the same program without it", warnings::WORD);
    explain_of(ids, &shows)
}

/// The faults of the compiler's own: said once to be the compiler's
/// mistake and not the program's, then each with its place and line as a
/// refusal has them, and its detail on a line of its own, then an empty
/// line.
fn faults_text(out: &mut String, faults: &[Fault], files: &[(&str, &str)]) {
    if faults.is_empty() {
        return;
    }
    let here = if faults.len() == 1 { "at the place below" } else { "at the places below" };
    let _ = writeln!(
        out,
        "The compiler itself failed {here}. This is the compiler's mistake, not the program's: report it with the program and the detail.\n"
    );
    for fault in faults {
        match &fault.place {
            Some(place) => {
                let _ = writeln!(out, "{} {FAULT}", place_text(&place.file, place.at.start));
                source_line(out, place.at, line_of(files, &place.file, place.at.start.line));
            }
            None => {
                let _ = writeln!(out, "{FAULT}");
            }
        }
        let _ = writeln!(out, "  detail: {}", shown(&fault.detail));
        out.push('\n');
    }
}

/// What the text form calls a fault where a refusal has its id.
const FAULT: &str = "compiler fault";

/// How many terminal cells of `line`, the span's first line as written,
/// come before the span, and how many carets go under it: to its end, or
/// to the end of the line when it runs over several. Always at least one
/// caret. The span's columns count the line's characters; each takes the
/// cells of what [`shown`] makes of it, so a span over a spelled-out
/// character covers all of it. A column past the line's end takes one
/// cell, and the carets stop one column past it, so a span that runs far
/// past the line cannot make the line it prints long.
fn caret(at: Span, line: &str) -> (usize, usize) {
    let chars: Vec<char> = line.chars().collect();
    let past = chars.len().saturating_add(1);
    let start = usize::try_from(at.start.column).unwrap_or(usize::MAX).saturating_sub(1).min(chars.len());
    let end = if at.end.line == at.start.line {
        usize::try_from(at.end.column).unwrap_or(usize::MAX).saturating_sub(1).min(past)
    } else {
        chars.len()
    };
    let width = |from: usize, to: usize| -> usize {
        (from..to).map(|index| chars.get(index).map_or(1, |c| shown_cells(*c))).fold(0, usize::saturating_add)
    };
    (width(0, start), width(start, end).max(1))
}

/// `text` as the text form prints it, on one line and with nothing that
/// can steer a terminal: a tab is one space, and each character
/// [`steers`] names is spelled out as Rust writes it in a string, `\u{`,
/// its code in lowercase hex and `}` (ESC is `\u{1b}`, a line break
/// `\u{a}`), which is plain ASCII, one cell a character. Every other
/// character is printed as it is, a backslash too, so a spelled-out
/// character reads the same as its spelling typed into the text; the
/// JSON form tells the two apart.
fn shown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '\t' {
            out.push(' ');
        } else if steers(c) {
            out.push_str(&spelled(c));
        } else {
            out.push(c);
        }
    }
    out
}

fn spelled(c: char) -> String {
    format!("\\u{{{:x}}}", u32::from(c))
}

/// The cells `c` takes as [`shown`] prints it.
fn shown_cells(c: char) -> usize {
    if c == '\t' {
        1
    } else if steers(c) {
        spelled(c).len()
    } else {
        cells(c)
    }
}

/// Whether `c` could steer a terminal or break the form's lines if it were
/// printed: every control (C0 but the tab, which is shown as a space,
/// DEL and C1, line breaks among them), the line and paragraph
/// separators, and the characters that set the direction text is shown
/// in: the Arabic letter mark, the left-to-right and right-to-left marks,
/// the embeddings, overrides and isolates, and the deprecated format
/// characters after them.
///
/// Zero-width joiners and non-joiners, variation selectors, the
/// zero-width space, the word joiner and the byte order mark are printed
/// as they are: they join characters or choose how one is drawn, which
/// emoji and many scripts need to show right, and none of them moves the
/// cursor, starts an escape sequence or reorders the line.
fn steers(c: char) -> bool {
    let code = u32::from(c);
    c != '\t' && (c.is_control() || STEERING.iter().any(|&(low, high)| (low..=high).contains(&code)))
}

/// What [`steers`] names beyond the controls.
const STEERING: &[(u32, u32)] = &[(0x061C, 0x061C), (0x200E, 0x200F), (0x2028, 0x202E), (0x2066, 0x206F)];

/// How many terminal cells `c` takes in a fixed-width terminal: 0 for a
/// combining mark or a zero-width or format character; 2 for
/// an East Asian wide or fullwidth character, or an emoji shown as an
/// emoji by default; 1 for anything else.
///
/// It reads one character at a time from the ranges below, which cover
/// the common combining blocks, the CJK, Hangul, kana and fullwidth
/// blocks, and the emoji blocks. It does not join characters: an emoji
/// sequence of several characters (a flag, a skin tone, people joined
/// with a zero-width joiner) counts each of its characters, and a symbol
/// made an emoji by a variation selector stays one cell. A few symbols in
/// the emoji blocks that some terminals show narrow count as two, and
/// combining marks of scripts outside the ranges below count as one.
/// What [`steers`] names never reaches it: [`shown`] spells it out.
fn cells(c: char) -> usize {
    let code = u32::from(c);
    let within = |ranges: &[(u32, u32)]| ranges.iter().any(|&(low, high)| (low..=high).contains(&code));
    if within(ZERO_WIDTH) {
        0
    } else if within(WIDE) {
        2
    } else {
        1
    }
}

/// Characters that take no cell: combining marks, zero-width and format
/// characters, Hangul vowel and final jamo, and variation selectors.
const ZERO_WIDTH: &[(u32, u32)] = &[
    (0x00AD, 0x00AD),
    (0x0300, 0x036F),
    (0x0483, 0x0489),
    (0x0591, 0x05BD),
    (0x05BF, 0x05BF),
    (0x05C1, 0x05C2),
    (0x05C4, 0x05C5),
    (0x05C7, 0x05C7),
    (0x0610, 0x061A),
    (0x064B, 0x065F),
    (0x0670, 0x0670),
    (0x06D6, 0x06DC),
    (0x06DF, 0x06E4),
    (0x06E7, 0x06E8),
    (0x06EA, 0x06ED),
    (0x0900, 0x0902),
    (0x093A, 0x093A),
    (0x093C, 0x093C),
    (0x0941, 0x0948),
    (0x094D, 0x094D),
    (0x0951, 0x0957),
    (0x0962, 0x0963),
    (0x0E31, 0x0E31),
    (0x0E34, 0x0E3A),
    (0x0E47, 0x0E4E),
    (0x1160, 0x11FF),
    (0x1AB0, 0x1AFF),
    (0x1DC0, 0x1DFF),
    (0x200B, 0x200D),
    (0x2060, 0x2064),
    (0x20D0, 0x20FF),
    (0xFE00, 0xFE0F),
    (0xFE20, 0xFE2F),
    (0xFEFF, 0xFEFF),
    (0xE0001, 0xE0001),
    (0xE0020, 0xE007F),
    (0xE0100, 0xE01EF),
];

/// Characters that take two cells: East Asian wide and fullwidth
/// characters, and emoji shown as emoji by default.
const WIDE: &[(u32, u32)] = &[
    (0x1100, 0x115F),
    (0x231A, 0x231B),
    (0x2329, 0x232A),
    (0x23E9, 0x23EC),
    (0x23F0, 0x23F0),
    (0x23F3, 0x23F3),
    (0x25FD, 0x25FE),
    (0x2614, 0x2615),
    (0x2648, 0x2653),
    (0x267F, 0x267F),
    (0x2693, 0x2693),
    (0x26A1, 0x26A1),
    (0x26AA, 0x26AB),
    (0x26BD, 0x26BE),
    (0x26C4, 0x26C5),
    (0x26CE, 0x26CE),
    (0x26D4, 0x26D4),
    (0x26EA, 0x26EA),
    (0x26F2, 0x26F3),
    (0x26F5, 0x26F5),
    (0x26FA, 0x26FA),
    (0x26FD, 0x26FD),
    (0x2705, 0x2705),
    (0x270A, 0x270B),
    (0x2728, 0x2728),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
    (0x2E80, 0x303E),
    (0x3041, 0x33FF),
    (0x3400, 0x4DBF),
    (0x4E00, 0x9FFF),
    (0xA000, 0xA4CF),
    (0xA960, 0xA97F),
    (0xAC00, 0xD7A3),
    (0xF900, 0xFAFF),
    (0xFE10, 0xFE19),
    (0xFE30, 0xFE6F),
    (0xFF00, 0xFF60),
    (0xFFE0, 0xFFE6),
    (0x16FE0, 0x16FE4),
    (0x17000, 0x18AFF),
    (0x1B000, 0x1B2FF),
    (0x1F004, 0x1F004),
    (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A),
    (0x1F200, 0x1F202),
    (0x1F210, 0x1F23B),
    (0x1F240, 0x1F248),
    (0x1F250, 0x1F251),
    (0x1F260, 0x1F265),
    (0x1F300, 0x1F64F),
    (0x1F680, 0x1F6FF),
    (0x1F7E0, 0x1F7EB),
    (0x1F90C, 0x1F9FF),
    (0x1FA70, 0x1FAFF),
    (0x20000, 0x2FFFD),
    (0x30000, 0x3FFFD),
];

fn refusal_json(out: &mut String, refusal: &Refusal) {
    laid_json(out, &Laid::refusal(refusal));
}

fn laid_json(out: &mut String, refusal: &Laid<'_>) {
    out.push_str("{\"id\":");
    string(out, refusal.id);
    out.push_str(",\"file\":");
    string(out, refusal.file);
    span(out, refusal.at);
    out.push_str(",\"message\":");
    string(out, refusal.message);
    out.push_str(",\"write\":");
    match refusal.write {
        Some(edit) => edit_json(out, edit),
        None => out.push_str("null"),
    }
    out.push_str(",\"fix\":");
    string(out, refusal.fix);
    out.push_str(",\"also\":[");
    for (index, also) in refusal.also.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        place_json(out, also);
    }
    out.push(']');
    if let Some(repeats) = refusal.repeats {
        let _ = write!(out, ",\"repeats\":{repeats}");
    }
    out.push_str(",\"rule\":");
    match refusal.rule {
        Some(rule) => string(out, rule),
        None => out.push_str("null"),
    }
    out.push('}');
}

fn fault_json(out: &mut String, fault: &Fault) {
    out.push_str("{\"detail\":");
    string(out, &fault.detail);
    out.push_str(",\"place\":");
    match &fault.place {
        Some(place) => {
            out.push_str("{\"file\":");
            string(out, &place.file);
            span(out, place.at);
            out.push('}');
        }
        None => out.push_str("null"),
    }
    out.push('}');
}

fn edit_json(out: &mut String, edit: &Edit) {
    out.push('{');
    span_fields(out, edit.at);
    out.push_str(",\"text\":");
    string(out, &edit.text);
    out.push('}');
}

fn place_json(out: &mut String, place: &Place) {
    out.push_str("{\"file\":");
    string(out, &place.file);
    span(out, place.at);
    out.push_str(",\"note\":");
    string(out, &place.note);
    out.push('}');
}

/// `,"start":…,"end":…`.
fn span(out: &mut String, at: Span) {
    out.push(',');
    span_fields(out, at);
}

/// `"start":…,"end":…`.
fn span_fields(out: &mut String, at: Span) {
    let _ = write!(
        out,
        "\"start\":{{\"line\":{},\"column\":{}}},\"end\":{{\"line\":{},\"column\":{}}}",
        at.start.line, at.start.column, at.end.line, at.end.column
    );
}

/// `text` as a JSON string.
fn string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
