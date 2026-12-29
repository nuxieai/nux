//! Lines into the tree in [`crate::syntax`].
//!
//! Each line is read on its own. A line that cannot be read is refused and
//! skipped with everything indented under it, and reading goes on, so one
//! pass reports every place a file is wrong. Nothing here gives a name or
//! a type a meaning.
//!
//! Each comment is kept on the item its line of code starts, or on the
//! item that holds that line ([`crate::syntax::Comment`]): an item takes
//! the comments of its own line ([`noted`]) and of each line beneath it
//! that is not an item of its own ([`also`]). Each comment is copied once,
//! into the one item that keeps it.

use crate::expr::{Cursor, Read, over};
use crate::foreign;
use crate::hashed::HashSet;
use crate::limits::{MAX_ELSE_IFS, MAX_NAME_BYTES, MAX_PATH_BYTES, MAX_SOURCE_BYTES};
use crate::lines::{Line, lines};
use crate::syntax::{CaseMark, Given, Gives, along, count};
use crate::tokens::{leading_name, past_skipped, skipped};
use crate::refusals::{
    ANIMATOR_LINE, DECLARATION_IN_COMPONENT, DECLARATION_OUTSIDE_COMPONENT, ELSE_WITHOUT_IF, ENUM_DECLARATION, Edit, FILE_OTHER_LANGUAGE, FN_NO_BODY, KEYFRAMES_FRAME, LIMIT_ELSE_IFS, LIMIT_LEVELS, LIMIT_SOURCE_BYTES, LIMIT_USE_PATH_BYTES,
    LINE_NOT_A_CALL, Kind, ON_ACTION, ONCE_PER, ONCE_TASK_PER, PERSIST_DERIVE, PERSIST_PLACE, PERSIST_RESOURCE, SYNTAX_BAD_INDENT, SYNTAX_EXPECTED, SYNTAX_NOTHING_BENEATH, SYNTAX_TWICE, SYNTAX_UNKNOWN_DECLARATION,
    TASK_EVERY_TIME, TASK_LENGTH, TASK_SCHEDULE, TASK_WHEN, TAKE_PLACE, PREVIEW_PLACE, PERSON_PLACE, PERSON_BODY, TEST_PREFER, TEST_SIZE, TEST_TEXT_SIZE, TEST_UNKNOWN_STEP, TRANSFERABLE_ON_USE, VALUE_UNQUOTED, WHOLE_FILE,
};
use crate::syntax::{
    Action, Animator, AnimatorLine, AnimatorLineKind, Asked, Attribute, BlendEntry, Broken, Case, Comment, Component, Declaration, Derive, Does, Duration, Element, ElementTarget,
    EnumDecl, EnumVariant, Event, FailsCode, Expr, ExprKind, Field, File, Font, FontFace, Frame, FrameAt, Function, Goal, GoalLimit, GoalLimitKind, GoalTarget, Haptic, HapticBody, HapticTrack, Heading, HeadingAttribute, HeadingValue, IfCaseHead, Keyframes, Hearing, Layer, Limit, Made, Member, Mode, Move, ModeAt, Mutation, Name, Need, NeedsClause, Node, Nodes, Operation, OperationCase, OperationStep, OperationSteps, Parsed, Person, PersonGiven, Pos, Preference, Refused, Resource, RetryClause, RouteSurface, RouteTable, Preview,
     Runs, Schedule, Send, SendBody, Shape, Span, State, Step, StepPacing, StepPacingKind, Steps, Style, StylePart, TableRow, Tag, TagEvent, Take, Task, Test, TestStep, Text, Theme, ThemeToken,
    StepCase, ThenAt, TypeAlias, Typed, Unit, Use, UseName, VariantField, NodeCase, Chooses, Chooser, CaseWritten, CaseLines, Binds, Operator,
};
use crate::take_clock::SwipeDirection;
use crate::words::{self, StepWord};

/// Words that start a declaration at the top of a file.
const TOP: &[&str] = &[
    words::USE,
    words::COMPONENT,
    words::ENUM,
    words::SHAPE,
    words::TYPE,
    words::RESOURCE,
    words::SEND,
    words::SOURCE,
    words::EVENT,
    words::GOAL,
    words::FN,
    words::OPERATION,
    words::DERIVE,
    words::STYLE,
    words::THEME,
    words::FONT,
    words::KEYFRAMES,
    words::HAPTIC,
    words::TAKE,
    words::PREVIEW,
    words::PERSON,
];

/// Words that start a declaration inside a component.
pub(crate) const MEMBERS: &[&str] = &[
    words::ENUM,
    words::PROPS,
    words::STATE,
    words::DERIVE,
    words::MUTATION,
    words::ACTION,
    words::SLOT,
    words::VIEW,
    words::ANIMATOR,
    words::ON,
    words::TASK,
    words::TEST,
];

/// The words an author is told a line at the top of a file starts with:
/// [`TOP`] plus `routes`, which the reader reads there on its own arm
/// ([`Reader::declaration`]). `test` is told apart, as a test file's.
fn top_offered() -> Vec<&'static str> {
    TOP.iter().copied().chain([words::ROUTES]).collect()
}

/// The words an author is told a line in a component starts with:
/// [`MEMBERS`] less `test`, which is read there only for the checker to
/// refuse (`test.file`), and `enum`, read there only to be refused.
fn members_offered() -> Vec<&'static str> {
    MEMBERS.iter().copied().filter(|word| *word != words::TEST && *word != words::ENUM).collect()
}

/// Whether `word` starts a line the reader reads among a component's: a
/// member's word ([`MEMBERS`]), or `routes`, read there to be refused (a
/// table where it does not belong, or a `routes` with no name).
fn member_word(word: &str) -> bool {
    MEMBERS.contains(&word) || word == words::ROUTES
}

/// Reads one `.pr` file. Never fails and never panics: what could not be
/// read is in `refusals`, in the order of the file.
pub fn read(source: &str) -> Parsed {
    read_file(source, Spaced::Offer)
}

/// Whether a read of a file indented with tabs offers the edit that
/// indents it with spaces ([`spaced_edit`]): the read of a file as handed in
/// does; the read that judges that edit does not, so it is made once.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spaced {
    Offer,
    Judge,
}

fn read_file(source: &str, spaced: Spaced) -> Parsed {
    if source.len() > MAX_SOURCE_BYTES {
        let message = format!(
            "a file is at most {} MiB ({MAX_SOURCE_BYTES} bytes), and this one is {} bytes",
            MAX_SOURCE_BYTES.checked_shr(20).unwrap_or_default(),
            source.len()
        );
        return Parsed { file: File { unread: true, ..File::default() }, refusals: vec![*Refused::new(LIMIT_SOURCE_BYTES, WHOLE_FILE, message)] };
    }
    let mut reader = Reader {
        refusals: Vec::new(),
        lost: Vec::new(),
        tops: Vec::new(),
        else_ifs: 0,
        in_steps: false,
        source,
        starts: line_starts(source),
    };
    let tree = lines(source, &mut reader.refusals);
    let mut file = File::default();
    // What the first line at the top was refused with, if it was.
    let mut first: Option<&'static str> = None;
    for (index, line) in tree.top.iter().enumerate() {
        let read = reader.declaration(line);
        let item = reader.item(line, read);
        if let (0, Err(id)) = (index, &item) {
            first = Some(*id);
        }
        match item {
            Ok(Top::Use(used)) => file.uses.push(used),
            Ok(Top::Declared(declaration)) => {
                file.declarations.push(declaration);
                file.exported_declarations.push(false);
            }
            Ok(Top::Exported(declaration)) => {
                file.declarations.push(declaration);
                file.exported_declarations.push(true);
            }
            Ok(Top::Test(test)) => file.tests.push(test),
            Ok(Top::Take(take)) => file.takes.push(take),
            Ok(Top::Preview(preview)) => file.previews.push(preview),
            Ok(Top::Person(person)) => file.people.push(person),
            Ok(Top::Setting(setting)) => file.settings.push(setting),
            Ok(Top::Table(table)) => file.tables.push(table),
            Ok(Top::Goal(goal)) => file.goals.push(goal),
            Err(id) => {
                // A line displaced to the top of the file, or a line of a
                // component's own there (`props` indented with a tab),
                // belongs to the component above it, unless it starts a
                // declaration of the top.
                let word = first_word(line);
                let top = word.as_deref().is_some_and(starts_top);
                let stray = !top && (line.displaced || word.as_deref().is_some_and(member_word));
                let left = broken(line, id);
                match file.declarations.last_mut() {
                    Some(Declaration::Component(component)) if stray => component.broken.push(left),
                    _ => file.broken.push(left),
                }
            }
        }
        file.broken.append(&mut reader.tops);
        // A shape's refused fields leave the shape incomplete, which its
        // refusals' places say; they declare no name of their own. One
        // that starts a declaration of the top left what that may declare
        // in `tops` ([`Reader::fields`]).
        reader.lost.clear();
    }
    reader.refusals.sort_by_key(|refused| (refused.at.start, refused.at.end));
    if let Some(refused) = other_language(&tree, &file, first) {
        return Parsed { file: File { unread: true, ..File::default() }, refusals: vec![*refused] };
    }
    // A file indented with tabs: its first refusal of indentation carries
    // the edit that indents it with spaces, when there is one.
    if spaced == Spaced::Offer {
        if let Some(refused) = reader.refusals.iter_mut().find(|refused| refused.id == SYNTAX_BAD_INDENT.id).filter(|_| source.contains('\t')) {
            refused.write = spaced_edit(source);
        }
    }
    file.left = left(&tree.codes, &reader.refusals);
    file.unread = reader.refusals.iter().any(|refused| whole_file(refused.id));
    if !file.unread {
        account(&tree, &mut file, &reader.refusals);
    }
    file.comments_after = tree.after;
    Parsed { file, refusals: reader.refusals }
}

/// The edit that indents a file written with tabs two spaces a level
/// ([`crate::lines::tabs_as_spaces`]), given only when the file so written
/// is read with no refusal of indentation by this same reader: what
/// raises the refusal is what judges the edit, so the edit put in place
/// alone takes the refusal away. One more read of one file, made at most
/// once for a file and only for a file refused for its indentation, under
/// the reader's own limit of length (a file written with spaces past the
/// longest the reader reads is given no edit). The reader's work is
/// linear in its text and is not charged to the checker's budget, which
/// starts once every file is read; this read is of a text at most twice
/// as long as the file, so the reader's work stays linear.
fn spaced_edit(source: &str) -> Option<Edit> {
    let (edit, whole) = crate::lines::tabs_as_spaces(source)?;
    let judged = read_file(&whole, Spaced::Judge);
    judged.refusals.iter().all(|refused| refused.id != SYNTAX_BAD_INDENT.id && refused.id != LIMIT_SOURCE_BYTES.id).then_some(edit)
}

/// The reader's judgement of edits put in place in one file's text: what
/// it refused in the text as handed in, read once, and then one read of
/// the text with each edit in place ([`Judge::reads`]).
pub(crate) struct Judge<'s> {
    source: &'s str,
    before: Vec<Refused>,
}

impl<'s> Judge<'s> {
    /// One read of `source`, by the reader the compile reads it with.
    pub(crate) fn new(source: &'s str) -> Self {
        Self { source, before: read_file(source, Spaced::Judge).refusals }
    }

    /// Whether `edit`, put in place alone, leaves text this reader reads
    /// as well as it read the file there: on the lines the edit writes, it
    /// refuses nothing, by id and message, that it did not refuse on the
    /// lines the edit replaces, and it does not refuse the whole file
    /// where it did not before. An edit whose span is not in the text does
    /// not read. One more read of one text, of the file's length and the
    /// edit's, under the reader's own limit of length: an edited text past
    /// it is refused as a whole, so its edit does not read. The reader's
    /// work is linear in its text and is not charged to the checker's
    /// budget ([`spaced_edit`]).
    ///
    /// Nor does an edit read that removes a comment: one whose whole line
    /// of text, past its indentation, the span replaces, and that the
    /// replacement does not write again as a line of its own
    /// ([`keeps_comments`]).
    pub(crate) fn reads(&self, edit: &Edit) -> bool {
        let Some((start, end)) = offsets(self.source, edit) else { return false };
        if !keeps_comments(self.source, start, end, &edit.text) {
            return false;
        }
        let Some(edited) = put(self.source, edit) else { return false };
        let after = read_file(&edited, Spaced::Judge).refusals;
        let breaks = u32::try_from(edit.text.matches('\n').count()).unwrap_or(u32::MAX);
        let first = edit.at.start.line;
        let (last_before, last_after) = (edit.at.end.line, first.saturating_add(breaks));
        let on = |refused: &Refused, last: u32| whole_file(refused.id) || (refused.at.start.line <= last && refused.at.end.line >= first);
        // The refusals the edit's lines held, by id and message, gathered
        // once: so the edit is judged in one pass over each list.
        let held: HashSet<(&str, &str)> =
            self.before.iter().filter(|was| on(was, last_before)).map(|was| (was.id, was.message.as_str())).collect();
        after.iter().all(|refused| !on(refused, last_after) || held.contains(&(refused.id, refused.message.as_str())))
    }
}

/// Whether `text`, put in place of `source` from byte `start` to `end`,
/// writes again each comment that span holds whole: each line of the
/// source whose text past its indentation starts with `//` or `--` (a
/// comment, wherever it stands, [`crate::lines`]) and lies inside the
/// span from that text to its end, matched by what it says (its text after
/// the `//` or `--`, the spaces around it left out) against the lines of
/// `text` that are comments, as many times as it is held: a comment
/// written again with its mark written anew, `--` as `//`, is kept. A
/// comment the span covers only in part keeps the rest of its line, and
/// is not asked. Linear in the span and the replacement: each line of
/// either is looked at once.
fn keeps_comments(source: &str, start: usize, end: usize, text: &str) -> bool {
    // What a line says, when it is a comment.
    fn said(line: &str) -> Option<&str> {
        let line = line.trim_start_matches([' ', '\t']);
        line.strip_prefix(words::COMMENT).or_else(|| line.strip_prefix(words::DASHES)).map(str::trim)
    }
    // The comments the span holds whole, counted by what they say.
    let first = source.get(..start).and_then(|before| before.rfind('\n')).map_or(0, |at| at.saturating_add(1));
    let mut held: crate::hashed::HashMap<&str, usize> = crate::hashed::HashMap::new();
    // How many of them the replacement has not yet written again.
    let mut missing = 0usize;
    let mut from = first;
    for line in source.get(first..).unwrap_or_default().split('\n') { // unmetered: the lines the span touches, each once
        if from > end {
            break;
        }
        let begins = from.saturating_add(crate::lines::indent_of(line));
        let ends = from.saturating_add(line.trim_end().len());
        if let Some(says) = said(line).filter(|_| begins >= start && ends <= end) {
            let count = held.entry(says).or_insert(0);
            *count = count.saturating_add(1);
            missing = missing.saturating_add(1);
        }
        from = from.saturating_add(line.len()).saturating_add(1);
    }
    for line in text.split('\n') { // unmetered: the replacement's lines, each once
        if missing == 0 {
            break;
        }
        let Some(says) = said(line) else { continue };
        if let Some(count) = held.get_mut(says).filter(|count| **count > 0) {
            *count = count.saturating_sub(1);
            missing = missing.saturating_sub(1);
        }
    }
    missing == 0
}

/// The byte offsets in `source` of `edit`'s span, its columns counted in
/// characters as every [`Pos`] is; `None` when its span is not in the
/// text.
pub(crate) fn offsets(source: &str, edit: &Edit) -> Option<(usize, usize)> {
    let offset = |pos: Pos| -> Option<usize> {
        // Lines count from one.
        if pos.line == 0 {
            return None;
        }
        let mut start = 0usize;
        for _ in 1..pos.line {
            start = start.checked_add(source.get(start..)?.find('\n')?)?.checked_add(1)?;
        }
        let rest = source.get(start..)?;
        let line = rest.split('\n').next().unwrap_or_default();
        // The `\r` of a `\r\n` is the line's break, as `str::lines` reads it.
        let line = if rest.len() > line.len() { line.strip_suffix('\r').unwrap_or(line) } else { line };
        let column = usize::try_from(pos.column).ok()?.checked_sub(1)?;
        let within = match line.char_indices().nth(column) {
            Some((at, _)) => at,
            None if line.chars().count() == column => line.len(),
            None => return None,
        };
        start.checked_add(within)
    };
    let (start, end) = (offset(edit.at.start)?, offset(edit.at.end)?);
    (start <= end).then_some((start, end))
}

/// `source` with `edit` in place, its columns counted in characters as
/// every [`Pos`] is; `None` when its span is not in the text.
pub(crate) fn put(source: &str, edit: &Edit) -> Option<String> {
    let (start, end) = offsets(source, edit)?;
    Some([source.get(..start)?, edit.text.as_str(), source.get(end..)?].concat())
}

/// Whether a refusal of `id` refuses the whole file, so that nothing of it
/// is read ([`File::unread`]): it is past the longest text the reader
/// reads, a line of it nests past the deepest, which it cannot place, or
/// it is written in another language ([`other_language`]).
fn whole_file(id: &str) -> bool {
    id == LIMIT_SOURCE_BYTES.id || id == LIMIT_LEVELS.id || id == FILE_OTHER_LANGUAGE.id
}

/// The one refusal of a file written in another language, in place of a
/// refusal for each of its lines: at least two lines stand at its top,
/// the reader read none of them, and the first starts with a form another
/// language writes a declaration with, a row of the table of forms from
/// other languages at the place of a declaration (`import`, `function`,
/// `def`). The message gives that row's own words, so it names only the
/// form the table knows, never a language. The file is then not read
/// ([`whole_file`]), so every name brought in from it is broken, as a
/// file the reader refused line by line may have held it.
///
/// A file that starts with a line of Nux, or whose first line is not a
/// form of the table, is refused line by line as before, and so is a
/// file with one line at its top, which is one refusal already.
fn other_language(tree: &crate::lines::Tree, file: &File, first: Option<&'static str>) -> Option<Box<Refused>> {
    let none_read = file.uses.is_empty() && file.declarations.is_empty() && file.takes.is_empty() && file.previews.is_empty() && file.people.is_empty() && file.goals.is_empty();
    let row = first.and_then(foreign::row).filter(|row| row.found.contains(&foreign::Found::Declaration))?;
    if tree.top.len() < 2 || !none_read {
        return None;
    }
    let message = format!(
        "this file is not written in Nux: none of its {} lines at the top reads as Nux, and the first starts with `{}`: {}",
        tree.top.len(),
        row.form,
        row.message
    );
    Some(Refused::new(FILE_OTHER_LANGUAGE, WHOLE_FILE, message))
}

/// The one accounting of what the reader refused, after every layer of it
/// has read the file: splitting the lines (comments, indentation, lines
/// carried on), the tokens and the lines' grammar. Each refusal is
/// accounted for when a [`Broken`] covers its place and it is on a line of
/// code: the recovery that salvaged its line left one, with what that line
/// may declare. A refusal off every line of code (a comment written the
/// wrong way, which may hold a declaration) is never one a block's
/// [`Broken`] read, though the block runs past it, so it leaves its own
/// mark. Every other refusal leaves a mark by its place alone, whichever
/// layer raised it:
///
/// - On a line of code of a declaration or a member the reader kept, it
///   leaves what the lines beneath that one may declare ([`nested`]): the
///   reader read the line itself, and knows its name.
/// - Anywhere else in a component (a comment line among its members, or
///   indented below its last one), the component may hold names the
///   reader did not read. At the indentation of the top of the file, it
///   may have been a component's own line, and the members below it that
///   component's: what it covers runs to the component's end, the checker
///   says nothing there, and the file may hold names the reader did not
///   read.
/// - Anywhere else at the top of the file, or on a component's own line,
///   the file may hold names the reader did not read, and the line may
///   have been a component.
///
/// The place itself is refused text, and the block it is in and the one
/// that ends before it are incomplete ([`File::left`]), for every refusal
/// alike. One pass over the refusals, in order, with a search of the top
/// lines, of a component's members and of the lines of code for each that
/// is not accounted for, and one walk beneath each declaration or member
/// that leaves what it may declare: the reader's own bound.
fn account(tree: &crate::lines::Tree, file: &mut File, refusals: &[Refused]) {
    let mut covers: Vec<Span> = file.broken.iter().map(|broken| broken.span).collect();
    for declaration in &file.declarations {
        if let Declaration::Component(component) = declaration {
            covers.extend(component.broken.iter().map(|broken| broken.span));
        }
    }
    covers.sort_unstable_by_key(|span| span.start);
    let mut next = 0usize;
    // The furthest end of the covers that start at or before the refusal.
    let mut reach: Option<Pos> = None;
    for refused in refusals {
        let at = refused.at;
        while let Some(cover) = covers.get(next).filter(|cover| cover.start <= at.start) {
            reach = reach.max(Some(cover.end));
            next = next.saturating_add(1);
        }
        if reach.is_some_and(|reach| at.end <= reach) && on_code(tree, at) {
            continue;
        }
        let left = mark(tree, file, at);
        reach = reach.max(Some(left.end));
    }
    file.broken.sort_by_key(|broken| broken.span.start);
    for declaration in &mut file.declarations {
        if let Declaration::Component(component) = declaration {
            component.broken.sort_by_key(|broken| broken.span.start);
        }
    }
}

/// Whether the place `at` lies within a line of code's own text: one
/// search of the lines of code, which are in order.
fn on_code(tree: &crate::lines::Tree, at: Span) -> bool {
    let line = tree.codes.partition_point(|line| line.start <= at.start).checked_sub(1).and_then(|line| tree.codes.get(line));
    line.is_some_and(|line| line.start <= at.start && at.end <= line.end)
}

/// What a refusal at `at` that no [`Broken`] covers leaves, by its place
/// ([`account`]), put where it holds; gives the place it covers, which
/// holds `at`.
fn mark(tree: &crate::lines::Tree, file: &mut File, at: Span) -> Span {
    let unread = |component: bool| Broken { span: at, names: Vec::new(), more: true, component, brought: false };
    let within = |span: Span| span.start <= at.start && at.end <= span.end;
    let code = on_code(tree, at);
    let top = tree.top.partition_point(|line| line.start <= at.start).checked_sub(1).and_then(|line| tree.top.get(line));
    // The top line the place belongs to: the one it is in, or the one
    // above it when it is indented below that one's last line.
    let Some(top) = top.filter(|top| within(top.block()) || at.start.column > 1) else {
        file.broken.push(unread(true));
        return at;
    };
    let kept = file.declarations.partition_point(|declaration| declaration.span().start < top.start);
    let declaration = file.declarations.get_mut(kept).filter(|declaration| declaration.span() == top.block());
    match declaration {
        Some(Declaration::Component(component)) if !within(top.own()) => {
            let member = top.children.partition_point(|line| line.start <= at.start).checked_sub(1).and_then(|line| top.children.get(line));
            match member.filter(|member| code && within(member.block())) {
                Some(member) => {
                    let left = nested(member);
                    let span = left.span;
                    component.broken.push(left);
                    span
                }
                // At the indentation of the top of the file, among the
                // members, it may have been a component's own line, and
                // the members below it that component's.
                None if at.start.column <= 1 => {
                    let rest = Span::new(at.start, top.block().end.max(at.end));
                    component.broken.push(Broken { span: rest, ..unread(true) });
                    file.broken.push(unread(true));
                    rest
                }
                None => {
                    component.broken.push(unread(false));
                    at
                }
            }
        }
        Some(Declaration::Component(_)) | None => {
            file.broken.push(unread(true));
            at
        }
        Some(_) if code && within(top.block()) => {
            let left = nested(top);
            let span = left.span;
            file.broken.push(left);
            span
        }
        Some(_) => {
            file.broken.push(unread(true));
            at
        }
    }
}

/// The places of the refusals of `parsed` that nothing accounts for: no
/// [`Broken`] covers them, at the top of the file or in a component, and
/// the file is not refused as a whole ([`account`]). Always none; a test
/// asks.
#[doc(hidden)]
pub fn unaccounted(parsed: &Parsed) -> Vec<Span> {
    if parsed.file.unread {
        return Vec::new();
    }
    let mut covers: Vec<Span> = parsed.file.broken.iter().map(|broken| broken.span).collect();
    for declaration in &parsed.file.declarations {
        if let Declaration::Component(component) = declaration {
            covers.extend(component.broken.iter().map(|broken| broken.span));
        }
    }
    parsed
        .refusals
        .iter()
        .map(|refused| refused.at)
        .filter(|at| !covers.iter().any(|cover| cover.start <= at.start && at.end <= cover.end))
        .collect()
}

/// Where each block ends that a refused line may have belonged to, beside
/// the one that holds it ([`File::left`]): the end of the line of code
/// before the line each refusal is on, where the line's previous sibling
/// ends, and the last line beneath that, all the way down. A refusal
/// between lines of code (a comment written the wrong way) is placed the
/// same way. One search of the lines of code for each refusal, which are
/// in order, as the lines are.
fn left(codes: &[Span], refusals: &[Refused]) -> Vec<crate::syntax::Pos> {
    let mut left: Vec<crate::syntax::Pos> = Vec::new();
    for refused in refusals {
        let before = codes.partition_point(|line| line.end < refused.at.start);
        let Some(end) = before.checked_sub(1).and_then(|line| codes.get(line)).map(|line| line.end) else { continue };
        if left.last() != Some(&end) {
            left.push(end);
        }
    }
    left
}

/// Where each line of `source` starts, in bytes, the first at 0: one walk
/// of the text, for the edits the reader builds from the text as written.
fn line_starts(source: &str) -> Vec<usize> {
    std::iter::once(0).chain(source.match_indices('\n').map(|(at, _)| at.saturating_add(1))).collect()
}

/// Reads the tree of lines, whose depth [`lines`] bounds as it builds it.
/// Every block of a declaration, an action or a view is read from the
/// lines beneath its own, so the reader recurses no deeper than the lines
/// go. An `else if` is an `if` inside the `else` before it, so a chain of
/// them nests the tree it builds deeper than its lines go; [`MAX_ELSE_IFS`]
/// bounds that, so the tree is no deeper than the lines and that bound.
struct Reader<'s> {
    refusals: Vec<Refused>,
    /// The lines refused inside a member that declare a name of the
    /// component (a field of `props`, a row of `routes`), for the
    /// component's [`Broken`].
    lost: Vec<Broken>,
    /// The lines refused inside a component that declare a name at the
    /// top of the file (a component written a level too deep), for the
    /// file's [`Broken`].
    tops: Vec<Broken>,
    /// How many `else if`s the block being read sits beneath, in the
    /// chains around it: each nests the tree one level deeper than its
    /// lines.
    else_ifs: usize,
    /// Whether the lines being read are the steps beneath a send, where a
    /// line that is a value is read as one ([`Reader::step`]).
    in_steps: bool,
    /// The file's text, for the edits built from it as written.
    source: &'s str,
    /// Where each line of `source` starts ([`line_starts`]).
    starts: Vec<usize>,
}

fn start(line: &Line) -> Read<Cursor> {
    Cursor::of(&line.text, line.start).map(|cursor| cursor.noting(&line.comments))
}

/// The comments of a line that starts an item, for that item.
fn noted(line: &Line) -> Vec<Comment> {
    line.comments.clone()
}

/// Adds the comments of a line beneath an item that is not an item of its
/// own (an enum's values, attributes) to the item's.
fn also(comments: &mut Vec<Comment>, line: &Line) {
    comments.extend(line.comments.iter().cloned());
}

/// `trigger <name>` inside an `animator`.
fn trigger_line(line: &Line) -> Read<Name> {
    let mut cursor = start(line)?;
    cursor.expect_word(words::TRIGGER)?;
    let name = cursor.name("the trigger's name")?;
    cursor.finish()?;
    childless(line, &format!("a `{}` line", words::TRIGGER))?;
    Ok(name)
}

/// `<number> animation="..."` beneath a `blend` state.
fn blend_entry_line(line: &Line) -> Read<BlendEntry> {
    let mut cursor = start(line)?;
    let neg = cursor.eat(words::MINUS);
    let pos_start = cursor.here();
    let expr = cursor.expression()?;
    let value = match expr.kind {
        crate::syntax::ExprKind::Number(n) => if neg { -n } else { n },
        _ => {
            let message = format!("a `{}` entry starts with a numeric position followed by `{}=\"...\"`", words::BLEND, words::ANIMATION);
            return Err(Refused::new(ANIMATOR_LINE, line.own(), message));
        }
    };
    let pos_span = Span { start: pos_start, end: expr.span.end };
    let attributes = cursor.attributes()?;
    cursor.finish()?;
    childless(line, &format!("a `{}` entry", words::BLEND))?;
    Ok(BlendEntry { span: line.block(), position: Some((value, pos_span)), attributes })
}

/// `animation="..." weight=<expr>` beneath a `mix` state.
fn mix_entry_line(line: &Line) -> Read<BlendEntry> {
    let mut cursor = start(line)?;
    let attributes = cursor.attributes()?;
    cursor.finish()?;
    childless(line, &format!("a `{}` entry", words::MIX))?;
    if attributes.is_empty() {
        let message = format!("a `{}` entry takes `{}=\"...\"` and `{}=<number>`", words::MIX, words::ANIMATION, words::WEIGHT);
        return Err(Refused::new(ANIMATOR_LINE, line.own(), message));
    }
    Ok(BlendEntry { span: line.block(), position: None, attributes })
}

/// `to name` and the settings after it, beneath a line of a layer.
fn move_line(line: &Line) -> Read<Move> {
    let mut cursor = start(line)?;
    if cursor.first_name() != Some(words::MOVE_TO) {
        let message = format!("a line beneath a state, `{}` or `{}` is a move, as `{} idle`, the state it moves to", words::ENTRY, words::ANY, words::MOVE_TO);
        return Err(Refused::new(ANIMATOR_LINE, line.own(), message));
    }
    let at = cursor.here();
    cursor.expect_word(words::MOVE_TO)?;
    let word = cursor.since(at);
    let to = cursor.name("the state it moves to")?;
    let attributes = cursor.attributes()?;
    cursor.finish()?;
    childless(line, &format!("a `{}` line", words::MOVE_TO))?;
    Ok(Move { span: line.block(), word, to, attributes })
}

fn childless(line: &Line, what: &str) -> Read<()> {
    match line.children.first() {
        Some(child) => Err(Refused::new(SYNTAX_BAD_INDENT, child.own(), format!("expected nothing indented under {what}"))),
        None => Ok(()),
    }
}

/// The name a line starts with. For a line that reads into tokens, the
/// name its first token is, as the reader takes it: `if-ready` is a name
/// of its own, not `if`. For a line that does not, the name its text
/// starts with past what the tokens skip ([`past_skipped`]), by the one
/// rule for where a name ends ([`leading_name`]), so a refused line still
/// pairs as it was written: an `else` straight after a refused `if` line
/// goes with it, and is not refused again.
fn first_word(line: &Line) -> Option<String> {
    match start(line) {
        Ok(cursor) => cursor.first_name().map(str::to_string),
        Err(_) => Some(leading_name(past_skipped(&line.text))).filter(|word| !word.is_empty()).map(str::to_string),
    }
}

/// Whether a line is `name=value` pairs.
fn starts_attribute(line: &Line) -> bool {
    start(line).is_ok_and(|cursor| cursor.at_attribute())
}

/// Whether a line beneath an element starts one of its parts: `::` and a
/// name, as `::placeholder`.
fn starts_part(line: &Line) -> bool {
    start(line).is_ok_and(|cursor| cursor.is_mark(words::COLON))
}

/// A line of an action that runs an action:
/// `finish()`, `exit`, `purchase(annual, completed=finish)`.
///
/// PROVISIONAL, UNIV-6445: a send is written here too, as a plain call:
/// `exposed("headline")`. The checker knows it is a send from its
/// declaration. This is the one place that decides what a send looks like
/// at the call, so a mark for sends would be read here and nowhere else.
/// What an `else` line opens: the block beneath it, or, for `else if`, an
/// `if` of its own with its condition. Each carries where the `else`
/// line is.
enum Otherwise<T> {
    Block(Span),
    If(Span, T),
}

enum IfHead {
    Cond(Expr),
    Case(Box<IfCaseHead>),
}

/// Whether a line starts `else if`.
fn else_if(line: &Line) -> bool {
    start(line).is_ok_and(|mut cursor| cursor.eat_word(words::ELSE) && cursor.is_word(words::IF))
}

/// The `else` of the `if` the next `else` line pairs with, among `steps`:
/// the last line's, or, after `chain` `else if`s, the last of them.
fn open_steps(steps: &mut [Step], chain: usize) -> Option<&mut Option<Steps>> {
    let mut at = match steps.last_mut()? {
        Step::If { otherwise, .. } | Step::IfCase { otherwise, .. } => otherwise,
        _ => return None,
    };
    for _ in 0..chain {
        let Some(Steps { steps, .. }) = at else { return None };
        at = match steps.last_mut()? {
            Step::If { otherwise, .. } | Step::IfCase { otherwise, .. } => otherwise,
            _ => return None,
        };
    }
    Some(at)
}

/// [`open_steps`], for the lines of a view.
fn open_nodes(nodes: &mut [Node], chain: usize) -> Option<&mut Option<Nodes>> {
    let mut at = match nodes.last_mut()? {
        Node::If { otherwise, .. } | Node::IfCase { otherwise, .. } => otherwise,
        _ => return None,
    };
    for _ in 0..chain {
        let Some(Nodes { nodes, .. }) = at else { return None };
        at = match nodes.last_mut()? {
            Node::If { otherwise, .. } | Node::IfCase { otherwise, .. } => otherwise,
            _ => return None,
        };
    }
    Some(at)
}

/// [`open_steps`], for the lines of an `export operation`.
fn open_operation_steps(steps: &mut [OperationStep], chain: usize) -> Option<&mut Option<OperationSteps>> {
    let mut at = match steps.last_mut()? {
        OperationStep::If { otherwise, .. } | OperationStep::IfCase { otherwise, .. } => otherwise,
        _ => return None,
    };
    for _ in 0..chain {
        let Some(OperationSteps { steps, .. }) = at else { return None };
        at = match steps.last_mut()? {
            OperationStep::If { otherwise, .. } | OperationStep::IfCase { otherwise, .. } => otherwise,
            _ => return None,
        };
    }
    Some(at)
}

/// A view `if`'s condition as written, for a test's failure that names
/// the `if`; one carried over lines by a bracket is written with a space
/// for each run of spaces and line breaks, past the words `lead` it
/// starts with.
fn condition_written(line: &Line, at: Span, lead: &[&str]) -> String {
    written_in(line, at).map_or_else(
        || {
            let mut text = line.text.as_str();
            for word in lead {
                text = text.trim_start().strip_prefix(word).unwrap_or(text);
            }
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        },
        str::to_owned,
    )
}

fn call_line(cursor: &mut Cursor) -> Read<Expr> {
    let start = cursor.here();
    let call = cursor.term()?;
    match call.kind {
        ExprKind::Call { .. } | ExprKind::Name(_) => Ok(call),
        _ => Err(Refused::new(LINE_NOT_A_CALL, cursor.since(start), "expected an action's name or a call, such as `nav = back(nav)` or `finish()`")),
    }
}

/// An `if` line of an action or a view whose condition has been read, the
/// cursor standing after it, brackets and all, and followed by `then`:
/// refused as `line.if_then` ([`Refused::if_then`]) over `then` and the
/// rest of the line. Its edit, from the end of the condition to the end
/// of the line, writes each branch on a line of its own beneath the `if`,
/// two spaces past its indent, with `else` at its indent between them; it
/// is given when the line is one line of text with nothing beneath it, and
/// its branches can be told apart, neither holding an `if`
/// ([`Cursor::branches`]). Any other `if` line is left to the reading that
/// follows.
fn if_then(line: &Line, cursor: &Cursor) -> Read<()> {
    if !then_follows(cursor) {
        return Ok(());
    }
    let condition_end = cursor.since(line.start).end;
    let (then, branches) = cursor.branches();
    let end = cursor.last_token().end;
    let alone = line.start.line == line.end.line && line.children.is_empty();
    let written = branches.filter(|_| alone).and_then(|(yes, no)| {
        let no = match no {
            Some(no) => Some(written_in(line, no)?),
            None => None,
        };
        Some((written_in(line, yes)?, no))
    });
    let write = written.map(|(yes, no)| {
        let indent = " ".repeat(usize::try_from(line.start.column.saturating_sub(1)).unwrap_or_default());
        let mut text = format!("\n{indent}  {yes}");
        if let Some(no) = no {
            text.push_str(&format!("\n{indent}{}\n{indent}  {no}", words::ELSE));
        }
        Edit { at: Span::new(condition_end, end), text }
    });
    Err(Refused::if_then(Span::new(then.start, end), written, then.end == end, write))
}

/// A `given` whose read, read from `start`, is followed by quoted text, as
/// `given assigned "headline" = "sleep"`: a `given` names a read by its own
/// name, and the quoted text is taken for that name. Refused as
/// `syntax.expected` over the read and the text, with the edit that writes
/// the name alone when the text is one.
fn given_quoted(line: &Line, cursor: &mut Cursor, start: Pos) -> Box<Refused> {
    let Ok(quoted) = cursor.text("") else { return cursor.expected(SYNTAX_EXPECTED, &format!("`{}`", words::EQUALS)) };
    let at = cursor.since(start);
    let named = leading_name(&quoted.text) == quoted.text && !quoted.text.is_empty();
    let value = cursor.eat(words::EQUALS).then(|| cursor.expression().ok()).flatten().and_then(|value| written_in(line, value.span).map(str::to_string));
    let value = value.unwrap_or_else(|| "…".to_string());
    let name = if named { quoted.text.as_str() } else { "name" };
    let written = format!("{} {name} {} {value}", words::GIVEN, words::EQUALS);
    let message = format!("a `{}` names a read of the root by its name, then `{}` and the value: `{written}`", words::GIVEN, words::EQUALS);
    let fix = crate::refusals::Remedy::written(crate::refusals::Written::GivenQuoted, format!("Write `{written}`, with the name the root reads."));
    let write = named.then(|| Edit { at, text: quoted.text.clone() });
    Box::new(Refused { id: SYNTAX_EXPECTED.id, at, message, fix, write })
}

/// The text `at` covers on `line`, found by its line and column in the
/// file: `None` when `at` is not all on one line of the file among those
/// `line` holds. A line a bracket carries on holds the lines after it
/// whole, each after a line break, so its first line starts at the line's
/// own column and each after it at the file's first.
fn written_in(line: &Line, at: Span) -> Option<&str> {
    if at.start.line != at.end.line {
        return None;
    }
    let down = usize::try_from(at.start.line.checked_sub(line.start.line)?).ok()?;
    let (from, first) = match down.checked_sub(1) {
        None => (0, line.start.column),
        // unmetered: at most the line's own text, read once
        Some(after) => (line.text.match_indices('\n').nth(after)?.0.saturating_add(1), 1),
    };
    let row = line.text.get(from..)?;
    let row = row.split('\n').next().unwrap_or(row);
    let index = |pos: Pos| -> Option<usize> {
        let column = usize::try_from(pos.column.checked_sub(first)?).ok()?;
        // unmetered: at most the one line of text
        match row.char_indices().nth(column) {
            Some((index, _)) => Some(index),
            None if row.chars().count() == column => Some(row.len()),
            None => None,
        }
    };
    row.get(index(at.start)?..index(at.end)?)
}

/// The element whose lines beneath are being read: its tag, and whether
/// it shows a value already (after its tag or as its `text` attribute).
struct Holder {
    tag: String,
    shows: bool,
}

/// A case of a `match` in a view that gives a value where the view takes
/// an element (`given`), the `match` written on `line`, beneath `holder`
/// when it is an element's child: refused as `view.match`
/// ([`Refused::match_in_view`]) over the case, with no edit. Beneath an
/// element that shows nothing yet, its fix offers one name a `derive`
/// could take: what is matched and the element's tag (`mood_text`) when
/// the `match` reads one plain name, and no longer than a name may be;
/// else [`EXAMPLE_NAME`]. The name may be taken in the component already;
/// declaring it twice is refused saying so.
fn match_in_view(line: &Line, given: &Given, holder: Option<&Holder>) -> Box<Refused> {
    let plain = |name: &str| leading_name(name) == name && !name.contains(words::NAME_JOIN);
    let matched = start(line).ok().and_then(|mut cursor| {
        cursor.eat_word(words::MATCH);
        cursor.name("").ok().filter(|_| cursor.done()).map(|name| name.text)
    });
    let named = matched
        .zip(holder)
        .map(|(matched, holder)| format!("{matched}_{}", holder.tag))
        .filter(|name| plain(name) && name.len() <= MAX_NAME_BYTES)
        .unwrap_or_else(|| EXAMPLE_NAME.to_string());
    let content = holder.filter(|holder| !holder.shows).map(|holder| holder.tag.as_str());
    Refused::match_in_view(given, &named, content)
}

/// The name the fix of a `match` in a view offers for its `derive` when
/// none is made from what it matches and the element it stands beneath.
const EXAMPLE_NAME: &str = "chosen";

/// What follows `=`: an expression on the line, or one indented beneath
/// it, where it may be a `match` with a case per line. And the comments of
/// the line beneath that holds the value, for the item it is the value of.
fn value(mut cursor: Cursor, line: &Line) -> Read<(Expr, Vec<Comment>)> {
    if !cursor.done() {
        let value = cursor.expression()?;
        cursor.finish()?;
        childless(line, "a value that is written on its line")?;
        return Ok((value, Vec::new()));
    }
    let Some(only) = line.children.first() else {
        return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, "a value"));
    };
    if let Some(second) = line.children.get(1) {
        return Err(Refused::new(SYNTAX_BAD_INDENT, second.own(), "expected one value, and this line starts a second"));
    }
    whole_value(only)
}

/// A line that is a value as a whole: an expression, or a `match` with a
/// case per line beneath it. The line beneath `let name =`, and the last
/// line of steps that answer, are read by it. And the line's comments.
/// A `switch` with cases beneath it is refused here, with the choice to
/// write in its place built from its cases ([`foreign::switch_value`]).
fn whole_value(only: &Line) -> Read<(Expr, Vec<Comment>)> {
    let mut cursor = start(only)?;
    let switched = cursor.is_word(foreign::SWITCH) && !only.children.is_empty();
    // A `match` with its cases in braces on the line is an expression.
    let braced = cursor.is_word(words::MATCH) && cursor.braced_match();
    if braced || (!switched && !cursor.eat_word(words::MATCH)) {
        let value = cursor.expression()?;
        cursor.finish()?;
        childless(only, "an expression")?;
        return Ok((value, noted(only)));
    }
    let word = cursor.wrong();
    // `switch` is read past only where it stands for `match`: after
    // `match`, it is the author's own name (`match switch`).
    if switched {
        cursor.eat_word(foreign::SWITCH);
    }
    let matched = cursor.tall_expression()?;
    cursor.finish()?;
    let mut chooser = chooser(only, &matched.value);
    let mut heights = vec![matched.height];
    let mut cases = Vec::new();
    for case in &only.children {
        let (mut cursor, head) = case_start(case)?;
        if head.joined != Joined::Arrow {
            cursor.expect(words::LAMBDA)?;
        }
        let result = cursor.tall_expression()?;
        cursor.finish()?;
        childless(case, "a case")?;
        heights.push(result.height);
        let value = one_line(case, result.value.span);
        let simple = !case.text.contains('\n') && value.is_some() && !matches!(result.value.kind, ExprKind::If { .. } | ExprKind::Match { .. });
        chooser.cases.push(CaseWritten { at: head.at, pattern: head.written, word: head.word, mark: head.mark, head: head.head, value, lines: None, simple, above: above(case) });
        cases.push(Case { span: case.block(), pattern: head.pattern, value: result.value, comments: noted(case) });
    }
    if cases.is_empty() {
        let message = format!("expected the cases of a `{}` indented beneath it", words::MATCH);
        return Err(Refused::new(SYNTAX_NOTHING_BENEATH, cursor.last_token(), message));
    }
    if switched {
        return Err(foreign::switch_value(word, &chooser));
    }
    chooser.whole = !chooser.subject.is_empty() && chooser.cases.iter().all(|case| case.value.is_some());
    // A `match` is a node over its value and its cases, so it is held to
    // the same limit as any other expression.
    over(only.own(), &heights)?;
    let kind = ExprKind::Match { value: Box::new(matched.value), cases, chooser: Box::new(chooser) };
    Ok((Expr { span: only.block(), kind }, noted(only)))
}

/// The `match` written on `line`, matching `value`, as the reader keeps
/// it ([`Chooser`]), its cases still to read.
fn chooser(line: &Line, value: &Expr) -> Chooser {
    Chooser {
        at: line.block(),
        subject: one_line(line, value.span).unwrap_or_default(),
        binds: binds(value),
        indent: usize::try_from(line.start.column.saturating_sub(1)).unwrap_or_default(),
        cases: Vec::new(),
        whole: false,
        plain: !line.text.contains('\n') && plain_subject(value),
        held: Vec::new(),
    }
}

/// Whether `value`, the value a `match` matches, is a name or fields of
/// one read with `.`: a value that, compared with a case's pattern, reads
/// itself alone and narrows nothing.
fn plain_subject(value: &Expr) -> bool {
    match &value.kind {
        ExprKind::Name(_) => true,
        // unmetered: one step for each `.` of a value on one line, held to the depth of any expression
        ExprKind::Field { of, optional: false, .. } => plain_subject(of),
        _ => false,
    }
}

/// Whether `line` is one line of text that starts no `if`, `match` or
/// `for`, with nothing beneath it and no comment above it: what a case
/// whose `match` is given an edit runs or shows.
fn plain_line(line: &Line) -> bool {
    !line.text.contains('\n')
        && line.children.is_empty()
        && line.comments.is_empty()
        && ![words::IF, words::MATCH, words::FOR].contains(&leading_name(&line.text))
}

/// How tightly `value` binds where it is written beside an operator.
fn binds(value: &Expr) -> Binds {
    match &value.kind {
        ExprKind::If { .. } | ExprKind::Lambda { .. } | ExprKind::Match { .. } => Binds::Choice,
        ExprKind::Binary { operator: Operator::Otherwise | Operator::Or | Operator::And, .. } => Binds::Loose,
        ExprKind::Binary { operator: Operator::Equal | Operator::NotEqual | Operator::Less | Operator::AtMost | Operator::Greater | Operator::AtLeast, .. }
        | ExprKind::Is { .. }
        | ExprKind::Not(_) => Binds::Compared,
        _ => Binds::Tight,
    }
}

/// The text `at` covers on `line`, when it is on one line of text.
fn one_line(line: &Line, at: Span) -> Option<String> {
    written_in(line, at).map(str::to_string)
}

/// Whether `text`, one line, reads as a value standing on a line of its
/// own, as the reader reads the value of a `derive` or a `let` written
/// beneath its `=` ([`whole_value`]): by the same reader, its limits and
/// all, so a choice built from a `match`'s cases is not offered when it
/// nests deeper than [`crate::limits::MAX_DEPTH`] or is refused for
/// anything else. One read of the text: work linear in its length, which
/// whoever built it has charged.
pub(crate) fn reads_as_value(text: &str) -> bool {
    !text.contains('\n')
        && Cursor::of(text, Pos::new(1, 1)).and_then(|mut cursor| {
            cursor.expression()?;
            cursor.finish()
        })
        .is_ok()
}

/// The comments above a case, each as written from `//`.
fn above(case: &Line) -> Vec<String> {
    case.comments.iter().map(|comment| format!("{}{}", words::COMMENT, comment.text)).collect()
}

/// How the start of a case's line joins its pattern to what follows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Joined {
    /// Nothing follows the pattern, or something that is no such mark.
    None,
    /// A mark with more after it on the line: what follows is the case's
    /// line or value.
    Arrow,
    /// After `case`, a `:` or a `=>` that ends the line: the case's lines
    /// are beneath it.
    Beneath,
}

/// The start of a case's line ([`case_start`]).
struct CaseStart {
    /// Where its pattern is written.
    at: Span,
    pattern: crate::syntax::Pattern,
    /// The pattern as written.
    written: String,
    /// Whether it starts with `case`.
    word: bool,
    joined: Joined,
    /// The mark after the pattern, as written.
    mark: CaseMark,
    /// From the start of the line through that mark, or through the
    /// pattern when there is none.
    head: Span,
}

/// The start of a case's line: `case` when a pattern follows it, the
/// pattern, and the mark after it, read whichever way it is written, so
/// the checker can refuse a case of a `match` on an option written any
/// way but `case some(v) =>` or `case none =>` (`match.case_form`) with
/// the case as it is written now. The cursor stands after the mark that
/// joins the pattern to what follows it, or after the pattern when none
/// does.
fn case_start(case: &Line) -> Read<(Cursor, CaseStart)> {
    let mut cursor = start(case)?;
    let begins = cursor.here();
    let worded = cursor.is_word(words::CASE) && cursor.pattern_follows();
    if worded {
        cursor.eat_word(words::CASE);
    }
    let from = cursor.here();
    let pattern = cursor.case_pattern()?;
    let at = cursor.since(from);
    let written = written_in(case, at).map_or_else(String::new, str::to_string);
    let mark = if cursor.eat(words::ARROW) {
        CaseMark::Arrow
    } else if cursor.eat(words::LAMBDA) {
        CaseMark::Lambda
    } else if worded && cursor.eat(words::COLON) {
        CaseMark::Colon
    } else {
        CaseMark::None
    };
    let joined = match mark {
        CaseMark::None => Joined::None,
        CaseMark::Lambda | CaseMark::Colon if worded && cursor.done() => Joined::Beneath,
        _ => Joined::Arrow,
    };
    let head = cursor.since(begins);
    Ok((cursor, CaseStart { at, pattern, written, word: worded, joined, mark, head }))
}

/// A case of a `match` of lines or of a view, its pattern read: what
/// follows `->` on its line, as a line of its own with nothing beneath it,
/// or, with no `->`, `None`, its lines beneath it. And the start of its
/// line as read ([`CaseStart`]).
struct CaseHead {
    start: CaseStart,
    one: Option<Line>,
}

/// The pattern starting a case's line, and what the case holds: one line
/// after `->`, with nothing beneath the case, or, with nothing after the
/// pattern, the lines beneath it. A case with neither holds nothing, and
/// is refused (`syntax.nothing_beneath`): every case runs or shows
/// something, and a choice where only some cases do is an `if`. A case
/// of a `match` written with `case some(v)` (`option`, [`option_cases`])
/// may hold nothing: it runs or shows nothing.
fn case_head(case: &Line, chooses: Chooses, option: bool) -> Read<CaseHead> {
    let (mut cursor, start) = case_start(case)?;
    match start.joined {
        Joined::None if cursor.done() => {}
        Joined::Beneath => {}
        Joined::None => {
            cursor.expect(words::LAMBDA)?;
        }
        Joined::Arrow => {
            if cursor.done() {
                return Err(cursor.expected(SYNTAX_EXPECTED, &format!("what the case {} after `{}`", chooses.verb(), words::LAMBDA)));
            }
            childless(case, &format!("a case written on one line, after `{}`", words::LAMBDA))?;
            let rest = rest_of(case, cursor.here()).ok_or_else(|| cursor.expected(SYNTAX_EXPECTED, "a line"))?;
            return Ok(CaseHead { start, one: Some(rest) });
        }
    }
    let empty_allowed = option
        || (chooses == Chooses::Lines
            && start.word
            && (matches!(
                start.pattern,
                crate::syntax::Pattern::Text(_)
                    | crate::syntax::Pattern::Number(_)
                    | crate::syntax::Pattern::Or(_)
                    | crate::syntax::Pattern::Variant { .. }
                    | crate::syntax::Pattern::Name(_)
            )));
    if case.children.is_empty() && !empty_allowed {
        return Err(Refused::case_empty(start.at, chooses));
    }
    Ok(CaseHead { start, one: None })
}

/// When a frame is, from its head as written: `from`, `to`, a percent
/// from 0 to 100, or a time of 0 or more in `ms` or `s`. `None` for any
/// other head.
fn frame_at(head: &str) -> Option<FrameAt> {
    let number = |digits: &str| -> Option<f64> {
        let plain = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit() || c == '.') && digits.matches('.').count() <= 1 && digits != ".";
        plain.then(|| digits.parse::<f64>().ok()).flatten().filter(|number| number.is_finite())
    };
    match head {
        words::FROM => Some(FrameAt::Percent(0.0)),
        words::TO => Some(FrameAt::Percent(100.0)),
        _ => {
            if let Some(digits) = head.strip_suffix(primer_plan::property::words::PERCENT) {
                return number(digits).filter(|percent| *percent <= 100.0).map(FrameAt::Percent);
            }
            if let Some(digits) = head.strip_suffix(words::MILLISECONDS) {
                return number(digits).map(FrameAt::Time);
            }
            let digits = head.strip_suffix(words::SECONDS)?;
            number(digits).map(|seconds| FrameAt::Time(seconds * 1000.0))
        }
    }
}

/// A heading attribute's value read by the frame time and percent grammar:
/// a finite non-negative time in `ms` or `s` (including decimal times such as
/// `0.4s` and `1.2s`), or a finite non-negative percent (`40%`, `12.5%`).
fn heading_mark(raw: &str) -> Option<HeadingValue> {
    let number = |digits: &str| -> Option<f64> {
        let plain = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit() || c == '.') && digits.matches('.').count() <= 1 && digits != ".";
        plain.then(|| digits.parse::<f64>().ok()).flatten().filter(|number| number.is_finite())
    };
    if let Some(digits) = raw.strip_suffix(primer_plan::property::words::PERCENT) {
        return number(digits).map(HeadingValue::Percent);
    }
    if let Some(digits) = raw.strip_suffix(words::MILLISECONDS) {
        return number(digits).map(|ms| HeadingValue::Time { ms, unit: Unit::Milliseconds });
    }
    let digits = raw.strip_suffix(words::SECONDS)?;
    number(digits).map(|seconds| seconds * 1000.0).filter(|ms| ms.is_finite()).map(|ms| HeadingValue::Time { ms, unit: Unit::Seconds })
}

/// Byte offset immediately after a leading double-quoted string on `text`,
/// respecting backslash escapes. `None` if `text` does not hold a closed
/// leading double-quoted string.
fn quoted_end(text: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    let (_, first) = chars.next()?;
    if first != words::QUOTE {
        return None;
    }
    let mut escaped = false;
    for (index, c) in chars {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
        } else if c == words::QUOTE {
            return Some(index.saturating_add(c.len_utf8()));
        } else if c == '\n' {
            return None;
        }
    }
    None
}

/// Advances `pos` across `slice`.
fn advance_pos(mut pos: Pos, slice: &str) -> Pos {
    for c in slice.chars() {
        pos = if c == '\n' { Pos::new(pos.line.saturating_add(1), 1) } else { Pos::new(pos.line, pos.column.saturating_add(1)) };
    }
    pos
}

/// Byte length of one attribute expression (`name=value` or token) starting
/// at the start of `text`, stopping at whitespace outside quotes and brackets.
fn one_heading_piece(text: &str) -> usize {
    let mut depth: u32 = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
                continue;
            }
            if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth = depth.saturating_add(1),
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            c if c.is_whitespace() && depth == 0 => return index,
            _ => {}
        }
    }
    text.len()
}

/// Attributes written after a heading's quoted `id` on `line`, starting at
/// byte offset `from` and position `at`: reads `name=value` pairs whose
/// values may use the frame time grammar (`0.4s`, `1.2s`, `400.5ms`) as well
/// as ordinary expressions.
fn heading_attributes(line: &Line, mut offset: usize, mut at: Pos) -> Read<Vec<HeadingAttribute>> {
    let mut attributes = Vec::new();
    while let Some(rest) = line.text.get(offset..) {
        let ws: usize = rest.chars().take_while(|c| c.is_whitespace()).map(char::len_utf8).sum();
        if ws > 0 {
            at = advance_pos(at, rest.get(..ws).unwrap_or_default());
            offset = offset.saturating_add(ws);
        }
        let rest = line.text.get(offset..).unwrap_or_default();
        if rest.is_empty() {
            break;
        }
        let name_str = leading_name(rest);
        if !name_str.is_empty()
            && rest.get(name_str.len()..).is_some_and(|after| after.starts_with(words::EQUALS))
        {
            let eq_end = name_str.len().saturating_add(words::EQUALS.len());
            let after_eq = rest.get(eq_end..).unwrap_or_default();
            let val_len: usize = after_eq.chars().take_while(|c| !c.is_whitespace()).map(char::len_utf8).sum();
            let raw = after_eq.get(..val_len).unwrap_or_default();
            if let Some(value) = heading_mark(raw) {
                let name_end = advance_pos(at, name_str);
                let val_start = advance_pos(name_end, words::EQUALS);
                let val_end = advance_pos(val_start, raw);
                attributes.push(HeadingAttribute {
                    span: Span::new(at, val_end),
                    name: Name { text: name_str.to_string(), span: Span::new(at, name_end) },
                    value_span: Span::new(val_start, val_end),
                    value,
                });
                offset = offset.saturating_add(eq_end).saturating_add(val_len);
                at = val_end;
                continue;
            }
        }
        let piece_len = one_heading_piece(rest);
        let piece_text = rest.get(..piece_len).unwrap_or_default();
        let piece_end = advance_pos(at, piece_text);
        let piece = Line { start: at, end: piece_end, text: piece_text.to_string(), children: Vec::new(), comments: Vec::new(), displaced: line.displaced };
        let mut cursor = start(&piece)?;
        if !cursor.at_attribute() {
            return Err(cursor.expected(SYNTAX_EXPECTED, &format!("an attribute, as `name{}value`", words::EQUALS)));
        }
        let attr = cursor.attribute()?;
        cursor.finish()?;
        attributes.push(HeadingAttribute { span: attr.span, name: attr.name, value_span: attr.value.span, value: HeadingValue::Other(attr.value) });
        offset = offset.saturating_add(piece_len);
        at = piece_end;
    }
    Ok(attributes)
}

/// A heading of a `keyframes` block: the quoted `id` of an element,
/// the attributes after it on its line (`from=` and `to=`, which the
/// checker reads), and that element's frames beneath it
/// ([`Self::frame`]): at least one, unless its line has an attribute,
/// which says something of the element without a frame.
fn heading_head(line: &Line) -> Read<(Text, Vec<HeadingAttribute>, Cursor)> {
    let lead: usize = line.text.chars().take_while(|c| c.is_whitespace()).map(char::len_utf8).sum();
    let trimmed = line.text.get(lead..).unwrap_or_default();
    let Some(end_rel) = quoted_end(trimmed) else {
        let mut cursor = start(line)?;
        let name = cursor.quoted_name("the quoted `id` of an element")?;
        let attributes = cursor
            .attributes()?
            .into_iter()
            .map(|attr| HeadingAttribute { span: attr.span, name: attr.name, value_span: attr.value.span, value: HeadingValue::Other(attr.value) })
            .collect();
        return Ok((name, attributes, cursor));
    };
    let head_end_byte = lead.saturating_add(end_rel);
    let head_text = line.text.get(..head_end_byte).unwrap_or_default();
    let head_end = advance_pos(line.start, head_text);
    let head_line = Line { start: line.start, end: head_end, text: head_text.to_string(), children: Vec::new(), comments: Vec::new(), displaced: line.displaced };
    let mut cursor = start(&head_line)?;
    let name = cursor.quoted_name("the quoted `id` of an element")?;
    cursor.finish()?;
    let attributes = heading_attributes(line, head_end_byte, head_end)?;
    Ok((name, attributes, cursor))
}

/// What a frame's head that [`frame_at`] does not read is refused with.
fn frame_head_refused(head: &str) -> String {
    let percent = head.strip_suffix(primer_plan::property::words::PERCENT).and_then(|digits| digits.parse::<f64>().ok());
    match percent {
        Some(percent) if percent > 100.0 => format!("`{head}` is past the block's end: a frame's percent is from `0%` to `100%`"),
        _ => format!(
            "`{head}` is not when a frame is: a frame starts with `{}`, `{}`, a percent such as `50%`, or a time such as `100ms` or `1.2s`",
            words::FROM,
            words::TO
        ),
    }
}

/// Whether the cases beneath a `match`, `cases`, take apart an option or a
/// tagged enum (so a case may hold nothing and show nothing): one of them is
/// written `case some(v)`, or a variant pattern `case Variant(...)`, or
/// multiple `case <name>` arms.
fn option_cases(cases: &[Line]) -> bool {
    let any_some_or_variant = cases.iter().any(|case| {
        case_start(case).is_ok_and(|(_, start)| {
            matches!(
                start.pattern,
                crate::syntax::Pattern::Some(_) | crate::syntax::Pattern::Variant { .. }
            )
        })
    });
    if any_some_or_variant {
        return true;
    }
    cases.len() >= 2
        && cases.iter().all(|case| {
            case_start(case).is_ok_and(|(_, start)| {
                start.word
                    && matches!(
                        start.pattern,
                        crate::syntax::Pattern::Name(_)
                            | crate::syntax::Pattern::Variant { .. }
                            | crate::syntax::Pattern::Or(_)
                    )
            })
        })
}

/// The rest of `line` from `at`, a place on it where a token starts, as a
/// line of its own with nothing beneath it: what a case of a `match`
/// writes after `->`, read as the line it is.
fn rest_of(line: &Line, at: Pos) -> Option<Line> {
    let mut here = line.start;
    for (index, c) in line.text.char_indices() {
        if here == at {
            let text = line.text.get(index..)?.to_string();
            return Some(Line { start: at, end: line.end, text, children: Vec::new(), comments: Vec::new(), displaced: line.displaced });
        }
        here = if c == '\n' { Pos { line: here.line.saturating_add(1), column: 1 } } else { Pos { line: here.line, column: here.column.saturating_add(1) } };
    }
    None
}

/// Whether `line`, what a case of a `match` of lines writes after `->`,
/// starts a line that is not whole on its own: a `let`, which no line
/// after it in the case would read, or a block `if` or `match`, whose
/// lines go beneath. Such a line is refused there, as `syntax.expected`.
fn not_one_line(line: &Line) -> Option<Box<Refused>> {
    let cursor = start(line).ok()?;
    let at = cursor.wrong();
    let message = if cursor.is_word(words::LET) && cursor.name_follows() {
        format!(
            "after `{}`, a case runs one line whole on its own, and a `{}` there names a value no line reads: write the case alone on its line with its lines beneath it",
            words::LAMBDA,
            words::LET
        )
    } else if (cursor.is_word(words::IF) && !conditional_value(line)) || cursor.is_word(words::MATCH) {
        let word = if cursor.is_word(words::IF) { words::IF } else { words::MATCH };
        format!(
            "after `{}`, a case runs one line whole on its own, and `{word}` holds its lines beneath it: write the case alone on its line with the `{word}` indented beneath it",
            words::LAMBDA
        )
    } else {
        return None;
    };
    Some(Refused::new(SYNTAX_EXPECTED, at, message))
}

/// Whether `line`, what a case of a `match` in a view writes after `->`,
/// starts with a word that holds lines beneath it, an `if`, a `match` or
/// a `for`, and is no element. Such a line is refused there, as
/// `syntax.expected`.
fn not_one_element(line: &Line) -> Option<Box<Refused>> {
    let cursor = start(line).ok()?;
    let word = [words::IF, words::MATCH, words::FOR].into_iter().find(|word| cursor.is_word(word) && !cursor.at_attribute())?;
    let message = format!(
        "after `{}`, a case shows one element, and a `{word}` is not one: write the element the case shows after `{0}`",
        words::LAMBDA
    );
    Some(Refused::new(SYNTAX_EXPECTED, cursor.wrong(), message))
}

/// The value a case of a `match` in a view, the line `case`, gives after
/// `=>` (or `->`) where the view takes an element, when it gives one:
/// quoted text, a template, a number, `true`, `false`, `none`, or any
/// value that does not start with a name.
fn gives_value(case: &Line) -> Option<Given> {
    let (mut cursor, start) = case_start(case).ok()?;
    let pattern = start.written;
    if start.joined != Joined::Arrow || cursor.done() {
        return None;
    }
    if matches!(cursor.first_name(), Some(name) if ![words::TRUE, words::FALSE, words::NONE].contains(&name)) {
        return None;
    }
    let value = cursor.expression().ok()?;
    let gives = match &value.kind {
        ExprKind::Text(_) | ExprKind::Template(_) => Gives::Text,
        ExprKind::Number(_) => Gives::Number,
        ExprKind::Negative(inner) if matches!(inner.kind, ExprKind::Number(_)) => Gives::Number,
        _ => Gives::Value,
    };
    let value = written_in(case, value.span)?.to_string();
    Some(Given { at: case.own(), pattern, value, gives })
}

/// A line at the top of a file, read.
enum Top {
    Use(Use),
    Declared(Declaration),
    Exported(Declaration),
    /// A test beneath no component.
    Test(Test),
    /// A take beneath no component.
    Take(Take),
    /// A preview beneath no component.
    Preview(Preview),
    /// A named person for Play beneath no component.
    Person(Person),
    /// `size 390x844`, `prefer prefers-color-scheme dark` or `text-size
    /// 23`, beneath no test: what every test of a test file starts with.
    Setting(TestStep),
    /// `routes nav` and its rows.
    Table(RouteTable),
    /// `goal "$purchase_completed" within 14d`.
    Goal(Goal),
}

/// Whether a line is where it was written: splitting the lines did not
/// refuse its indentation, nor that of a line a bracket carries it on
/// over, so its place is not a guess ([`Line::displaced`]).
fn placed(line: &Line) -> bool {
    !line.displaced
}

/// Whether every line beneath `line`, at any depth, is where it was
/// written ([`placed`]). Looks at each line beneath once.
fn placed_beneath(line: &Line) -> bool {
    let mut beneath: Vec<&Line> = line.children.iter().collect();
    while let Some(child) = beneath.pop() {
        if !placed(child) {
            return false;
        }
        beneath.extend(child.children.iter());
    }
    true
}

/// What reading a line gives, which says whose the lines beneath it are:
/// the read's own (a value beneath `=`, a `match`'s cases), so that the lines beneath are part of what was read, or each
/// its own, handed to the reader as a line of their own (a component's
/// members, an action's lines, a row's attribute lines).
trait Beneath {
    fn owns_beneath(&self) -> bool;
}

impl Beneath for Top {
    fn owns_beneath(&self) -> bool {
        match self {
            Top::Use(_) | Top::Setting(_) | Top::Goal(_) => true,
            // A test's steps, a take's, a preview's use, a person's givens, and a send's, are each a line of their own.
            Top::Test(_) | Top::Take(_) | Top::Preview(_) | Top::Person(_) | Top::Table(_) => false,
            Top::Declared(Declaration::Send(send)) | Top::Exported(Declaration::Send(send)) => send.body.is_none(),
            Top::Declared(declaration) | Top::Exported(declaration) => !matches!(
                declaration,
                Declaration::Component(_)
                    | Declaration::Shape(_)
                    | Declaration::Style(_)
                    | Declaration::Theme(_)
                    | Declaration::Font(_)
                    | Declaration::Keyframes(_)
                    | Declaration::Haptic(_)
                    | Declaration::Tag(_)
            ),
        }
    }
}

impl Beneath for Member {
    fn owns_beneath(&self) -> bool {
        matches!(
            self,
            Member::State(_)
                | Member::Derive(_)
                | Member::Resource(_)
                | Member::Send(Send { body: None, .. })
                | Member::Mutation(_)
                | Member::Asked(_)
                | Member::Goal(_)
        )
    }
}

impl Beneath for Step {
    fn owns_beneath(&self) -> bool {
        !matches!(self, Step::If { .. } | Step::Match { .. })
    }
}

/// A case's lines beneath are lines of an action, each read on its own;
/// a case written on one line has none, and is refused if it does.
impl Beneath for StepCase {
    fn owns_beneath(&self) -> bool {
        false
    }
}

impl Beneath for OperationStep {
    fn owns_beneath(&self) -> bool {
        !matches!(self, OperationStep::If { .. } | OperationStep::Match { .. })
    }
}

impl Beneath for OperationCase {
    fn owns_beneath(&self) -> bool {
        false
    }
}

/// An element's lines beneath are its attribute lines and its children,
/// each read as a line of its own, as an `if`'s are.
impl Beneath for Node {
    fn owns_beneath(&self) -> bool {
        false
    }
}

/// A part's lines beneath are its attribute lines, each read on its own.
impl Beneath for StylePart {
    fn owns_beneath(&self) -> bool {
        false
    }
}

/// A frame's lines beneath are its attribute lines, each read on its own.
impl Beneath for Frame {
    fn owns_beneath(&self) -> bool {
        false
    }
}

/// A heading's lines beneath are its frames, each read on its own.
impl Beneath for Heading {
    fn owns_beneath(&self) -> bool {
        false
    }
}

/// A `haptic` heading's lines beneath are its pulses, each read on its own.
impl Beneath for HapticTrack {
    fn owns_beneath(&self) -> bool {
        false
    }
}

/// A layer's lines beneath are its states, each read on its own.
impl Beneath for Layer {
    fn owns_beneath(&self) -> bool {
        false
    }
}

/// A state's lines beneath are its moves, each read on its own.
impl Beneath for AnimatorLine {
    fn owns_beneath(&self) -> bool {
        false
    }
}

/// A move takes nothing beneath it.
impl Beneath for Move {
    fn owns_beneath(&self) -> bool {
        true
    }
}

/// A `given` line of a `person` takes nothing beneath it.
impl Beneath for PersonGiven {
    fn owns_beneath(&self) -> bool {
        true
    }
}

/// A row of a `routes` table takes nothing beneath it: a line there is a
/// row of its own, nested under it.
impl Beneath for TableRow {
    fn owns_beneath(&self) -> bool {
        false
    }
}

/// A case's lines beneath are lines of a view, each read on its own; a
/// case written on one line has none, and is refused if it does.
impl Beneath for NodeCase {
    fn owns_beneath(&self) -> bool {
        false
    }
}

/// An `else`'s lines beneath are lines of the block it opens.
impl<T> Beneath for Option<Otherwise<T>> {
    fn owns_beneath(&self) -> bool {
        false
    }
}

/// The lines that take nothing beneath them: a field, an attribute line, the line beneath `on`, a task's schedule, a step of a test.
macro_rules! owns_beneath {
    ($($read:ty),*) => {
        $(impl Beneath for $read {
            fn owns_beneath(&self) -> bool {
                true
            }
        })*
    };
}
owns_beneath!(Field, EnumVariant, TagEvent, Vec<Attribute>, Schedule, Heard, TestStep, ThemeToken, FontFace, Answer, Name, BlendEntry);

/// The line beneath `on`: the action, and how often it may start an
/// Experience ([`heard_line`]).
struct Heard {
    limit: Limit,
    action: Expr,
}

/// The last line beneath a send with an answer type, read as its answer.
struct Answer(Expr);

/// Whether a line is a value: not a step that starts with a word of its
/// own (`let`, a block `if`, `else`, `send`, `refresh`) or writes a state.
/// A line that starts with `if` is a value when it is a value written with
/// `if` ([`conditional_value`]), which the reader of values refuses
/// (`value.if_then`). The last line beneath a send with an answer
/// type is its answer when it is one; in steps, any other line that is one
/// and is not a call is read as a value too ([`Reader::step`]).
fn answer_line(line: &Line) -> bool {
    let steps = [words::LET, words::ELSE, words::SEND, words::REFRESH];
    match first_word(line) {
        Some(word) if word == words::IF => conditional_value(line),
        // A `match` is the answer when each case gives a value on its own
        // line, and lines of steps when a case holds lines beneath it.
        Some(word) if word == words::MATCH => line.children.iter().all(|case| case.children.is_empty()),
        Some(word) if steps.contains(&word.as_str()) => false,
        _ => !start(line).is_ok_and(|cursor| cursor.at_assignment()),
    }
}

/// Whether `then` follows an `if`'s condition, the cursor standing after
/// it: what tells a value written with `if`, `then` and `else` from a
/// block `if`, whose lines are beneath it. Every reader of a line that
/// starts with `if` asks this: [`conditional_value`], and [`if_then`] for
/// the lines of an action or a view, where such a line is refused.
fn then_follows(cursor: &Cursor) -> bool {
    cursor.is_word(words::THEN)
}

/// Whether a line is a value written with `if`, `then` and `else`, which
/// the reader of values refuses (`value.if_then`) with its edit to
/// `c ? a : b`: it starts with `if`, and `then` follows the condition
/// ([`then_follows`]).
fn conditional_value(line: &Line) -> bool {
    start(line).is_ok_and(|mut cursor| cursor.eat_word(words::IF) && cursor.expression().is_ok() && then_follows(&cursor))
}

impl Reader<'_> {
    /// Keeps what reading `line` gave, or the id of the refusal that
    /// refused the line. The one test of whether the reader refused a
    /// line, whoever refused it, for every line it reads (a declaration, a
    /// member, a field, a route row, an attribute line, a line of an
    /// action, a view, an `on` line, a task or a test):
    /// reading its text, or splitting the lines, which refused its
    /// indentation and so its place ([`placed`]), its own or that of a
    /// line beneath it that is part of what was read ([`Beneath`]). A line
    /// so refused is not kept, however it reads, and leaves what a refused
    /// line leaves ([`Broken`]).
    fn item<T: Beneath>(&mut self, line: &Line, read: Read<T>) -> Result<T, &'static str> {
        match read {
            Err(refused) => {
                let id = refused.id;
                // A line on one line of text whose indentation splitting
                // the lines refused was read at a level it was not written
                // at, and its refusal of indentation is at the whole line:
                // a refusal of the whole line there (a member read at the
                // top of the file) is what that refusal already says, and
                // is not given again. It leaves the same mark, as its
                // place is the same.
                let own = line.own();
                if placed(line) || refused.at != own || own.start.line != own.end.line {
                    self.refusals.push(*refused);
                }
                Err(id)
            }
            Ok(value) if !placed(line) || (value.owns_beneath() && !placed_beneath(line)) => Err(SYNTAX_BAD_INDENT.id),
            Ok(value) => Ok(value),
        }
    }

    /// What reading `line` gave, where a refused line leaves nothing but
    /// its refusal ([`Self::item`]).
    fn keep<T: Beneath>(&mut self, line: &Line, read: Read<T>) -> Option<T> {
        self.item(line, read).ok()
    }

    /// Whether reading `line`, kept, refused anything in it: a refusal
    /// since `before`, or a line beneath it that is not where it was
    /// written, whose refusal splitting the lines gave first.
    fn refused_within(&self, line: &Line, before: usize) -> bool {
        self.refusals.len() > before || !placed_beneath(line)
    }

    fn declaration(&mut self, line: &Line) -> Read<Top> {
        // A line that sets what a test file's tests start with is a step of
        // a test, read as one before its text is read into tokens: `size
        // 390x844` reads into none ([`size_step`]).
        if sets_a_test(&line.text) {
            return test_step(line).map(Top::Setting);
        }
        let (mut cursor, inline_needs) = start_decl(line).map_err(|refused| foreign::declaration(line, refused))?;
        let mut word = cursor.first_name().unwrap_or_default().to_string();
        let exported = if word == words::EXPORT {
            cursor.expect_word(words::EXPORT)?;
            word = cursor.first_name().unwrap_or_default().to_string();
            if word.is_empty() {
                return Err(cursor.expected(
                    SYNTAX_EXPECTED,
                    "a declaration or `use` after `export`",
                ));
            }
            true
        } else {
            false
        };
        let span = line.block();
        if exported
            && matches!(
                word.as_str(),
                words::TEST
                    | words::TAKE
                    | words::PREVIEW
                    | words::PERSON
                    | words::ROUTES
                    | words::GOAL
                    | words::FONT
            )
        {
            let message = format!("`{}` cannot be placed on `{word}`", words::EXPORT);
            return Err(Refused::new(SYNTAX_EXPECTED, line.own(), message));
        }
        let declaration = match word.as_str() {
            words::USE => {
                cursor.expect_word(words::USE)?;
                let mut names = Vec::new();
                loop {
                    let name = cursor.name("a name to bring in")?;
                    let alias = if cursor.eat_word(words::AS) {
                        Some(cursor.name("an alias name after `as`")?)
                    } else {
                        None
                    };
                    names.push(UseName { name, alias });
                    if !cursor.eat(words::COMMA) {
                        break;
                    }
                }
                cursor.expect_word(words::FROM)?;
                let from = cursor.text("a quoted path")?;
                if from.text.len() > MAX_PATH_BYTES {
                    let message = format!("a path is at most {MAX_PATH_BYTES} bytes, and this one is {} bytes", from.text.len());
                    return Err(Refused::new(LIMIT_USE_PATH_BYTES, from.span, message));
                }
                cursor.finish()?;
                childless(line, &format!("a `{}`", words::USE))?;
                return Ok(Top::Use(Use { span, exported, names, from, comments: noted(line) }));
            }
            words::COMPONENT => {
                cursor.expect_word(words::COMPONENT)?;
                let name = cursor.name("the component's name")?;
                let at = cursor.wrong();
                let transferable = cursor.eat_word(words::TRANSFERABLE).then_some(at);
                cursor.finish()?;
                let mut members = Vec::new();
                let mut refused = Vec::new();
                // A component among the members, written a level too deep,
                // whose own members are the lines after it at its level:
                // they go with it, and are refused with it. Each is read
                // for what the reader refuses in it, and may be this
                // component's too, so what it declares is broken here.
                let mut deeper: Option<usize> = None;
                // Any other declaration of the top written a level too
                // deep among the members (`theme` after the last), as the
                // reader judges it (`declaration.in_component`: a word that
                // never starts a member, so a malformed `enum` or `derive`
                // is a member's line). Its own lines are the refused lines
                // after it at its level, up to the first read as a member
                // or starting a declaration ([`declares`]): what it may
                // declare is broken at the top of the file, as for one
                // among a shape's fields ([`Reader::fields`]). Each of its
                // lines is this component's refused line too, as it was.
                let mut held: Option<(usize, &'static str)> = None;
                for (index, child) in line.children.iter().enumerate() {
                    let read = self.member(child);
                    let item = self.item(child, read);
                    if let Some(top) = deeper.and_then(|top| self.tops.get_mut(top)) {
                        top.span.end = child.block().end;
                        self.lost.clear();
                        refused.push(broken(child, ""));
                        continue;
                    }
                    if let Some((start, id)) = held.filter(|_| item.is_ok() || starts_component(&child.text) || declares(&child.text)) {
                        self.tops.extend(deeper_top(&line.children, start, index, id));
                        held = None;
                    }
                    match item {
                        Ok(member) => members.push(member),
                        Err(id) if starts_component(&child.text) => {
                            deeper = Some(self.tops.len());
                            self.tops.push(broken(child, id));
                        }
                        Err(id) => {
                            if id == DECLARATION_IN_COMPONENT.id {
                                held = Some((index, id));
                            }
                            refused.push(broken(child, id));
                        }
                    }
                    refused.append(&mut self.lost);
                }
                if let Some((start, id)) = held {
                    self.tops.extend(deeper_top(&line.children, start, line.children.len(), id));
                }
                Declaration::Component(Component { span, name, transferable, members, comments: noted(line), broken: refused })
            }
            words::SHAPE => {
                cursor.expect_word(words::SHAPE)?;
                let name = cursor.name("the shape's name")?;
                let rules = cursor.rules()?;
                Declaration::Shape(Shape { span, name, rules, fields: self.fields(&line.children, true, true), comments: noted(line) })
            }
            words::TYPE => {
                cursor.expect_word(words::TYPE)?;
                let name = cursor.name("the type's name")?;
                cursor.expect(words::EQUALS)?;
                let is = cursor.a_type()?;
                cursor.finish()?;
                childless(line, &format!("a `{}`", words::TYPE))?;
                Declaration::TypeAlias(TypeAlias { span, name, is, comments: noted(line) })
            }
            words::ENUM => Declaration::Enum(self.enum_decl(cursor, line)?),
            words::FN => Declaration::Function(function(cursor, line)?),
            words::OPERATION => Declaration::Operation(self.operation(cursor, line, inline_needs)?),
            words::DERIVE => Declaration::Derive(derive(cursor, line).map_err(|refused| persist_refused(line, refused, PERSIST_DERIVE))?),
            words::STYLE => Declaration::Style(self.style(cursor, line)?),
            words::THEME => Declaration::Theme(self.theme(cursor, line)?),
            words::FONT => Declaration::Font(self.font(cursor, line)?),
            words::KEYFRAMES => Declaration::Keyframes(self.keyframes(cursor, line)?),
            words::HAPTIC => Declaration::Haptic(self.haptic(cursor, line)?),
            words::TAG if cursor.name_follows() => Declaration::Tag(self.tag(cursor, line, inline_needs)?),
            words::EVENT => Declaration::Event(event(cursor, line)?),
            words::TEST => return Ok(Top::Test(self.test(cursor, line)?)),
            words::TAKE => return Ok(Top::Take(self.take(cursor, line)?)),
            words::PREVIEW => return Ok(Top::Preview(self.preview(cursor, line)?)),
            words::PERSON => return Ok(Top::Person(self.person(cursor, line)?)),
            words::ROUTES if table_named(line) => {
                let table = self.table(cursor, line);
                // A row refused leaves what it may declare at the top of
                // the file.
                self.tops.append(&mut self.lost);
                return Ok(Top::Table(table?));
            }
            words::ROUTES => return Err(routes_unnamed(line)),
            words::GOAL => return Ok(Top::Goal(goal_line(cursor, line)?)),
            words::RESOURCE if asks(&cursor) => {
                let message = format!(
                    "a `{}` that asks a source is declared in the root component, which asks it and holds its answer, not at the top of a file",
                    words::RESOURCE
                );
                return Err(Refused::new(DECLARATION_OUTSIDE_COMPONENT, line.own(), message));
            }
            _ => match self.library(&word, cursor, line, inline_needs)? {
                Some(declaration) => declaration,
                None => {
                    let refused = if MEMBERS.contains(&word.as_str()) {
                        let message = format!("expected a declaration at the top of a file; `{word}` belongs inside a component");
                        Refused::new(DECLARATION_OUTSIDE_COMPONENT, line.own(), message)
                    } else {
                        let message = format!("expected a declaration: {}, and in a test file `{}`", words::either(&top_offered()), words::TEST);
                        let general = Refused::new(SYNTAX_UNKNOWN_DECLARATION, line.own(), message);
                        foreign::declaration(line, general)
                    };
                    return Err(refused);
                }
            },
        };
        Ok(if exported { Top::Exported(declaration) } else { Top::Declared(declaration) })
    }

    /// Top-level `enum Name` declaration with 1+ indented variant lines
    /// (`closed`, `creating(draft: string)`). Inline `enum Name a b` and
    /// Swift-style `case a` child lines are refused with `enum.declaration`.
    fn enum_decl(&mut self, mut cursor: Cursor, line: &Line) -> Read<EnumDecl> {
        let swift_cases = line.children.iter().any(|child| {
            start(child).is_ok_and(|c| c.is_word(words::CASE) && c.name_follows())
        });
        if cursor.has_third() || swift_cases {
            return Err(enum_declared(cursor, line));
        }
        cursor.expect_word(words::ENUM)?;
        let name = cursor.name("the enum's name")?;
        cursor.finish()?;
        if line.children.is_empty() {
            return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, "at least one case indented beneath the `enum`"));
        }
        let mut variants = Vec::new();
        for child in &line.children {
            let read = self.enum_variant(child);
            if let Some(variant) = self.keep(child, read) {
                variants.push(variant);
            }
        }
        Ok(EnumDecl { span: line.block(), name, variants, comments: noted(line) })
    }

    fn enum_variant(&mut self, line: &Line) -> Read<EnumVariant> {
        let mut cursor = start(line)?;
        let name = cursor.name("a case's name")?;
        let mut fields = Vec::new();
        if cursor.eat(words::OPEN) {
            if cursor.is_mark(words::CLOSE) {
                return Err(Refused::new(
                    SYNTAX_EXPECTED,
                    cursor.wrong(),
                    format!("a case with no fields is written without `()`: write `{}`", name.text),
                ));
            }
            while cursor.another(words::CLOSE, fields.is_empty())? {
                let field_start = cursor.here();
                let fname = cursor.name("the field's name")?;
                cursor.expect(words::COLON)?;
                let fty = cursor.a_type()?;
                fields.push(VariantField { span: cursor.since(field_start), name: fname, is: fty });
            }
        }
        cursor.finish()?;
        childless(line, "a case of an `enum`")?;
        Ok(EnumVariant { span: line.block(), name, fields, comments: noted(line) })
    }

    /// `resource`, `send` and `source`, at the top of a file or in a
    /// component, where the checker refuses them. `None` when the line is
    /// none of these.
    fn library(&mut self, word: &str, mut cursor: Cursor, line: &Line, inline_needs: NeedsClause) -> Read<Option<Declaration>> {
        let span = line.block();
        Ok(Some(match word {
            words::RESOURCE => Declaration::Resource(handed_in(cursor, line, inline_needs).map_err(|refused| persist_refused(line, refused, PERSIST_RESOURCE))?),
            words::SEND | words::SOURCE => {
                let source = word == words::SOURCE;
                cursor.expect_word(words::sent_word(source))?;
                let place = if cursor.name_follows() && words::SIDES.iter().any(|(side, _)| cursor.is_word(side)) {
                    Some(cursor.side()?)
                } else {
                    None
                };
                let name = cursor.name(if source { "the source's name" } else { "the send's name" })?;
                let parameters = cursor.parameters((&line.text, line.start))?;
                let answer = if cursor.eat(words::COLON) { Some(cursor.a_type()?) } else { None };
                let mut needs = inline_needs;
                cursor.finish()?;
                let mut body_lines = line.children.as_slice();
                if let Some((first_child, rest)) = body_lines.split_first()
                    && is_indented_needs_line(first_child)
                {
                    if !needs.is_empty() {
                        return Err(Refused::new(
                            SYNTAX_TWICE,
                            first_child.own(),
                            format!("`{}` is written twice: put it either on the header line or indented beneath it", words::NEEDS),
                        ));
                    }
                    needs = read_indented_needs(first_child)?;
                    body_lines = rest;
                }
                // Steps may be written beneath any send, and beneath a
                // source; the checker says where they are taken.
                let body = if body_lines.is_empty() { None } else { Some(self.send_body(line, body_lines, answer.is_some())) };
                Declaration::Send(Send { span, source, place, name, parameters, answer, body, needs, comments: noted(line) })
            }
            _ => return Ok(None),
        }))
    }

    /// The lines beneath a send: its steps, read as an action's lines are,
    /// and, when it has an answer type, its last line as the answer,
    /// unless that line is a step of its own.
    fn send_body(&mut self, line: &Line, children: &[Line], answers: bool) -> SendBody {
        let first = children.first().map_or(line.own(), Line::block);
        let last_block = children.last().map_or(line.own(), Line::block);
        let span = Span::new(first.start, last_block.end);
        let (lines, last) = match children.split_last() {
            Some((last, before)) if answers && answer_line(last) => (before, Some(last)),
            _ => (children, None),
        };
        self.in_steps = true;
        let steps = self.steps(lines);
        self.in_steps = false;
        let answer = last.and_then(|last| {
            let read = whole_value(last).map(|(value, _)| Answer(value));
            self.keep(last, read).map(|Answer(value)| value)
        });
        SendBody { span, steps, answer }
    }

    /// `export operation name(params...): ReturnType [needs ...]` and its bounded steps.
    fn operation(&mut self, mut cursor: Cursor, line: &Line, inline_needs: NeedsClause) -> Read<Operation> {
        cursor.expect_word(words::OPERATION)?;
        let name = cursor.name("the operation's name")?;
        let parameters = cursor.parameters((&line.text, line.start))?;
        cursor.expect(words::COLON)?;
        let returns = cursor.a_type()?;
        let mut needs = inline_needs;
        cursor.finish()?;
        if line.children.is_empty() {
            return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, "the operation's steps indented beneath it"));
        }
        let mut step_lines = line.children.as_slice();
        if let Some((first_child, rest)) = step_lines.split_first()
            && is_indented_needs_line(first_child)
        {
            if !needs.is_empty() {
                return Err(Refused::new(
                    SYNTAX_TWICE,
                    first_child.own(),
                    format!("`{}` is written twice: put it either on the header line or indented beneath it", words::NEEDS),
                ));
            }
            needs = read_indented_needs(first_child)?;
            step_lines = rest;
        }
        if step_lines.is_empty() {
            return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, "the operation's steps indented beneath it"));
        }
        let steps = self.operation_steps(step_lines);
        Ok(Operation { span: line.block(), name, parameters, returns, needs, steps, comments: noted(line) })
    }

    fn operation_steps(&mut self, lines: &[Line]) -> Vec<OperationStep> {
        let mut steps = Vec::new();
        let mut before: Option<bool> = None;
        let mut chain = 0usize;
        let mut follows: &[&str] = &[];
        for line in lines {
            if foreign::follows_on(line, follows) {
                continue;
            }
            let starts = first_word(line);
            if starts.as_deref() == Some(words::ELSE) {
                let read = self.otherwise(line, before, chain);
                let (next, found) = self.keep_step(line, read);
                follows = next;
                let open = open_operation_steps(&mut steps, chain);
                match (found, open) {
                    (Some(Otherwise::Block(span)), Some(open)) => {
                        let nested = self.beneath(chain, |reader| reader.operation_steps(&line.children));
                        *open = Some(OperationSteps { span, steps: nested, comments: noted(line) });
                        before = None;
                    }
                    (Some(Otherwise::If(span, head)), Some(open)) => {
                        let then = self.beneath(chain.saturating_add(1), |reader| reader.operation_steps(&line.children));
                        let step = match head {
                            IfHead::Cond(condition) => OperationStep::If { span: line.block(), condition, then, otherwise: None, comments: noted(line) },
                            IfHead::Case(head) => OperationStep::IfCase { span: line.block(), head, then, otherwise: None, comments: noted(line) },
                        };
                        *open = Some(OperationSteps { span, steps: vec![step], comments: Vec::new() });
                        before = Some(true);
                        chain = chain.saturating_add(1);
                    }
                    (Some(Otherwise::If(..)), None) | (None, _) if else_if(line) => before = Some(false),
                    _ => before = None,
                }
                continue;
            }
            let read = self.operation_step(line).map_err(|refused| foreign::step(line, refused));
            follows = read.as_ref().err().map_or(&[], |refused| foreign::follows(refused.id));
            let step = self.keep(line, read);
            before = (starts.as_deref() == Some(words::IF)).then_some(step.is_some());
            chain = 0;
            steps.extend(step);
        }
        steps
    }

    fn operation_step(&mut self, line: &Line) -> Read<OperationStep> {
        let span = line.block();
        let mut cursor = start(line)?;
        if cursor.is_word(words::LET) && cursor.name_follows() {
            cursor.expect_word(words::LET)?;
            let name = cursor.name("the value's name")?;
            let is = if cursor.eat(words::COLON) { Some(cursor.a_type()?) } else { None };
            cursor.expect(words::EQUALS)?;
            let (value, beneath) = value(cursor, line)?;
            let mut comments = noted(line);
            comments.extend(beneath);
            return Ok(OperationStep::Let { span, name, is, value, comments });
        }
        if conditional_value(line) {
            let (value, beneath) = whole_value(line)?;
            let mut comments = noted(line);
            comments.extend(beneath);
            return Ok(OperationStep::Expr { span, value, comments });
        }
        if cursor.eat_word(words::IF) {
            if cursor.at_if_case() {
                let head = cursor.if_case_head()?;
                if_then(line, &cursor)?;
                cursor.finish()?;
                if line.children.is_empty() {
                    return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, "the steps indented beneath `if case`"));
                }
                return Ok(OperationStep::IfCase {
                    span,
                    head: Box::new(head),
                    then: self.operation_steps(&line.children),
                    otherwise: None,
                    comments: noted(line),
                });
            }
            let condition = cursor.expression()?;
            if_then(line, &cursor)?;
            cursor.finish()?;
            if line.children.is_empty() {
                return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, "the steps indented beneath `if`"));
            }
            return Ok(OperationStep::If {
                span,
                condition,
                then: self.operation_steps(&line.children),
                otherwise: None,
                comments: noted(line),
            });
        }
        if cursor.is_word(words::MATCH) && !cursor.at_assignment() && !cursor.braced_match() {
            return self.operation_match(line, cursor);
        }
        let (value, beneath) = whole_value(line)?;
        let mut comments = noted(line);
        comments.extend(beneath);
        Ok(OperationStep::Expr { span, value, comments })
    }

    fn operation_match(&mut self, line: &Line, mut cursor: Cursor) -> Read<OperationStep> {
        cursor.expect_word(words::MATCH)?;
        let subject = cursor.expression()?;
        cursor.finish()?;
        if line.children.is_empty() {
            let message = format!("expected the cases of a `{}` indented beneath it", words::MATCH);
            return Err(Refused::new(SYNTAX_NOTHING_BENEATH, cursor.last_token(), message));
        }
        let option = option_cases(&line.children);
        let mut cases = Vec::new();
        for child in &line.children {
            let read = self.operation_case(child, option);
            if let Some(case) = self.keep(child, read) {
                cases.push(case);
            }
        }
        Ok(OperationStep::Match { span: line.block(), subject, cases, comments: noted(line) })
    }

    fn operation_case(&mut self, case: &Line, option: bool) -> Read<OperationCase> {
        let CaseHead { start, one } = case_head(case, Chooses::Lines, option)?;
        let steps = match &one {
            Some(one) => {
                if let Some(refused) = not_one_line(one) {
                    return Err(refused);
                }
                vec![self.operation_step(one).map_err(|refused| foreign::step(one, refused))?]
            }
            None => self.operation_steps(&case.children),
        };
        Ok(OperationCase {
            span: case.block(),
            at: start.at,
            word: start.word,
            mark: start.mark,
            one_line: one.is_some(),
            pattern: start.pattern,
            steps,
            comments: noted(case),
        })
    }

    /// `style Name`, or `style Name from Base`, and its lines: attribute
    /// lines, and parts, each `:` and its name on a line of its own with
    /// its attribute lines beneath it.
    fn style(&mut self, mut cursor: Cursor, line: &Line) -> Read<Style> {
        cursor.expect_word(words::STYLE)?;
        let name = cursor.name("the style's name")?;
        let from = if cursor.eat_word(words::FROM) { Some(cursor.name("the style it starts from")?) } else { None };
        cursor.finish()?;
        if line.children.is_empty() {
            return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, "the style's attributes indented beneath it, as `padding=16`"));
        }
        let mut attributes = Vec::new();
        let mut parts: Vec<StylePart> = Vec::new();
        let mut comments = noted(line);
        for child in &line.children {
            also(&mut comments, child);
            if start(child).is_ok_and(|cursor| cursor.is_mark(words::COLON)) {
                let read = self.style_part(child, &parts, &mut comments);
                if let Some(part) = self.keep(child, read) {
                    parts.push(part);
                }
            } else {
                attributes.extend(self.attribute_line(child));
            }
        }
        Ok(Style { span: line.block(), name, from, attributes, parts, comments })
    }

    /// `:disabled` in a style, or `::placeholder` in a style or under an
    /// element, and its attribute lines. A part is written once where it
    /// is, and holds at least one attribute.
    fn style_part(&mut self, line: &Line, before: &[StylePart], comments: &mut Vec<Comment>) -> Read<StylePart> {
        let mut cursor = start(line)?;
        let at = cursor.here();
        cursor.expect(words::COLON)?;
        let doubled = cursor.eat(words::COLON);
        let word = cursor.name("the part's name, as `:disabled`")?;
        let name = Name { text: word.text, span: cursor.since(at) };
        cursor.finish()?;
        if before.iter().any(|part| part.name.text == name.text && part.doubled == doubled) { // unmetered: a style's own parts, which the reader bounds
            let mark = if doubled { words::PART_MARK } else { words::COLON };
            let message = format!("this holds one `{mark}{}` part, and this is a second", name.text);
            return Err(Refused::new(SYNTAX_TWICE, name.span, message));
        }
        if line.children.is_empty() {
            return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, "the part's attributes indented beneath it"));
        }
        let mut attributes = Vec::new();
        for child in &line.children {
            also(comments, child);
            attributes.extend(self.attribute_line(child));
        }
        Ok(StylePart { span: line.block(), name, doubled, attributes })
    }

    /// `theme` (or `theme from "<module>"`) and its tokens, one to a line beneath it.
    fn theme(&mut self, mut cursor: Cursor, line: &Line) -> Read<Theme> {
        let at = cursor.here();
        cursor.expect_word(words::THEME)?;
        let word = cursor.since(at);
        let from = if cursor.eat_word(words::FROM) {
            Some(cursor.text("the module whose theme this extends, in quotes, as `\"brand/default\"`")?)
        } else {
            None
        };
        cursor.finish()?;
        if line.children.is_empty() && from.is_none() {
            return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, "the theme's tokens indented beneath it, as `ink = #432D25`"));
        }
        let mut tokens = Vec::new();
        let mut comments = noted(line);
        for child in &line.children {
            also(&mut comments, child);
            let read = theme_token(child);
            match self.item(child, read) {
                Ok(token) => tokens.push(token),
                // A refused token's line declares the name it starts with,
                // so a color that names it is not refused too.
                Err(_) => self.tops.push(broken_token(child)),
            }
        }
        Ok(Theme { span: line.block(), word, from, tokens, comments })
    }

    /// `font "Brand" = "assets/brand.ttf"`, a font of one file, or `font
    /// "Brand"` and its files by weight, one to a line beneath it.
    fn font(&mut self, mut cursor: Cursor, line: &Line) -> Read<Font> {
        let at = cursor.here();
        cursor.expect_word(words::FONT)?;
        let word = cursor.since(at);
        let name = cursor.quoted_name("the font's name in quotes, as `\"Brand\"`")?;
        let mut comments = noted(line);
        if cursor.eat(words::EQUALS) {
            let path = cursor.text("the file's path in quotes, as `\"assets/brand.ttf\"`")?;
            cursor.finish()?;
            childless(line, "a font of one file")?;
            let face = FontFace { span: path.span, weights: None, italic: false, path };
            return Ok(Font { span: line.block(), word, name, faces: vec![face], broken: false, comments });
        }
        cursor.finish()?;
        if line.children.is_empty() {
            return Err(cursor.expected(
                SYNTAX_NOTHING_BENEATH,
                "`=` and the font's file, as `font \"Brand\" = \"assets/brand.ttf\"`, or its files by weight indented beneath it, as `400 = \"assets/brand.ttf\"`",
            ));
        }
        let before = self.refusals.len();
        let mut faces = Vec::new();
        for child in &line.children {
            also(&mut comments, child);
            let read = font_face(child);
            faces.extend(self.keep(child, read));
        }
        let broken = self.refused_within(line, before);
        Ok(Font { span: line.block(), word, name, faces, broken, comments })
    }

    /// `keyframes name`, the attributes on its line, and beneath it its
    /// frames, one to a line ([`Self::frame`]), or its headings
    /// ([`Self::heading`]): a line that starts with quoted text is a
    /// heading, any other a frame.
    fn keyframes(&mut self, mut cursor: Cursor, line: &Line) -> Read<Keyframes> {
        let at = cursor.here();
        cursor.expect_word(words::KEYFRAMES)?;
        let word = cursor.since(at);
        let name = cursor.name("the block's name")?;
        let attributes = cursor.attributes()?;
        if line.children.is_empty() {
            return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, "the block's frames indented beneath it, as `50% opacity=0.4`"));
        }
        let before = self.refusals.len();
        let mut frames = Vec::new();
        let mut headings = Vec::new();
        let mut haptics = Vec::new();
        let mut comments = noted(line);
        for child in &line.children {
            also(&mut comments, child);
            let trimmed = past_skipped(&child.text);
            if trimmed.starts_with(words::QUOTE) {
                let read = self.heading(child, &mut comments);
                headings.extend(self.keep(child, read));
            } else if leading_name(trimmed) == words::HAPTIC {
                let read = self.haptic_track(child, &mut comments);
                haptics.extend(self.keep(child, read));
            } else {
                let read = self.frame(child, true);
                frames.extend(self.keep(child, read));
            }
        }
        let broken = self.refused_within(line, before);
        Ok(Keyframes { span: line.block(), word, name, attributes, frames, headings, haptics, broken, comments })
    }

    /// `haptic confirm = "success" [intensity=0.8]` (preset alias) or
    /// `haptic coin_burst` followed by pulse lines (reusable multi-pulse pattern).
    fn haptic(&mut self, mut cursor: Cursor, line: &Line) -> Read<Haptic> {
        let at = cursor.here();
        cursor.expect_word(words::HAPTIC)?;
        let word = cursor.since(at);
        let name = cursor.name("the haptic's name")?;
        let mut comments = noted(line);
        if cursor.eat(words::EQUALS) {
            let preset = cursor.text("a haptic preset in quotes, as `\"success\"`")?;
            let intensity = if cursor.eat_word(words::INTENSITY) {
                cursor.expect(words::EQUALS)?;
                Some(cursor.expression()?)
            } else {
                None
            };
            cursor.finish()?;
            childless(line, "a haptic preset alias")?;
            return Ok(Haptic {
                span: line.block(),
                word,
                name,
                body: HapticBody::Preset { preset, intensity },
                broken: false,
                comments,
            });
        }
        cursor.finish()?;
        if line.children.is_empty() {
            return Err(cursor.expected(
                SYNTAX_NOTHING_BENEATH,
                "`=` and a haptic preset in quotes, as `haptic confirm = \"success\"`, or pulse lines indented beneath it, as `0ms duration=20ms intensity=0.5`",
            ));
        }
        let before = self.refusals.len();
        let mut pulses = Vec::new();
        for child in &line.children {
            also(&mut comments, child);
            let read = self.haptic_pulse(child);
            pulses.extend(self.keep(child, read));
        }
        let broken = self.refused_within(line, before);
        Ok(Haptic {
            span: line.block(),
            word,
            name,
            body: HapticBody::Pattern { pulses },
            broken,
            comments,
        })
    }

    /// Bare `haptic` heading (with pulse lines beneath) or quoted `haptic "<name>"`
    /// reference inside a `keyframes` block.
    fn haptic_track(&mut self, line: &Line, comments: &mut Vec<Comment>) -> Read<HapticTrack> {
        let mut cursor = start(line)?;
        let at = cursor.here();
        cursor.expect_word(words::HAPTIC)?;
        let word = cursor.since(at);
        let reference = if cursor.at_text() {
            Some(cursor.text("the haptic pattern's name in quotes, as `\"coin_burst\"`")?)
        } else {
            None
        };
        let attributes = cursor.attributes()?;
        if reference.is_some() {
            childless(line, "a `haptic` pattern reference")?;
        }
        let mut pulses = Vec::new();
        for child in &line.children {
            also(comments, child);
            let read = self.haptic_pulse(child);
            pulses.extend(self.keep(child, read));
        }
        Ok(HapticTrack { span: line.block(), word, reference, attributes, pulses })
    }

    /// One pulse line under `keyframes` -> `haptic`, e.g. `450ms duration=30ms intensity=0.9`.
    fn haptic_pulse(&mut self, line: &Line) -> Read<Frame> {
        let text = line.text.split('\n').next().unwrap_or_default();
        let written = text.split(char::is_whitespace).next().unwrap_or_default();
        let head = along(line.start, count(written));
        let Some(at) = frame_at(written) else {
            return Err(foreign::frame_head(line, Refused::new(KEYFRAMES_FRAME, head, frame_head_refused(written))));
        };
        let after = text.get(written.len()..).unwrap_or_default();
        let spaces = after.chars().take_while(|c| c.is_whitespace()).count();
        let rest_at = Pos::new(line.start.line, line.start.column.saturating_add(count(written)).saturating_add(u32::try_from(spaces).unwrap_or(u32::MAX)));
        let mut attributes = match rest_of(line, rest_at) {
            Some(rest) if !rest.text.trim().is_empty() => start(&rest)?.attributes()?,
            _ => Vec::new(),
        };
        for child in &line.children {
            attributes.extend(self.attribute_line(child));
        }
        Ok(Frame { span: line.block(), at, head, attributes })
    }

    /// A heading of a `keyframes` block: the quoted `id` of an element,
    /// the attributes after it on its line (`from=` and `to=`, which the
    /// checker reads), and that element's frames beneath it
    /// ([`Self::frame`]): at least one, unless its line has an attribute,
    /// which says something of the element without a frame.
    fn heading(&mut self, line: &Line, comments: &mut Vec<Comment>) -> Read<Heading> {
        let (name, attributes, cursor) = heading_head(line)?;
        if line.children.is_empty() && attributes.is_empty() {
            let what = format!("the frames of `\"{}\"` indented beneath it, as `0ms opacity=0`", name.text);
            return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, &what));
        }
        let mut frames = Vec::new();
        for child in &line.children {
            also(comments, child);
            let read = self.frame(child, false);
            frames.extend(self.keep(child, read));
        }
        Ok(Heading { span: line.block(), name, attributes, frames })
    }

    /// `tag name`, the attributes after it on its line, and the
    /// attributes the tag takes beneath it, one field a line, each with
    /// what follows its type kept as a shape's field's rules
    /// (`property="offset"`). The checker says who may write one
    /// (`tag.place`) and what each says.
    fn tag(&mut self, mut cursor: Cursor, line: &Line, inline_needs: NeedsClause) -> Read<Tag> {
        let at = cursor.here();
        cursor.expect_word(words::TAG)?;
        let word = cursor.since(at);
        let name = cursor.name("the tag's name")?;
        let attributes = cursor.tag_attributes()?;
        let mut needs = inline_needs;
        cursor.finish()?;
        let mut field_lines = Vec::new();
        let mut events = Vec::new();
        for child in &line.children {
            if !written_as_field(child) && first_word(child).as_deref() == Some(words::NEEDS) {
                let read = (|| -> Read<NeedsClause> {
                    if !needs.is_empty() {
                        return Err(Refused::new(
                            SYNTAX_TWICE,
                            child.own(),
                            format!("`{}` is written twice on this tag", words::NEEDS),
                        ));
                    }
                    read_indented_needs(child)
                })();
                match self.item(child, read) {
                    Ok(clause) => needs = clause,
                    Err(_) => self.lost.push(broken_first(child, true)),
                }
            } else if !written_as_field(child) && first_word(child).as_deref() == Some(words::EVENT) {
                let read = (|| -> Read<TagEvent> {
                    let mut c = start(child)?;
                    c.expect_word(words::EVENT)?;
                    let ev_name = c.name("the event's name")?;
                    let parameters = c.parameters((&child.text, child.start))?;
                    c.finish()?;
                    childless(child, "a tag event")?;
                    Ok(TagEvent {
                        span: child.own(),
                        name: ev_name,
                        parameters,
                        comments: noted(child),
                    })
                })();
                match self.item(child, read) {
                    Ok(ev) => events.push(ev),
                    Err(_) => self.lost.push(broken_first(child, true)),
                }
            } else {
                field_lines.push(child.clone());
            }
        }
        let fields = self.fields(&field_lines, true, false);
        Ok(Tag { span: line.block(), word, name, attributes, fields, events, needs, comments: noted(line) })
    }

    /// A frame of a `keyframes` block: its head, `from`, `to`, a percent
    /// or a time, read from its text, as a time such as `1.2s` is no token
    /// of the language; then the attributes after it on its line, and the
    /// attribute lines beneath it. A frame keys at least one value. `top`:
    /// the frame is the block's own, not one under a heading.
    fn frame(&mut self, line: &Line, top: bool) -> Read<Frame> {
        let text = line.text.split('\n').next().unwrap_or_default();
        let written = text.split(char::is_whitespace).next().unwrap_or_default();
        let head = along(line.start, count(written));
        let Some(at) = frame_at(written) else {
            // A word alone on its line, with lines beneath it, among the
            // block's own lines is a heading written bare: it is quoted
            // text there. Anywhere else quoting it would be refused too.
            if top && !line.children.is_empty() && !written.is_empty() && leading_name(written) == written && text.trim() == written {
                let quoted = format!("{}{written}{}", words::QUOTE, words::QUOTE);
                let message = format!("`{written}` is written bare, and a heading is the `id` of an element in quotes: `{quoted}`");
                let mut refused = Refused::new(VALUE_UNQUOTED, head, message);
                refused.write = Some(Edit { at: head, text: quoted });
                return Err(refused);
            }
            return Err(foreign::frame_head(line, Refused::new(KEYFRAMES_FRAME, head, frame_head_refused(written))));
        };
        let after = text.get(written.len()..).unwrap_or_default();
        let spaces = after.chars().take_while(|c| c.is_whitespace()).count();
        let rest_at = Pos::new(line.start.line, line.start.column.saturating_add(count(written)).saturating_add(u32::try_from(spaces).unwrap_or(u32::MAX)));
        let mut attributes = match rest_of(line, rest_at) {
            Some(rest) if !rest.text.trim().is_empty() => start(&rest)?.attributes()?,
            _ => Vec::new(),
        };
        for child in &line.children {
            attributes.extend(self.attribute_line(child));
        }
        if attributes.is_empty() && line.children.is_empty() {
            let message = format!("this frame keys nothing: write each property it keys after `{written}`, as `{written} opacity=0.4`");
            return Err(Refused::new(KEYFRAMES_FRAME, head, message));
        }
        Ok(Frame { span: line.block(), at, head, attributes })
    }

    /// `animator` and beneath it its triggers (`trigger name`) and layers
    /// (`layer name`).
    fn animator(&mut self, mut cursor: Cursor, line: &Line) -> Read<Animator> {
        let at = cursor.here();
        cursor.expect_word(words::ANIMATOR)?;
        let word = cursor.since(at);
        cursor.finish()?;
        if line.children.is_empty() {
            let what = format!("its layers indented beneath it, as `{} body`", words::LAYER);
            return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, &what));
        }
        let before = self.refusals.len();
        let mut triggers = Vec::new();
        let mut layers = Vec::new();
        let mut comments = noted(line);
        for child in &line.children {
            also(&mut comments, child);
            let first = start(child).ok().and_then(|c| c.first_name().map(str::to_owned));
            if first.as_deref() == Some(words::TRIGGER) {
                let read = trigger_line(child);
                triggers.extend(self.keep(child, read));
            } else {
                let read = self.layer(child, &mut comments);
                layers.extend(self.keep(child, read));
            }
        }
        let broken = self.refused_within(line, before);
        Ok(Animator { span: line.block(), word, triggers, layers, broken, comments })
    }

    /// `layer name [mix=...] [additive=...]` in an `animator`, and its lines
    /// beneath it ([`Self::animator_line`]), at least one.
    fn layer(&mut self, line: &Line, comments: &mut Vec<Comment>) -> Read<Layer> {
        let mut cursor = start(line)?;
        if cursor.first_name() != Some(words::LAYER) {
            let message = format!(
                "a line of an `{}` is a layer (`{} body`) or a trigger (`{} go`)",
                words::ANIMATOR,
                words::LAYER,
                words::TRIGGER
            );
            return Err(Refused::new(ANIMATOR_LINE, line.own(), message));
        }
        cursor.expect_word(words::LAYER)?;
        let name = cursor.name("the layer's name")?;
        let attributes = cursor.attributes()?;
        cursor.finish()?;
        if line.children.is_empty() {
            let what = format!("its lines indented beneath it: `{}`, `{}` and each `{} name`", words::ENTRY, words::ANY, words::STATE);
            return Err(cursor.expected(SYNTAX_NOTHING_BENEATH, &what));
        }
        let mut lines = Vec::new();
        for child in &line.children {
            also(comments, child);
            let read = self.animator_line(child, comments);
            lines.extend(self.keep(child, read));
        }
        Ok(Layer { span: line.block(), name, attributes, lines })
    }

    /// A line of a layer: `entry`, `any`, `state name`, `blend name`, or `mix name`
    /// with its settings, optional blend/mix entries, and `to` moves beneath it.
    fn animator_line(&mut self, line: &Line, comments: &mut Vec<Comment>) -> Read<AnimatorLine> {
        let mut cursor = start(line)?;
        let at = cursor.here();
        let first = cursor.first_name().unwrap_or_default().to_string();
        let kind = match first.as_str() {
            words::ENTRY | words::ANY | words::STATE | words::BLEND | words::MIX => {
                cursor.expect_word(&first)?;
                match first.as_str() {
                    words::ENTRY => AnimatorLineKind::Entry,
                    words::ANY => AnimatorLineKind::Any,
                    words::STATE => AnimatorLineKind::State(cursor.name("the state's name")?),
                    words::BLEND => AnimatorLineKind::Blend(cursor.name("the blend state's name")?),
                    _ => AnimatorLineKind::Mix(cursor.name("the mix state's name")?),
                }
            }
            _ => {
                let message = format!(
                    "a line of a `{}` is `{}`, `{}`, `{} name`, `{} name`, or `{} name`",
                    words::LAYER,
                    words::ENTRY,
                    words::ANY,
                    words::STATE,
                    words::BLEND,
                    words::MIX
                );
                return Err(Refused::new(ANIMATOR_LINE, line.own(), message));
            }
        };
        let word = along(at, count(&first));
        let attributes = cursor.attributes()?;
        cursor.finish()?;
        let mut entries = Vec::new();
        let mut moves = Vec::new();
        let is_blend = matches!(kind, AnimatorLineKind::Blend(_));
        let is_mix = matches!(kind, AnimatorLineKind::Mix(_));
        for child in &line.children {
            also(comments, child);
            let is_move = start(child).ok().is_some_and(|c| c.first_name() == Some(words::MOVE_TO));
            if is_move || (!is_blend && !is_mix) {
                let read = move_line(child);
                moves.extend(self.keep(child, read));
            } else if is_blend {
                let read = blend_entry_line(child);
                entries.extend(self.keep(child, read));
            } else {
                let read = mix_entry_line(child);
                entries.extend(self.keep(child, read));
            }
        }
        Ok(AnimatorLine { span: line.block(), word, kind, attributes, entries, moves })
    }

    fn member(&mut self, line: &Line) -> Read<Member> {
        let (mut cursor, inline_needs) = start_decl(line).map_err(|refused| foreign::declaration(line, refused))?;
        let word = cursor.first_name().unwrap_or_default().to_string();
        let span = line.block();
        let member = match word.as_str() {
            words::PROPS => {
                cursor.expect_word(words::PROPS)?;
                cursor.finish()?;
                Member::Props { span, fields: self.fields(&line.children, false, true), comments: noted(line) }
            }
            words::STATE => Member::State(state(cursor, line).map_err(|refused| persist_refused(line, refused, PERSIST_PLACE))?),
            words::DERIVE => Member::Derive(derive(cursor, line).map_err(|refused| persist_refused(line, refused, PERSIST_DERIVE))?),
            words::MUTATION => {
                cursor.expect_word(words::MUTATION)?;
                let name = cursor.name("the mutation's name")?;
                cursor.expect(words::COLON)?;
                let is = cursor.a_type()?;
                let mut retry = if cursor.is_word(words::RETRY) { Some(retry_clause(&mut cursor)?) } else { None };
                let at = cursor.here();
                let mode = if cursor.eat_word(words::LATEST) {
                    Some(ModeAt { mode: Mode::Latest, span: cursor.since(at) })
                } else if cursor.eat_word(words::QUEUE) {
                    Some(ModeAt { mode: Mode::Queue, span: cursor.since(at) })
                } else if cursor.eat_word(words::PARALLEL) {
                    Some(ModeAt { mode: Mode::Parallel, span: cursor.since(at) })
                } else {
                    None
                };
                if retry.is_none() && cursor.is_word(words::RETRY) {
                    retry = Some(retry_clause(&mut cursor)?);
                }
                let mut refreshes = Vec::new();
                if cursor.eat_word(words::REFRESHES) {
                    refreshes.push(cursor.name("a resource of the root to ask again")?);
                    while cursor.eat(words::COMMA) {
                        refreshes.push(cursor.name("a resource of the root to ask again")?);
                    }
                }
                if retry.is_none() && cursor.is_word(words::RETRY) {
                    retry = Some(retry_clause(&mut cursor)?);
                }
                let at = cursor.here();
                let then = if cursor.eat_word(words::THEN) {
                    let action = cursor.name("the action that runs when an answer lands")?;
                    Some(ThenAt { span: cursor.since(at), action })
                } else {
                    None
                };
                if retry.is_none() && cursor.is_word(words::RETRY) {
                    retry = Some(retry_clause(&mut cursor)?);
                }
                let at = cursor.here();
                let else_action = if cursor.eat_word(words::ELSE) {
                    let action = cursor.name("the action that runs when a send fails")?;
                    Some(ThenAt { span: cursor.since(at), action })
                } else {
                    None
                };
                if retry.is_none() && cursor.is_word(words::RETRY) {
                    retry = Some(retry_clause(&mut cursor)?);
                }
                cursor.finish()?;
                childless(line, &format!("a `{}`", words::MUTATION))?;
                Member::Mutation(Mutation { span, name, is, mode, refreshes, then, else_action, retry, comments: noted(line) })
            }
            words::ACTION => {
                cursor.expect_word(words::ACTION)?;
                let name = cursor.name("the action's name")?;
                let (receives, untyped) = if cursor.is_mark(words::OPEN) { cursor.receives()? } else { (Vec::new(), Vec::new()) };
                let mut needs = if cursor.is_word(words::NEEDS) {
                    read_inline_needs(&mut cursor, line, words::NEEDS, &[])?
                } else {
                    NeedsClause::default()
                };
                cursor.finish()?;
                let mut step_lines = line.children.as_slice();
                if let Some((first_child, rest)) = step_lines.split_first()
                    && is_indented_needs_line(first_child)
                {
                    if !needs.is_empty() {
                        return Err(Refused::new(
                            SYNTAX_TWICE,
                            first_child.own(),
                            format!("`{}` is written twice: put it either on the header line or indented beneath it", words::NEEDS),
                        ));
                    }
                    needs = read_indented_needs(first_child)?;
                    step_lines = rest;
                }
                Member::Action(Action { span, name, receives, untyped, needs, steps: self.steps(step_lines), comments: noted(line) })
            }
            words::SLOT => {
                cursor.expect_word(words::SLOT)?;
                let name = if cursor.done() { None } else { Some(cursor.name("the slot's name")?) };
                cursor.finish()?;
                childless(line, &format!("a `{}`", words::SLOT))?;
                Member::Slot { span, name, comments: noted(line) }
            }
            words::VIEW => {
                cursor.expect_word(words::VIEW)?;
                cursor.finish()?;
                let beneath: Vec<&Line> = line.children.iter().collect();
                Member::View { span, nodes: self.nodes(&beneath, None), comments: noted(line) }
            }
            words::ANIMATOR => Member::Animator(self.animator(cursor, line)?),
            words::ROUTES if table_named(line) => Member::Table(self.table(cursor, line)?),
            words::ROUTES => return Err(routes_unnamed(line)),
            words::GOAL => Member::Goal(goal_line(cursor, line)?),
            words::RESOURCE if asks(&cursor) => Member::Asked(asked(cursor, line).map_err(|refused| persist_refused(line, refused, PERSIST_RESOURCE))?),
            words::ON => Member::Hearing(self.hearing(cursor, line)?),
            words::TASK => Member::Task(self.task(cursor, line)?),
            words::TEST => Member::Test(self.test(cursor, line)?),
            words::TAKE => {
                let message = format!("a `{}` is written at the top of a file, not inside a component", words::TAKE);
                return Err(Refused::new(TAKE_PLACE, line.own(), message));
            }
            words::PREVIEW => {
                let message = format!("a `{}` is written at the top of a file, not inside a component", words::PREVIEW);
                return Err(Refused::new(PREVIEW_PLACE, line.own(), message));
            }
            words::PERSON => {
                let message = format!("a `{}` is written at the top of the root file, not inside a component", words::PERSON);
                return Err(Refused::new(PERSON_PLACE, line.own(), message));
            }
            _ => match self.library(&word, cursor, line, inline_needs)? {
                Some(Declaration::Resource(resource)) => Member::Resource(resource),
                Some(Declaration::Send(send)) => Member::Send(send),
                _ => {
                    let refused = if TOP.contains(&word.as_str()) {
                        let message = format!("expected a declaration inside a component; `{word}` belongs at the top of a file");
                        Refused::new(DECLARATION_IN_COMPONENT, line.own(), message)
                    } else if word == words::LET {
                        let message = format!(
                            "`{}` names a value on a line of an action; a component's own value is a `{}` an action changes, or a `{}` worked out from others",
                            words::LET,
                            words::STATE,
                            words::DERIVE
                        );
                        Refused::new(SYNTAX_UNKNOWN_DECLARATION, line.own(), message)
                    } else {
                        let message = format!("expected a declaration inside a component: {}", words::either(&members_offered()));
                        foreign::declaration(line, Refused::new(SYNTAX_UNKNOWN_DECLARATION, line.own(), message))
                    };
                    return Err(refused);
                }
            },
        };
        Ok(member)
    }

    /// `name: type` lines, of a shape or of `props`.
    ///
    /// A refused line among them that starts a declaration of the top of
    /// the file (`theme` under a shape), and is not written as a field
    /// (`source: string ===` is a malformed field, whatever its name), may
    /// be one written a level too deep. Its own lines are the lines after
    /// it at its level, up to the first written as a field or starting a
    /// declaration ([`declares`]): what it may declare is broken at the top
    /// of the file, read with those lines as its block ([`deeper_top`]), as
    /// a component or another declaration of the top written a level too
    /// deep among a component's members is ([`Reader::declaration`]). Each
    /// line is still read as a field, for what the reader refuses in it,
    /// and a line that reads as one is the shape's field, as written. A
    /// shape's field (`rules`) reads its rules after its type
    /// ([`Cursor::rules`]); a prop's line ends at its type.
    fn fields(&mut self, lines: &[Line], rules: bool, defaults: bool) -> Vec<Field> {
        let mut fields = Vec::new();
        let mut held: Option<(usize, &'static str)> = None;
        for (index, line) in lines.iter().enumerate() {
            let read = (|| -> Read<Field> {
                if !written_as_field(line) && first_word(line).as_deref() == Some(words::TAKE) {
                    let message = format!("a `{}` is written at the top of a file, not inside a field list", words::TAKE);
                    return Err(Refused::new(TAKE_PLACE, line.own(), message));
                }
                if !written_as_field(line) && first_word(line).as_deref() == Some(words::PREVIEW) {
                    let message = format!("a `{}` is written at the top of a file, not inside a field list", words::PREVIEW);
                    return Err(Refused::new(PREVIEW_PLACE, line.own(), message));
                }
                if !written_as_field(line) && first_word(line).as_deref() == Some(words::PERSON) {
                    let message = format!("a `{}` is written at the top of the root file, not inside a field list", words::PERSON);
                    return Err(Refused::new(PERSON_PLACE, line.own(), message));
                }
                let mut cursor = start(line)?;
                let field = cursor.field()?;
                let default = if defaults && cursor.eat(words::EQUALS) { Some(cursor.expression()?) } else { None };
                let written = if rules { cursor.rules()? } else { Vec::new() };
                cursor.finish()?;
                childless(line, "a field")?;
                let span = Span::new(field.span.start, cursor.here());
                Ok(Field { span, default, rules: written, comments: noted(line), ..field })
            })();
            let as_field = written_as_field(line);
            if let Some((start, id)) = held.filter(|_| as_field || declares(&line.text)) {
                self.tops.extend(deeper_top(lines, start, index, id));
                held = None;
            }
            match self.item(line, read) {
                Ok(field) => fields.push(field),
                Err(id) => {
                    if !as_field && first_word(line).as_deref().is_some_and(starts_top) {
                        held = Some((index, id));
                    }
                    self.lost.push(broken_first(line, true));
                }
            }
        }
        if let Some((start, id)) = held {
            self.tops.extend(deeper_top(lines, start, lines.len(), id));
        }
        fields
    }

    /// `routes nav` and its rows, each `name "/path"`. A row written
    /// beneath another is read as a row too, nested under that one: it
    /// keeps the position of the row above it ([`TableRow::parent`]).
    fn table(&mut self, mut cursor: Cursor, line: &Line) -> Read<RouteTable> {
        cursor.expect_word(words::ROUTES)?;
        let name = cursor.name("the state's name")?;
        cursor.finish()?;
        let mut rows = Vec::new();
        self.table_rows(&line.children, None, &mut rows);
        let start = Expr { span: name.span, kind: ExprKind::List(Vec::new()) };
        let state = State { span: line.own(), name: name.clone(), is: None, value: start, persist: Vec::new(), comments: Vec::new() };
        Ok(RouteTable { span: line.block(), name, rows, state, comments: noted(line) })
    }

    /// The rows of `lines`, each nested under `parent`, and beneath each
    /// the rows nested under it. The one place a row's parent is decided:
    /// the row written straight above it, one level out. A row beneath
    /// one the reader refused is nested under none, since that row is not
    /// among the table's; the program is refused there anyway.
    fn table_rows(&mut self, lines: &[Line], parent: Option<usize>, rows: &mut Vec<TableRow>) {
        for row in lines {
            let read = (|| -> Read<TableRow> {
                let mut cursor = start(row)?;
                let name = cursor.name("a route's name")?;
                let path = cursor.text("a quoted path")?;
                let mut surface = RouteSurface::Default;
                let mut surface_at = None;
                if cursor.at_attribute() && cursor.is_word(words::SURFACE) {
                    let attr_start = cursor.here();
                    cursor.expect_word(words::SURFACE)?;
                    cursor.expect(words::EQUALS)?;
                    let value = cursor.text(&format!("`\"{}\"`", words::WEB))?;
                    if value.text != words::WEB {
                        return Err(Refused::new(
                            SYNTAX_EXPECTED,
                            value.span,
                            format!("`{}=` on a route row takes `\"{}\"`", words::SURFACE, words::WEB),
                        ));
                    }
                    surface = RouteSurface::Web;
                    surface_at = Some(cursor.since(attr_start));
                }
                cursor.finish()?;
                Ok(TableRow { span: row.own(), name, path, surface, surface_at, parent, comments: noted(row) })
            })();
            let own = match self.item(row, read) {
                Ok(read) => {
                    let own = rows.len();
                    rows.push(read);
                    Some(own)
                }
                Err(_) => {
                    self.lost.push(broken_first(row, false));
                    None
                }
            };
            self.table_rows(&row.children, own, rows);
        }
    }

    /// One line of `name=value` pairs.
    fn attribute_line(&mut self, line: &Line) -> Vec<Attribute> {
        let read = (|| -> Read<Vec<Attribute>> {
            let attributes = start(line)?.attributes()?;
            childless(line, "an attribute")?;
            Ok(attributes)
        })();
        self.keep(line, read).unwrap_or_default()
    }

    /// The lines of an action. `else` pairs with the `if` straight above.
    /// A line refused as a form from another language is looked up as a
    /// line of an action ([`foreign::step`]), and the lines after it that
    /// belong to the same form (a `try`'s `catch`) are not refused again.
    fn steps(&mut self, lines: &[Line]) -> Vec<Step> {
        let mut steps = Vec::new();
        // Whether the line before was an `if` or an `else if`, and whether
        // it was read.
        let mut before: Option<bool> = None;
        // How many `else if`s follow the `if` the next `else` pairs with.
        let mut chain = 0usize;
        let mut follows: &[&str] = &[];
        for line in lines {
            if foreign::follows_on(line, follows) {
                continue;
            }
            let starts = first_word(line);
            if starts.as_deref() == Some(words::ELSE) {
                let read = self.otherwise(line, before, chain);
                let (next, found) = self.keep_step(line, read);
                follows = next;
                // The block an `else` opens is read only when the `else`
                // is kept, beneath the `if` it was read with, or beneath
                // the last `else if` written after that `if`.
                let open = open_steps(&mut steps, chain);
                match (found, open) {
                    (Some(Otherwise::Block(span)), Some(open)) => {
                        let steps = self.beneath(chain, |reader| reader.steps(&line.children));
                        *open = Some(Steps { span, steps, comments: noted(line) });
                        before = None;
                    }
                    (Some(Otherwise::If(span, head)), Some(open)) => {
                        let then = self.beneath(chain.saturating_add(1), |reader| reader.steps(&line.children));
                        let step = match head {
                            IfHead::Cond(condition) => Step::If { span: line.block(), condition, then, otherwise: None, comments: noted(line) },
                            IfHead::Case(head) => Step::IfCase { span: line.block(), head, then, otherwise: None, comments: noted(line) },
                        };
                        *open = Some(Steps { span, steps: vec![step], comments: Vec::new() });
                        before = Some(true);
                        chain = chain.saturating_add(1);
                    }
                    (Some(Otherwise::If(..)), None) | (None, _) if else_if(line) => before = Some(false),
                    _ => before = None,
                }
                continue;
            }
            let read = self.step(line).map_err(|refused| foreign::step(line, refused));
            follows = read.as_ref().err().map_or(&[], |refused| foreign::follows(refused.id));
            let step = self.keep(line, read);
            before = (starts.as_deref() == Some(words::IF)).then_some(step.is_some());
            chain = 0;
            steps.extend(step);
        }
        steps
    }

    /// Keeps what reading an `else` line gave, a refusal looked up as a
    /// line of an action, and gives the first words of the lines after it
    /// that go with it, and what the line opens: `None` when the line was
    /// refused, or its `if` was.
    fn keep_step<T>(&mut self, line: &Line, read: Read<Option<Otherwise<T>>>) -> (&'static [&'static str], Option<Otherwise<T>>) {
        let read = read.map_err(|refused| foreign::step(line, refused));
        let follows = read.as_ref().err().map_or(&[][..], |refused| foreign::follows(refused.id));
        (follows, self.keep(line, read).flatten())
    }

    /// Reads the block beneath an `else` line after `chain` `else if`s,
    /// which sits that many levels deeper in the tree than its lines.
    fn beneath<T>(&mut self, chain: usize, read: impl FnOnce(&mut Self) -> T) -> T {
        let around = self.else_ifs;
        self.else_ifs = around.saturating_add(chain);
        let read = read(self);
        self.else_ifs = around;
        read
    }

    /// Reads an `else` line, or an `else if` line and its condition, and
    /// says whether its `if` was read: `None` when that `if` was refused,
    /// so this goes with it. An `else if` after `chain` others, beneath as
    /// many as [`MAX_ELSE_IFS`] allows in all, is refused, and the lines
    /// of the chain after it go with it.
    fn otherwise(&mut self, line: &Line, before: Option<bool>, chain: usize) -> Read<Option<Otherwise<IfHead>>> {
        let mut cursor = start(line)?;
        cursor.expect_word(words::ELSE)?;
        let condition = if cursor.eat_word(words::IF) {
            let head = if cursor.at_if_case() {
                let head = cursor.if_case_head()?;
                if_then(line, &cursor)?;
                IfHead::Case(Box::new(head))
            } else {
                let condition = cursor.expression()?;
                if_then(line, &cursor)?;
                IfHead::Cond(condition)
            };
            Some(head)
        } else {
            None
        };
        cursor.finish()?;
        if before == Some(true) && condition.is_some() && self.else_ifs.saturating_add(chain) >= MAX_ELSE_IFS {
            let message = if self.else_ifs == 0 {
                format!("a chain holds at most {MAX_ELSE_IFS} `{} {}` lines, and this is the next", words::ELSE, words::IF)
            } else {
                format!(
                    "a chain holds at most {MAX_ELSE_IFS} `{} {}` lines with those of the chains it sits in, and this is the next",
                    words::ELSE,
                    words::IF
                )
            };
            return Err(Refused::new(LIMIT_ELSE_IFS, line.own(), message));
        }
        match before {
            Some(true) => Ok(Some(match condition {
                Some(condition) => Otherwise::If(line.block(), condition),
                None => Otherwise::Block(line.block()),
            })),
            Some(false) => Ok(None),
            None => {
                let message = format!("expected `{}` straight after an `{}` block at the same indent", words::ELSE, words::IF);
                Err(Refused::new(ELSE_WITHOUT_IF, line.own(), message))
            }
        }
    }

    #[inline(never)]
    fn step(&mut self, line: &Line) -> Read<Step> {
        let span = line.block();
        let mut cursor = start(line)?;
        if cursor.is_word(words::TAKE) && !cursor.at_assignment() && !cursor.at_call() && (cursor.name_follows() || !line.children.is_empty()) {
            let message = format!("a `{}` is written at the top of a file, not inside an action", words::TAKE);
            return Err(Refused::new(TAKE_PLACE, line.own(), message));
        }
        if cursor.is_word(words::PREVIEW) && !cursor.at_assignment() && !cursor.at_call() && (cursor.at_text() || cursor.name_follows() || !line.children.is_empty()) {
            let message = format!("a `{}` is written at the top of a file, not inside an action", words::PREVIEW);
            return Err(Refused::new(PREVIEW_PLACE, line.own(), message));
        }
        if cursor.is_word(words::PERSON) && !cursor.at_assignment() && !cursor.at_call() && (cursor.at_text() || cursor.name_follows() || !line.children.is_empty()) {
            let message = format!("a `{}` is written at the top of the root file, not inside an action", words::PERSON);
            return Err(Refused::new(PERSON_PLACE, line.own(), message));
        }
        if cursor.is_word(words::SEND) && cursor.name_follows() {
            cursor.expect_word(words::SEND)?;
            let mutation = cursor.name("the mutation the answer lands in")?;
            cursor.expect(words::EQUALS)?;
            let call = call_line(&mut cursor)?;
            cursor.finish()?;
            childless(line, "this line of an action")?;
            return Ok(Step::Send { span, mutation, call, comments: noted(line) });
        }
        if cursor.is_word(words::REFRESH) && cursor.name_follows() {
            cursor.expect_word(words::REFRESH)?;
            let read = cursor.name("the resource to ask again")?;
            cursor.finish()?;
            childless(line, "this line of an action")?;
            return Ok(Step::Refresh { span, read, comments: noted(line) });
        }
        if cursor.is_word(words::FIRE) && cursor.name_follows() {
            cursor.expect_word(words::FIRE)?;
            let trigger = cursor.name("the animator trigger to fire")?;
            cursor.finish()?;
            childless(line, "this line of an action")?;
            return Ok(Step::Fire { span, trigger, comments: noted(line) });
        }
        if cursor.is_word(words::HAPTIC) && !cursor.at_assignment() && !cursor.at_call() && cursor.has_second() {
            cursor.expect_word(words::HAPTIC)?;
            let preset = cursor.expression()?;
            let intensity = if cursor.eat_word(words::INTENSITY) {
                cursor.expect(words::EQUALS)?;
                Some(cursor.expression()?)
            } else {
                None
            };
            cursor.finish()?;
            childless(line, "this line of an action")?;
            return Ok(Step::Haptic { span, preset, intensity, comments: noted(line) });
        }
        if cursor.is_word(words::LET) && cursor.name_follows() {
            cursor.expect_word(words::LET)?;
            let name = cursor.name("the value's name")?;
            // In steps, the type of a source's answer may be said here.
            let is = if self.in_steps && cursor.eat(words::COLON) { Some(cursor.a_type()?) } else { None };
            cursor.expect(words::EQUALS)?;
            let (value, beneath) = value(cursor, line)?;
            let mut comments = noted(line);
            comments.extend(beneath);
            return Ok(Step::Let { span, name, is, value, comments });
        }
        // In steps, a line that is a value is read by the reader of values,
        // and the checker says where it is held: one written with `if`,
        // here, which that reader refuses (`value.if_then`).
        if self.in_steps && conditional_value(line) {
            let (call, _) = whole_value(line)?;
            return Ok(Step::Call { span, call, comments: noted(line) });
        }
        if cursor.eat_word(words::IF) {
            if cursor.at_if_case() {
                let head = cursor.if_case_head()?;
                if_then(line, &cursor)?;
                cursor.finish()?;
                return Ok(Step::IfCase { span, head: Box::new(head), then: self.steps(&line.children), otherwise: None, comments: noted(line) });
            }
            let condition = cursor.expression()?;
            if_then(line, &cursor)?;
            cursor.finish()?;
            return Ok(Step::If { span, condition, then: self.steps(&line.children), otherwise: None, comments: noted(line) });
        }
        if cursor.is_word(words::MATCH) && !cursor.at_assignment() {
            return self.step_match(line, cursor);
        }
        if cursor.at_assignment() {
            // The value may start on the line beneath, as a derive's may.
            let name = cursor.name("a state")?;
            cursor.expect(words::EQUALS)?;
            let (value, beneath) = value(cursor, line)?;
            let mut comments = noted(line);
            comments.extend(beneath);
            return Ok(Step::Assign { span, name, value, comments });
        }
        if self.in_steps {
            let (call, _) = whole_value(line)?;
            return Ok(Step::Call { span, call, comments: noted(line) });
        }
        let call = call_line(&mut cursor)?;
        cursor.finish()?;
        childless(line, "this line of an action")?;
        Ok(Step::Call { span, call, comments: noted(line) })
    }

    /// `match <value>` as a line of an action, and its cases, each the
    /// lines that run when the value matched is that case: one line after
    /// `->`, or the lines beneath the case ([`case_head`]). A case refused
    /// leaves the others, and the `match` marked `broken`.
    #[inline(never)]
    fn step_match(&mut self, line: &Line, mut cursor: Cursor) -> Read<Step> {
        cursor.expect_word(words::MATCH)?;
        let value = cursor.expression()?;
        cursor.finish()?;
        if line.children.is_empty() {
            let message = format!("expected the cases of a `{}` indented beneath it", words::MATCH);
            return Err(Refused::new(SYNTAX_NOTHING_BENEATH, cursor.last_token(), message));
        }
        let mut chooser = chooser(line, &value);
        let mut cases = Vec::new();
        let mut broken = false;
        let option = option_cases(&line.children);
        for child in &line.children {
            let read = self.step_case(child, &mut chooser, option);
            match self.keep(child, read) {
                Some(case) => cases.push(case),
                None => broken = true,
            }
        }
        chooser.whole = !broken && !chooser.subject.is_empty();
        Ok(Step::Match { span: line.block(), value, cases, broken, chooser: Box::new(chooser), comments: noted(line) })
    }

    /// One case of a `match` of lines ([`Self::step_match`]), kept as
    /// written in `chooser`.
    fn step_case(&mut self, case: &Line, chooser: &mut Chooser, option: bool) -> Read<StepCase> {
        let CaseHead { start, one } = case_head(case, Chooses::Lines, option)?;
        let steps = match &one {
            Some(one) => {
                if let Some(refused) = not_one_line(one) {
                    return Err(refused);
                }
                vec![self.step(one).map_err(|refused| foreign::step(one, refused))?]
            }
            None => self.steps(&case.children),
        };
        let at = start.at;
        let pattern = start.pattern.clone();
        self.written_case(chooser, case, start, one.as_ref(), None);
        Ok(StepCase { span: case.block(), at, pattern, steps, comments: noted(case) })
    }

    /// A case of a `match` of lines or of a view, read, kept as written
    /// in `chooser`: its pattern, the value it gives, and its lines moved
    /// out to two spaces past the `match`.
    fn written_case(&self, chooser: &mut Chooser, case: &Line, start: CaseStart, one: Option<&Line>, value: Option<String>) {
        let indent = chooser.indent;
        let lines = match one {
            Some(one) => (!one.text.contains('\n')).then(|| CaseLines::One(format!("{}  {}\n", " ".repeat(indent), one.text))),
            None => self.moved(case, indent),
        };
        let simple = !case.text.contains('\n')
            && match one {
                Some(one) => plain_line(one),
                None => matches!(case.children.as_slice(), [only] if plain_line(only)),
            };
        chooser.cases.push(CaseWritten { at: start.at, pattern: start.written, word: start.word, mark: start.mark, head: start.head, value, lines, simple, above: above(case) });
    }

    /// The lines beneath `case`, to be moved out to two spaces past
    /// `indent`: the text from the line after the case's own to the end of
    /// its last line beneath, comments and empty lines among them, with
    /// the spaces the case stands past `indent` to be taken off. Its place
    /// in the text, not a copy ([`CaseLines::Beneath`]), so a `match`
    /// beneath another's case is not copied again for each `match` it is
    /// beneath. `None` when a place is not in the text.
    fn moved(&self, case: &Line, indent: usize) -> Option<CaseLines> {
        let by = usize::try_from(case.start.column.saturating_sub(1)).ok()?.checked_sub(indent)?;
        let first = case.end.line;
        let end = case.block().end;
        let from = *self.starts.get(usize::try_from(first).ok()?)?;
        let line = *self.starts.get(usize::try_from(end.line.checked_sub(1)?).ok()?)?;
        let text = self.source.get(line..)?;
        let column = usize::try_from(end.column.checked_sub(1)?).ok()?;
        // unmetered: at most the last line's own text, read once
        let within = match text.char_indices().nth(column) {
            Some((at, _)) => at,
            None => text.len(),
        };
        let to = line.checked_add(within)?;
        (from <= to).then_some(CaseLines::Beneath { from, to, by })
    }

    /// The lines of a view, beneath `holder` when they are an element's
    /// children.
    fn nodes(&mut self, lines: &[&Line], holder: Option<&Holder>) -> Vec<Node> {
        let mut nodes = Vec::new();
        let mut before: Option<bool> = None;
        let mut chain = 0usize;
        let mut follows: &[&str] = &[];
        for line in lines {
            if foreign::follows_on(line, follows) {
                continue;
            }
            let starts = first_word(line);
            if starts.as_deref() == Some(words::ELSE) {
                let read = self.otherwise(line, before, chain);
                let (next, found) = self.keep_step(line, read);
                follows = next;
                let beneath: Vec<&Line> = line.children.iter().collect();
                let open = open_nodes(&mut nodes, chain);
                match (found, open) {
                    (Some(Otherwise::Block(span)), Some(open)) => {
                        let nodes = self.beneath(chain, |reader| reader.nodes(&beneath, None));
                        *open = Some(Nodes { span, nodes, comments: noted(line) });
                        before = None;
                    }
                    (Some(Otherwise::If(span, head)), Some(open)) => {
                        let then = self.beneath(chain.saturating_add(1), |reader| reader.nodes(&beneath, None));
                        let node = match head {
                            IfHead::Cond(condition) => {
                                let written = condition_written(line, condition.span, &[words::ELSE, words::IF]);
                                Node::If { span: line.block(), keep: false, condition, written, then, otherwise: None, comments: noted(line) }
                            }
                            IfHead::Case(head) => {
                                let written = condition_written(line, Span::new(head.pattern_at.start, head.value.span.end), &[words::ELSE, words::IF]);
                                Node::IfCase { span: line.block(), keep: false, head, written, then, otherwise: None, comments: noted(line) }
                            }
                        };
                        *open = Some(Nodes { span, nodes: vec![node], comments: Vec::new() });
                        before = Some(true);
                        chain = chain.saturating_add(1);
                    }
                    (Some(Otherwise::If(..)), None) | (None, _) if else_if(line) => before = Some(false),
                    _ => before = None,
                }
                continue;
            }
            // A line another language writes a view with, such as markup
            // pasted whole, is refused by its row, and the lines after it
            // of the same form with it ([`foreign::view`]).
            let read = self.node(line, holder).map_err(|refused| foreign::view(line, refused));
            follows = read.as_ref().err().map_or(&[][..], |refused| foreign::follows(refused.id));
            let node = self.keep(line, read);
            before = (starts.as_deref() == Some(words::IF) || starts.as_deref() == Some(words::KEEP)).then_some(node.is_some());
            chain = 0;
            nodes.extend(node);
        }
        nodes
    }

    #[inline(never)]
    fn node_if_case(&mut self, line: &Line, mut cursor: Cursor, span: Span, keep: bool) -> Read<Node> {
        let head = Box::new(cursor.if_case_head()?);
        if_then(line, &cursor)?;
        cursor.finish()?;
        let words_prefix: &[&str] = if keep { &[words::KEEP, words::IF] } else { &[words::IF] };
        let written = condition_written(line, Span::new(head.pattern_at.start, head.value.span.end), words_prefix);
        let beneath: Vec<&Line> = line.children.iter().collect();
        Ok(Node::IfCase { span, keep, head, written, then: self.nodes(&beneath, None), otherwise: None, comments: noted(line) })
    }

    fn node(&mut self, line: &Line, holder: Option<&Holder>) -> Read<Node> {
        let span = line.block();
        let mut cursor = start(line)?;
        if cursor.is_word(words::KEEP) && cursor.is_word_at(1, words::IF) {
            cursor.eat_word(words::KEEP);
            cursor.eat_word(words::IF);
            if cursor.at_if_case() {
                return self.node_if_case(line, cursor, span, true);
            }
            let condition = cursor.expression()?;
            if_then(line, &cursor)?;
            cursor.finish()?;
            let written = condition_written(line, condition.span, &[words::KEEP, words::IF]);
            let beneath: Vec<&Line> = line.children.iter().collect();
            return Ok(Node::If { span, keep: true, condition, written, then: self.nodes(&beneath, None), otherwise: None, comments: noted(line) });
        }
        if cursor.eat_word(words::IF) {
            if cursor.at_if_case() {
                return self.node_if_case(line, cursor, span, false);
            }
            let condition = cursor.expression()?;
            if_then(line, &cursor)?;
            cursor.finish()?;
            // The condition as written, for a test's failure that names
            // this `if`; one carried over lines by a bracket is written
            // with a space for each run of spaces and line breaks.
            let written = condition_written(line, condition.span, &[words::IF]);
            let beneath: Vec<&Line> = line.children.iter().collect();
            return Ok(Node::If { span, keep: false, condition, written, then: self.nodes(&beneath, None), otherwise: None, comments: noted(line) });
        }
        if cursor.is_word(words::MATCH) && !cursor.at_attribute() {
            return self.view_match(line, cursor, holder);
        }
        if cursor.is_word(words::FOR) && !cursor.at_attribute() {
            return self.for_node(line, cursor);
        }
        if cursor.is_word(words::TAKE) && !cursor.at_attribute() && (cursor.name_follows() || !line.children.is_empty()) {
            let message = format!("a `{}` is written at the top of a file, not inside a view", words::TAKE);
            return Err(Refused::new(TAKE_PLACE, line.own(), message));
        }
        if cursor.is_word(words::PREVIEW) && !cursor.at_attribute() && (cursor.at_text() || cursor.name_follows() || !line.children.is_empty()) {
            let message = format!("a `{}` is written at the top of a file, not inside a view", words::PREVIEW);
            return Err(Refused::new(PREVIEW_PLACE, line.own(), message));
        }
        if cursor.is_word(words::PERSON) && !cursor.at_attribute() && (cursor.at_text() || cursor.name_follows() || !line.children.is_empty()) {
            let message = format!("a `{}` is written at the top of the root file, not inside a view", words::PERSON);
            return Err(Refused::new(PERSON_PLACE, line.own(), message));
        }
        let tag = cursor.name("a tag")?;
        let arguments = if !words::TAGS.contains(&tag.text.as_str()) && cursor.at_call() { Some(cursor.arguments()?) } else { None };
        // `transferable` marks a component where it is defined, never a
        // use of it: refused here, and the use read on without it.
        if !words::TAGS.contains(&tag.text.as_str()) && cursor.is_word(words::TRANSFERABLE) {
            let at = cursor.wrong();
            cursor.eat_word(words::TRANSFERABLE);
            self.refusals.push(*Refused::new(TRANSFERABLE_ON_USE, at, TRANSFERABLE_ON_USE.rule));
        }
        let content = if cursor.done() || cursor.at_attribute() { None } else { Some(cursor.term()?) };
        let mut attributes = cursor.attributes()?;
        let mut parts: Vec<StylePart> = Vec::new();
        let mut beneath = Vec::new();
        let mut comments = noted(line);
        for child in &line.children {
            if starts_attribute(child) {
                also(&mut comments, child);
                attributes.extend(self.attribute_line(child));
            } else if starts_part(child) {
                also(&mut comments, child);
                let read = self.style_part(child, &parts, &mut comments);
                if let Some(part) = self.keep(child, read) {
                    parts.push(part);
                }
            } else {
                beneath.push(child);
            }
        }
        let shows = content.is_some() || attributes.iter().any(|attribute| attribute.name.text == words::CONTENT_KEY);
        let holds = Holder { tag: tag.text.clone(), shows };
        let children = self.nodes(&beneath, Some(&holds));
        Ok(Node::Element(Element { span, tag, arguments, content, attributes, parts, children, comments }))
    }

    /// `for name in list key=value`, or `for name, index in list
    /// key=value`, read with the cursor at `for`: its attributes on its
    /// line and on attribute lines beneath, as an element's, and the other
    /// lines beneath, its body, as an `if`'s are read.
    fn for_node(&mut self, line: &Line, mut cursor: Cursor) -> Read<Node> {
        let form = format!("`{} name in list {}=value`", words::FOR, words::KEY);
        cursor.expect_word(words::FOR)?;
        let item = cursor.name(&format!("the item's name, as {form}"))?;
        let index = if cursor.eat(words::COMMA) {
            Some(cursor.name(&format!("the index's name, as `{} name, index in list {}=value`", words::FOR, words::KEY))?)
        } else {
            None
        };
        if !cursor.eat_word(words::IN) {
            return Err(cursor.expected(SYNTAX_EXPECTED, &format!("`{}`, as {form}", words::IN)));
        }
        let list = cursor.expression()?;
        let mut attributes = cursor.attributes()?;
        let mut beneath = Vec::new();
        let mut comments = noted(line);
        for child in &line.children {
            if starts_attribute(child) {
                also(&mut comments, child);
                attributes.extend(self.attribute_line(child));
            } else {
                beneath.push(child);
            }
        }
        let body = self.nodes(&beneath, None);
        Ok(Node::For { span: line.block(), item, index, list, attributes, body, comments })
    }

    /// `match name` where a view takes an element, and its cases, each the
    /// element it shows ([`Self::node_case`]). A case refused leaves the
    /// `match` `broken`, so whether its cases cover every value is not
    /// asked. A case that gives a value where the view takes an element
    /// leaves the `match` with no cases, broken, each case's value kept as
    /// written, and the refusal of it held for a `match` on a value that
    /// may be `none` (`view.match`).
    #[inline(never)]
    fn view_match(&mut self, line: &Line, mut cursor: Cursor, holder: Option<&Holder>) -> Read<Node> {
        cursor.expect_word(words::MATCH)?;
        let value = cursor.expression()?;
        cursor.finish()?;
        if line.children.is_empty() {
            let message = format!("expected the cases of a `{}` indented beneath it", words::MATCH);
            return Err(Refused::new(SYNTAX_NOTHING_BENEATH, cursor.last_token(), message));
        }
        // The value matched as written, for a test's failure that names
        // this `match`.
        let written = condition_written(line, value.span, &[words::MATCH]);
        let mut chooser = chooser(line, &value);
        if let Some(given) = line.children.iter().find_map(gives_value) {
            for case in &line.children {
                let Ok((mut cursor, start)) = case_start(case) else { continue };
                let value = (start.joined == Joined::Arrow).then(|| cursor.expression().ok()).flatten().and_then(|value| one_line(case, value.span));
                chooser.cases.push(CaseWritten { at: start.at, pattern: start.written, word: start.word, mark: start.mark, head: start.head, value, lines: None, simple: false, above: above(case) });
            }
            chooser.held.push(*match_in_view(line, &given, holder));
            return Ok(Node::Match { span: line.block(), value, written, cases: Vec::new(), broken: true, chooser: Box::new(chooser), comments: noted(line) });
        }
        let mut cases = Vec::new();
        let mut broken = false;
        let option = option_cases(&line.children);
        for child in &line.children {
            let read = self.node_case(child, &mut chooser, option);
            match self.keep(child, read) {
                Some(case) => cases.push(case),
                None => broken = true,
            }
        }
        chooser.whole = !broken && !chooser.subject.is_empty();
        Ok(Node::Match { span: line.block(), value, written, cases, broken, chooser: Box::new(chooser), comments: noted(line) })
    }

    /// One case of a `match` in a view ([`Self::view_match`]): the element
    /// after `->`, read as a line of its own, or the lines beneath it;
    /// kept as written in `chooser`.
    fn node_case(&mut self, case: &Line, chooser: &mut Chooser, option: bool) -> Read<NodeCase> {
        let CaseHead { start, one } = case_head(case, Chooses::Element, option)?;
        let nodes = match &one {
            Some(one) => {
                if let Some(refused) = not_one_element(one) {
                    return Err(refused);
                }
                vec![self.node(one, None)?]
            }
            None => {
                let beneath: Vec<&Line> = case.children.iter().collect();
                self.nodes(&beneath, None)
            }
        };
        let at = start.at;
        let pattern = start.pattern.clone();
        let written = start.written.clone();
        self.written_case(chooser, case, start, one.as_ref(), None);
        Ok(NodeCase { span: case.block(), at, pattern, written, nodes, comments: noted(case) })
    }

    /// `on signed_up [needs ui] [within 3d [else give_up]]`, and the one line
    /// beneath it ([`heard_line`]).
    fn hearing(&mut self, mut cursor: Cursor, line: &Line) -> Read<Hearing> {
        cursor.expect_word(words::ON)?;
        let event = cursor.name("the event it hears, as `on signed_up`")?;
        let needs = if cursor.is_word(words::NEEDS) {
            read_inline_needs(&mut cursor, line, words::NEEDS, &[words::WITHIN, words::ELSE])?
        } else {
            NeedsClause::default()
        };
        let within = if cursor.eat_word(words::WITHIN) {
            Some(length(&mut cursor, "a length of time: `3d`")?)
        } else {
            None
        };
        let otherwise = if cursor.eat_word(words::ELSE) {
            Some(cursor.name("the fallback action to run when the `within` window expires")?)
        } else {
            None
        };
        cursor.finish()?;
        let mut comments = noted(line);
        let Some((first, more)) = line.children.split_first() else {
            let message = format!(
                "expected the action `{} {}` runs on the line beneath it: `begin`, `{}(begin)` or `{}(begin, {}=7d)`",
                words::ON,
                event.text,
                words::ONCE,
                words::ONCE,
                words::PER
            );
            return Err(Refused::new(ON_ACTION, event.span, message));
        };
        also(&mut comments, first);
        let read = heard_line(first);
        let heard = self.keep(first, read);
        for extra in more {
            also(&mut comments, extra);
            let message = format!("an `{}` line has one line beneath it, the action it runs: do both things in that action", words::ON);
            let refused: Read<Heard> = Err(Refused::new(ON_ACTION, extra.block(), message));
            let _ = self.keep(extra, refused);
        }
        // A line beneath it that was refused is refused already: the
        // event is still heard, so a test that names it is not refused too.
        let (limit, action) = match heard {
            Some(Heard { limit, action }) => (limit, Some(action)),
            None => (Limit::None, None),
        };
        Ok(Hearing { span: line.block(), event, needs, within, otherwise, limit, action, comments })
    }

    /// `task name  [when <condition>] [key=<value>] [needs <caps>]`, and the
    /// one schedule beneath it ([`schedule_line`]).
    fn task(&mut self, mut cursor: Cursor, line: &Line) -> Read<Task> {
        cursor.expect_word(words::TASK)?;
        let name = cursor.name("the task's name")?;
        let mut when: Option<Expr> = None;
        let mut key: Option<Expr> = None;
        let mut needs = NeedsClause::default();
        if cursor.is_word(words::NEEDS) {
            needs = read_inline_needs(&mut cursor, line, words::NEEDS, &[words::WHEN, words::KEY])?;
        }
        if cursor.eat_word(words::WHEN) {
            when = Some(cursor.expression()?);
        }
        if cursor.eat_word(words::KEY) {
            cursor.expect(words::EQUALS)?;
            key = Some(cursor.expression()?);
        }
        if cursor.is_word(words::NEEDS) {
            if !needs.is_empty() {
                return Err(Refused::new(
                    SYNTAX_TWICE,
                    cursor.here_span(),
                    format!("`{}` is written twice on this task", words::NEEDS),
                ));
            }
            needs = read_inline_needs(&mut cursor, line, words::NEEDS, &[words::KEY])?;
        }
        if key.is_none() && cursor.eat_word(words::KEY) {
            cursor.expect(words::EQUALS)?;
            key = Some(cursor.expression()?);
        }
        if when.is_none() && needs.is_empty() {
            let what = format!(
                "`{}` or `{}`: `{} {}  {} due` or `{} {}  {} ui`",
                words::WHEN,
                words::NEEDS,
                words::TASK,
                name.text,
                words::WHEN,
                words::TASK,
                name.text,
                words::NEEDS
            );
            return Err(cursor.expected(TASK_WHEN, &what));
        }
        cursor.finish()?;
        let mut task = Task { span: line.block(), name, when, key, needs, schedule: None, comments: noted(line) };
        for child in &line.children {
            also(&mut task.comments, child);
            let read = schedule_line(task.schedule.as_ref(), child);
            if let Some(schedule) = self.keep(child, read) {
                task.schedule = Some(schedule);
            }
        }
        // A line beneath it that was refused is refused already.
        if line.children.is_empty() {
            let message = format!(
                "expected a schedule beneath `{} {}`: `{}(…)`, `{}(…)` or `{}(…)`",
                words::TASK,
                task.name.text,
                words::AFTER,
                words::EVERY,
                primer_plan::property::words::CHANGE
            );
            return Err(Refused::new(TASK_SCHEDULE, task.name.span, message));
        }
        Ok(task)
    }

    fn test(&mut self, mut cursor: Cursor, line: &Line) -> Read<Test> {
        cursor.expect_word(words::TEST)?;
        let name = cursor.quoted_name("the test's name in quotes")?;
        cursor.finish()?;
        if line.children.is_empty() {
            return Err(Refused::new(SYNTAX_NOTHING_BENEATH, cursor.last_token(), "expected the test's steps indented beneath it"));
        }
        let mut steps = Vec::new();
        for child in &line.children {
            let read = test_step(child);
            steps.extend(self.keep(child, read));
        }
        Ok(Test { span: line.block(), name, steps, comments: noted(line) })
    }

    fn take(&mut self, mut cursor: Cursor, line: &Line) -> Read<Take> {
        cursor.expect_word(words::TAKE)?;
        let name = if cursor.at_text() {
            let quoted = cursor.text("the take's name")?;
            return Err(Refused::take_quoted_name(quoted.span, &quoted.text));
        } else {
            cursor.name("the take's name")?
        };
        cursor.finish()?;
        if line.children.is_empty() {
            return Err(Refused::new(SYNTAX_NOTHING_BENEATH, cursor.last_token(), "expected the take's steps indented beneath it"));
        }
        let mut steps = Vec::new();
        for child in &line.children {
            let read = test_step(child);
            steps.extend(self.keep(child, read));
        }
        Ok(Take { span: line.block(), name, steps, comments: noted(line) })
    }

    fn preview(&mut self, mut cursor: Cursor, line: &Line) -> Read<Preview> {
        cursor.expect_word(words::PREVIEW)?;
        let name = cursor.quoted_name("the preview's name in quotes, such as `\"Checked\"`")?;
        if name.text.trim().is_empty() {
            let message = format!("a `{}` takes a name between the quotes, such as `{} \"Checked\"`", words::PREVIEW, words::PREVIEW);
            return Err(Refused::new(SYNTAX_EXPECTED, name.span, message));
        }
        cursor.finish()?;
        if line.children.is_empty() {
            return Err(Refused::new(SYNTAX_NOTHING_BENEATH, cursor.last_token(), "expected a use of a component indented beneath it"));
        }
        let beneath: Vec<&Line> = line.children.iter().collect();
        let nodes = self.nodes(&beneath, None);
        Ok(Preview { span: line.block(), name, nodes, comments: noted(line) })
    }

    fn person(&mut self, mut cursor: Cursor, line: &Line) -> Read<Person> {
        cursor.expect_word(words::PERSON)?;
        let name = cursor.quoted_name("the person's name in quotes, such as `\"Subscriber\"`")?;
        if name.text.trim().is_empty() {
            let message = format!("a `{}` takes a name between the quotes, such as `{} \"Subscriber\"`", words::PERSON, words::PERSON);
            return Err(Refused::new(SYNTAX_EXPECTED, name.span, message));
        }
        cursor.finish()?;
        let mut given = Vec::new();
        for child in &line.children {
            let read = person_given(child);
            if let Some(entry) = self.keep(child, read) {
                given.push(entry);
            }
        }
        Ok(Person { span: line.block(), name, given, comments: noted(line) })
    }
}

/// One `given <read> = <value>` line beneath a top-level `person` block.
fn person_given(line: &Line) -> Read<PersonGiven> {
    let rest = past_skipped(&line.text);
    if leading_name(rest) == words::PERSON {
        let message = format!("a `{}` is written at the top of the root file, not inside another `{}`", words::PERSON, words::PERSON);
        return Err(Refused::new(PERSON_PLACE, line.own(), message));
    }
    if leading_name(rest) != words::GIVEN {
        let word = leading_name(rest);
        let message = if word.is_empty() {
            format!("a `{}` holds only `{}` lines, such as `{} pro = true`", words::PERSON, words::GIVEN, words::GIVEN)
        } else {
            format!("a `{}` holds only `{}` lines, not `{word}`", words::PERSON, words::GIVEN)
        };
        return Err(Refused::new(PERSON_BODY, line.own(), message));
    }
    childless(line, "a `given` line of a `person`")?;
    let mut cursor = start(line)?;
    cursor.expect_word(words::GIVEN)?;
    let read_start = cursor.here();
    let read = cursor.term()?;
    if cursor.at_text() {
        return Err(given_quoted(line, &mut cursor, read_start));
    }
    cursor.expect(words::EQUALS)?;
    let value = cursor.expression()?;
    cursor.finish()?;
    Ok(PersonGiven { span: line.own(), read, value, comments: noted(line) })
}

/// Whether a line beneath `line` starts with `word`, read or refused. A
/// line that was written and refused is not reported missing as well.
/// `ink = #432D25`, or `ink = "light-dark(#432D25, #F3E9E0)"`. A bare
/// `light-dark()` is read as the quoted one is, and kept for the checker
/// to refuse ([`ThemeToken::unquoted`]).
fn theme_token(line: &Line) -> Read<ThemeToken> {
    let mut cursor = start(line)?;
    let at = cursor.here();
    let name = cursor.name("a token's name")?;
    cursor.expect(words::EQUALS)?;
    let value = cursor.term()?;
    if let ExprKind::Color(light) = &value.kind
        && cursor.eat_word(words::DARK)
    {
        let dark = color(&mut cursor)?;
        return Err(Refused::dark_word(Span::new(value.span.start, dark.span.end), light, &dark.text));
    }
    let (light, dark) = token_colors(&value, cursor.written(value.span))?;
    let unquoted = crate::syntax::is_light_dark(&value).then_some(value.span);
    let span = cursor.since(at);
    cursor.finish()?;
    childless(line, "a token")?;
    Ok(ThemeToken { span, name, light, dark, unquoted })
}

/// A line of a font: `400 = "assets/brand-regular.ttf"`, one weight and
/// its file, or `100 900 = "assets/brand.ttf"`, a range of weights, the
/// lightest first, and the one file that draws them all; either with
/// `italic` after its weights, for a file that draws italic text.
fn font_face(line: &Line) -> Read<FontFace> {
    let mut cursor = start(line)?;
    let at = cursor.here();
    let (low, low_at) = weight(&mut cursor)?;
    let high = if cursor.is_mark(words::EQUALS) || cursor.is_word(primer_plan::property::words::ITALIC) {
        low
    } else {
        let (high, high_at) = weight(&mut cursor)?;
        if high < low {
            return Err(Refused::new(SYNTAX_EXPECTED, Span::new(low_at.start, high_at.end), "expected the lighter weight of a range first, as `100 900`".to_string()));
        }
        high
    };
    let italic = cursor.eat_word(primer_plan::property::words::ITALIC);
    cursor.expect(words::EQUALS)?;
    let path = cursor.text("the file's path in quotes, as `\"assets/brand.ttf\"`")?;
    let span = cursor.since(at);
    cursor.finish()?;
    childless(line, "a font's file")?;
    Ok(FontFace { span, weights: Some((low, high)), italic, path })
}

/// A weight of type written out, a number from 1 to 1000, and where it is
/// written. `italic` written where the weight goes is refused with the
/// order a font's line takes, the weight first.
fn weight(cursor: &mut Cursor) -> Read<(f64, Span)> {
    let value = cursor.term()?;
    match value.kind {
        ExprKind::Number(weight) if (words::WEIGHTS.0..=words::WEIGHTS.1).contains(&weight) => Ok((weight, value.span)),
        ExprKind::Name(word) if word == primer_plan::property::words::ITALIC => Err(Refused::new(
            SYNTAX_EXPECTED,
            value.span,
            format!("expected the weight first, then `{}`, as `400 {0} = \"assets/brand-italic.ttf\"`", primer_plan::property::words::ITALIC),
        )),
        _ => Err(Refused::new(SYNTAX_EXPECTED, value.span, "expected a weight, a number from 1 to 1000, as `400`".to_string())),
    }
}

/// A color written out: `#` and its hex digits.
fn color(cursor: &mut Cursor) -> Read<Text> {
    let value = cursor.term()?;
    match value.kind {
        ExprKind::Color(text) => Ok(Text { text, span: value.span }),
        _ => Err(Refused::new(SYNTAX_EXPECTED, value.span, format!("expected a color, `{}` and its hex digits, as `#432D25`", words::COLOR))),
    }
}

/// A token's value as its line writes it: [`colors`], bare or as quoted
/// text, `"#432D25"` or `"light-dark(#432D25, #F3E9E0)"`, whose text is
/// read as it is written bare. `written` is the source at the value's
/// place. Text that holds an escape is not written as it reads
/// ([`crate::syntax::quoted_as_written`]): what is read in it, and what
/// is refused, is held at the whole quoted value, with no edit.
fn token_colors(value: &Expr, written: Option<&str>) -> Read<(Text, Option<Text>)> {
    let ExprKind::Text(text) = &value.kind else { return colors(value) };
    // Where the text starts: past the quote.
    let read = text_colors(text, Pos::new(value.span.start.line, value.span.start.column.saturating_add(1)));
    if written.is_some_and(|written| crate::syntax::quoted_as_written(written, text)) {
        return read;
    }
    let whole = |color: Text| Text { span: value.span, ..color };
    match read {
        Ok((light, dark)) => Ok((whole(light), dark.map(whole))),
        Err(mut refused) => {
            refused.at = value.span;
            refused.write = None;
            Err(refused)
        }
    }
}

/// The text of a token's quoted value, starting at `start`, read as it is
/// written bare: one term and nothing after it, its [`colors`].
fn text_colors(text: &str, start: Pos) -> Read<(Text, Option<Text>)> {
    Cursor::of(text, start).and_then(|mut cursor| {
        let written = cursor.term()?;
        cursor.finish()?;
        colors(&written)
    })
}

/// Whether `text`, written in quotes as a token's value, reads as one
/// ([`token_colors`]): what the checker asks before it offers the edit
/// that quotes a bare `light-dark()`.
pub(crate) fn token_text_reads(text: &str) -> bool {
    text_colors(text, Pos::new(1, 1)).is_ok()
}

/// A token's value: one color, `#` and its hex digits, or a light and a
/// dark color, `light-dark(#432D25, #F3E9E0)`. A `light-dark()` inside
/// another gives its light side to the light and its dark side to the
/// dark, so `light-dark(light-dark(a, b), light-dark(c, d))` is `a` and
/// `d`.
fn colors(value: &Expr) -> Read<(Text, Option<Text>)> {
    if let ExprKind::Color(text) = &value.kind {
        return Ok((Text { text: text.clone(), span: value.span }, None));
    }
    if let Some((light, dark)) = crate::syntax::light_dark(value) {
        let (light, _) = colors(light)?;
        let (dark_light, dark_dark) = colors(dark)?;
        return Ok((light, Some(dark_dark.unwrap_or(dark_light))));
    }
    let form = format!(
        "expected a color, `{}` and its hex digits, as `#432D25`, or a light and a dark color in quotes, as `\"{}(#432D25, #F3E9E0)\"`",
        words::COLOR,
        words::LIGHT_DARK
    );
    Err(Refused::new(SYNTAX_EXPECTED, value.span, form))
}

/// A `routes` line with no name, wherever it is written: the table
/// takes the router's name.
fn routes_unnamed(line: &Line) -> Box<Refused> {
    let message = format!("`{}` takes the router's name: `{} nav`, then a row for each route beneath it.", words::ROUTES, words::ROUTES);
    Refused::new(SYNTAX_EXPECTED, line.own(), message)
}

/// Whether a line that starts `routes` names the state its table declares,
/// `routes nav`; one with no name is refused ([`routes_unnamed`]).
fn table_named(line: &Line) -> bool {
    start(line).is_ok_and(|mut cursor| cursor.eat_word(words::ROUTES) && !cursor.done())
}

/// What a line refused where a declaration belongs leaves behind
/// ([`Broken`]): the names it declares, read from its text by the one rule
/// for where a name ends, as far as they can be. One pass over the line's
/// first words ([`Salvage`]), and one over the first word of each line
/// beneath it. `id` is its refusal's: a form from another language whose
/// place Nux fills with `use` (`import`) brings names in, as a `use` does.
///
/// It says it read every name ([`Broken::more`] false) only where it
/// proved it: the line's own words were read as far as its names go, as
/// its first word's grammar has them, it carries nothing over from the
/// lines beneath it, it is where it was written, and every line beneath it
/// was read too: the fields of `props` and the rows of `routes`, and any
/// other line for a declaration it may start ([`beneath`]). A line beneath
/// it, or carried on, that starts `component`, or a form of another
/// language's component, may be a component as well.
fn broken(line: &Line, id: &str) -> Broken {
    let mut salvage = Salvage::new(line);
    let mut first = salvage.name();
    if first.as_ref().is_some_and(|name| name.text == words::EXPORT) {
        if let Some(next) = salvage.name() {
            first = Some(next);
        }
    }
    let word = first.as_ref().map(|name| name.text.as_str());
    let known = word.is_some_and(|word| TOP.contains(&word) || member_word(word));
    // A refused line with lines beneath it may have been a component that
    // holds them.
    let holds = holds_component(line) || !line.children.is_empty();
    if !known && foreign::row(id).is_some_and(|row| row.nux == words::USE) {
        return Broken { span: line.block(), names: Vec::new(), more: true, component: holds, brought: true };
    }
    let component = holds || word.is_none_or(|word| word == words::COMPONENT || !known);
    let Some(word) = word else {
        return Broken { span: line.block(), names: Vec::new(), more: true, component, brought: false };
    };
    let (names, sure) = match word {
        // A refused `use` may list more names than are read back from it.
        words::USE => {
            let mut names: Vec<Name> = Vec::new();
            while let Some(mut name) = salvage.name() {
                if let Some(next) = salvage.name() {
                    if next.text == words::AS {
                        if let Some(alias) = salvage.name() {
                            name = alias;
                        }
                    } else {
                        names.push(name);
                        break;
                    }
                }
                names.push(name);
                if !salvage.eat(words::COMMA) {
                    break;
                }
            }
            (names, false)
        }
        // An `enum` line is refused (`enum.declaration`): its name, and
        // the values the file then writes bare, are not refused again.
        words::ENUM => (salvage.name().into_iter().collect(), false),
        words::PROPS | words::ROUTES => {
            let field = word == words::PROPS;
            let mut sure = salvage.ends();
            let mut names = Vec::new();
            for child in &line.children {
                let (name, proved) = first_of(child, field);
                sure = sure && proved;
                names.extend(name);
            }
            (names, sure)
        }
        // `on: boolean`, a prop written a level too shallow, hears nothing:
        // it is read as any other line.
        words::VIEW | words::ON | words::TEST | words::TAKE | words::PREVIEW | words::PERSON if word != words::ON || hears(&line.text) => {
            let mut names = Vec::new();
            let sure = beneath(line, false, &mut names);
            (names, sure && !orphans(line, word))
        }
        // A theme's lines are its tokens, each named by its first word, so
        // a color that names one is not refused when the theme is.
        words::THEME => {
            let mut names = Vec::new();
            let mut sure = beneath(line, false, &mut names);
            for child in &line.children {
                match Salvage::new(child).name() {
                    Some(name) if !TOP.contains(&name.text.as_str()) && !member_word(&name.text) => names.push(name),
                    Some(_) => {}
                    None => sure = false,
                }
            }
            (names, sure && !orphans(line, word))
        }
        // Any other line declares the one name after its first word, when
        // the next thing written is what that word's grammar puts after
        // its name. A line that starts with a word of another language
        // (`def Plan annual monthly`), whose shape is not known, may have
        // declared any.
        _ => {
            let grammar = NAMED.iter().find(|(named, ..)| *named == word);
            let mut declared = salvage.name();
            // The place of a `send`, a `source`, an `event` or a handed-in
            // `resource` comes before its name.
            if (word == words::SEND || word == words::SOURCE || word == words::EVENT || word == words::RESOURCE) && declared.as_ref().is_some_and(|name| words::SIDES.iter().any(|(side, _)| *side == name.text)) {
                if let Some(name) = salvage.name() {
                    declared = Some(name);
                }
            }
            let mut names: Vec<Name> = declared.into_iter().collect();
            let sure = !names.is_empty() && grammar.is_some_and(|grammar| follows(grammar, &mut salvage));
            let below = beneath(line, word == words::COMPONENT, &mut names);
            (names, sure && below && !orphans(line, word))
        }
    };
    let more = !sure || !whole(line);
    Broken { span: line.block(), names, more, component, brought: word == words::USE }
}

/// Whether a refused line starting with `word` has a line straight beneath
/// it that is not what its first word's grammar puts there: a line of a
/// `state`, a `derive` or a function with its value on its line (a
/// `state` or a `derive` whose line ends `= persist` has it beneath), of a
/// `resource`, a `send` or a `mutation`; a line of a task or a test
/// that starts none of their words; a line of a
/// shape that is no field; a line of an action that reads as a row, a field or
/// an enum's values (a name followed by a name or a `:`). What such a
/// line was is not known, so it may declare any name. The lines of a view
/// and a component are taken as written, the lines beneath them looked at
/// for what they declare ([`beneath`]).
fn orphans(line: &Line, word: &str) -> bool {
    line.children.iter().any(|child| !fits(line, word, child))
}

/// Whether `child`, straight beneath a refused `line` starting with
/// `word`, is what that word's grammar puts there ([`orphans`]).
fn fits(line: &Line, word: &str, child: &Line) -> bool {
    let mut salvage = Salvage::new(child);
    let first = salvage.name();
    let starts = |words: &[&str]| first.as_ref().is_some_and(|name| words.contains(&name.text.as_str()));
    match word {
        // A `state` or a `derive` refused for `persist` before a value
        // written beneath (`state goal = persist`) has its value there.
        words::STATE | words::DERIVE => {
            let text = line.text.trim_end();
            text.ends_with(words::EQUALS) || text.strip_suffix(words::PERSIST).is_some_and(|rest| rest.trim_end().ends_with(words::EQUALS))
        }
        words::FN => line.text.trim_end().ends_with(words::EQUALS),
        words::RESOURCE | words::SEND | words::SOURCE | words::EVENT | words::USE | words::MUTATION | words::TYPE => false,
        // The line beneath `on` names an action, alone or in `once(…)`.
        words::ON => first.is_some(),
        words::TASK => starts(words::SCHEDULES),
        words::TEST | words::TAKE => first.as_ref().is_some_and(|name| words::step_word(&name.text).is_some()),
        words::PREVIEW => first.is_some(),
        words::PERSON => starts(&[words::GIVEN]),
        words::SHAPE => written_as_field(child),
        words::ACTION => starts(&[words::IF, words::ELSE]) || (first.is_some() && !salvage.eat(words::COLON) && salvage.name().is_none()),
        _ => true,
    }
}

/// The words that declare the one name after them, with the marks their
/// grammar puts after that name, and whether the line may end there.
const NAMED: &[(&str, &[&str], bool)] = &[
    (words::COMPONENT, &[], true),
    (words::SHAPE, &[], true),
    (words::TYPE, &[words::EQUALS], false),
    (words::TASK, &[words::WHEN], false),
    (words::ACTION, &[words::OPEN], true),
    (words::STATE, &[words::COLON, words::EQUALS], false),
    (words::DERIVE, &[words::EQUALS], false),
    (words::FN, &[words::OPEN], false),
    (words::OPERATION, &[words::OPEN], false),
    (words::STYLE, &[words::FROM], true),
    (words::HAPTIC, &[words::EQUALS], true),
    (words::SEND, &[words::OPEN], false),
    (words::SOURCE, &[words::OPEN], false),
    (words::EVENT, &[words::OPEN], false),
    (words::RESOURCE, &[words::COLON, words::EQUALS], false),
    (words::MUTATION, &[words::COLON], false),
];

/// Whether what is written after the name a line declares is what its
/// first word's `grammar` puts there ([`NAMED`]).
fn follows(grammar: &(&str, &[&str], bool), salvage: &mut Salvage) -> bool {
    let (_, marks, ends) = grammar;
    (*ends && salvage.ends()) || marks.iter().any(|mark| salvage.eat(mark))
}

/// Reads the lines beneath a refused line, at any depth, for the names
/// they may declare, and gives whether it read them all. A line that
/// starts a declaration (`action leave`, indented a level too deep)
/// declares the one name after its first word, when its grammar shows it
/// ([`NAMED`]), which joins `names`; a declaration of no name (`view`)
/// declares none. One whose names are not read so (`enum`, `use`,
/// `props`, a declaration of another language), or a line carried on over
/// that starts a declaration, may declare any. The lines straight beneath
/// a component (`members`) that start a member are its own, whose names
/// are its alone. A line written as a field (`source: string`, whatever
/// its first word) is a shape's or a prop's, and any other line declares
/// nothing. Each line beneath is looked at once.
fn beneath(line: &Line, members: bool, names: &mut Vec<Name>) -> bool {
    let mut sure = true;
    let mut lines: Vec<(&Line, bool)> = line.children.iter().map(|child| (child, members)).collect();
    while let Some((child, members)) = lines.pop() {
        lines.extend(child.children.iter().map(|below| (below, false)));
        if child.text.split('\n').skip(1).any(declares) {
            sure = false;
        }
        if written_as_field(child) {
            continue;
        }
        let mut salvage = Salvage::new(child);
        let Some(first) = salvage.name() else { continue };
        let word = first.text.as_str();
        let keyword = TOP.contains(&word) || member_word(word);
        if (members && member_word(word)) || (!keyword && !foreign::names_declaration(&child.text)) {
            continue;
        }
        if NOTHING_NAMED.contains(&word) {
            continue;
        }
        // `send bought = purchase(…)` is a line of an action, which
        // declares nothing.
        if word == words::SEND && sends_into(child) {
            continue;
        }
        // `event "started"`, a step of a test, and `event(…)`, a call on
        // a line of an action, declare nothing: an event is declared with
        // its side straight after the word, which comes before its name.
        if word == words::EVENT {
            if !declares_event(&child.text) {
                continue;
            }
            let _ = salvage.name();
        }
        let grammar = NAMED.iter().find(|(named, ..)| *named == word);
        let name = grammar.and_then(|grammar| {
            let name = salvage.name()?;
            follows(grammar, &mut salvage).then_some(name)
        });
        match name {
            Some(name) => names.push(name),
            None => sure = false,
        }
    }
    sure
}

/// Whether `cursor`, at the start of its line, is a resource that asks a
/// source, `resource taken = …` or `resource headline: Headline = …`:
/// `resource`, a name, then `=`, or `:` with a `=` later on the line. A
/// value a host hands in has no `=`.
fn asks(cursor: &Cursor) -> bool {
    cursor.is_word(words::RESOURCE)
        && cursor.name_follows()
        && (cursor.mark_ahead(2, words::EQUALS)
            || (cursor.mark_ahead(2, words::COLON) && cursor.asked_equals_after_type(3)))
}

/// `retry=backoff(<attempts>, base=<duration>, max=<duration>)` on a `resource`
/// (or mistakenly on a `mutation` / handed-in `resource`).
fn retry_clause(cursor: &mut Cursor) -> Read<Box<RetryClause>> {
    let start = cursor.here();
    cursor.expect_word(words::RETRY)?;
    cursor.expect(words::EQUALS)?;
    let policy = cursor.term()?;
    Ok(Box::new(RetryClause { span: cursor.since(start), policy }))
}

/// `resource taken = check(name=name) [when name != ""] [retry=backoff(...)]
/// [transient]`, or with the answer's type after the name, `resource
/// headline: Headline = assigned("headline")`: a read of a source, which the
/// checker holds to the root.
fn asked(mut cursor: Cursor, line: &Line) -> Read<Asked> {
    cursor.expect_word(words::RESOURCE)?;
    let name = cursor.name("the resource's name")?;
    let is = if cursor.eat(words::COLON) { Some(cursor.a_type()?) } else { None };
    cursor.expect(words::EQUALS)?;
    let start = cursor.here();
    let call = cursor.term()?;
    if !matches!(call.kind, ExprKind::Call { .. } | ExprKind::Name(_)) {
        let message = format!("expected a call of a source after `{} {} =`, such as `check(name=name)`", words::RESOURCE, name.text);
        return Err(Refused::new(SYNTAX_EXPECTED, cursor.since(start), message));
    }
    let when = if cursor.eat_word(words::WHEN) { Some(cursor.expression()?) } else { None };
    let retry = if cursor.is_word(words::RETRY) { Some(retry_clause(&mut cursor)?) } else { None };
    if retry.is_some() && cursor.is_word(words::RETRY) {
        let at = cursor.wrong();
        return Err(Refused::new(SYNTAX_TWICE, at, format!("`{}=` is written twice on this `{}`", words::RETRY, words::RESOURCE)));
    }
    if retry.is_some() && when.is_none() && cursor.is_word(words::WHEN) {
        let at = cursor.wrong();
        return Err(Refused::new(
            SYNTAX_EXPECTED,
            at,
            format!("write `{} …` before `{}=…` on a `{}`'s line", words::WHEN, words::RETRY, words::RESOURCE),
        ));
    }
    let (transient, persist) = last_words(&mut cursor)?;
    if let Some(at) = transient.filter(|_| when.is_none() && cursor.is_word(words::WHEN)) {
        let message = format!(
            "`{}` is the last word on a `{}`'s line: write `{} …` before it",
            words::TRANSIENT,
            words::RESOURCE,
            words::WHEN
        );
        return Err(Refused::new(SYNTAX_EXPECTED, at, message));
    }
    if let Some(at) = transient.filter(|_| cursor.is_word(words::RETRY)) {
        let message = format!(
            "`{}` is the last word on a `{}`'s line: write `{}=…` before it",
            words::TRANSIENT,
            words::RESOURCE,
            words::RETRY
        );
        return Err(Refused::new(SYNTAX_EXPECTED, at, message));
    }
    persist_last(&cursor, &persist, PERSIST_RESOURCE)?;
    cursor.finish()?;
    childless(line, &format!("a `{}`", words::RESOURCE))?;
    Ok(Asked { span: line.block(), name, is, call, when, retry, transient, persist, comments: noted(line) })
}

/// Reads an indented `needs` line (`needs a, b`) or block (`needs` with one
/// or more indented capability lines beneath it).
impl Beneath for NeedsClause {
    fn owns_beneath(&self) -> bool {
        self.span
            .is_some_and(|s| s.start.line != s.end.line)
    }
}

fn start_decl(line: &Line) -> Read<(Cursor, NeedsClause)> {
    let (head, raw_needs) = split_trailing_needs(&line.text, line.start);
    let cursor = Cursor::of(head, line.start).map(|c| c.noting(&line.comments))?;
    let needs = match raw_needs {
        Some((tail, pos)) => parse_raw_needs_clause(tail, pos)?,
        None => NeedsClause::default(),
    };
    Ok((cursor, needs))
}

#[derive(Clone, Copy)]
enum NeedsSplitAfter {
    Colon,
    CloseParen,
    TagName,
}

fn split_trailing_needs(text: &str, origin: Pos) -> (&str, Option<(&str, Pos)>) {
    let mut scan = text.trim_start_matches([' ', '\t']);
    let mut kw_end = scan.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(scan.len());
    let mut kw = scan.get(..kw_end).unwrap_or("");
    if kw == words::EXPORT {
        scan = scan.get(kw_end..).unwrap_or("").trim_start_matches([' ', '\t']);
        kw_end = scan.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(scan.len());
        kw = scan.get(..kw_end).unwrap_or("");
    }
    let mode = match kw {
        words::RESOURCE => NeedsSplitAfter::Colon,
        words::SEND | words::SOURCE | words::OPERATION => NeedsSplitAfter::CloseParen,
        words::TAG => NeedsSplitAfter::TagName,
        _ => return (text, None),
    };

    let mut line = origin.line;
    let mut col = origin.column;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    let mut depth: usize = 0;
    let mut ready = false;
    let mut expect_type = false;
    let mut in_type = false;
    let mut seen_tag_kw = false;
    let mut in_tag_name = false;
    let mut prev_space = false;

    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0usize;
    while let Some(&(byte_idx, ch)) = chars.get(i) {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            if ch == '\n' {
                line = line.saturating_add(1);
                col = 1;
            } else {
                col = col.saturating_add(1);
            }
            prev_space = false;
            i = i.saturating_add(1);
            continue;
        }

        if ready && depth == 0 && prev_space {
            let rest = text.get(byte_idx..).unwrap_or("");
            if let Some(after) = rest.strip_prefix(words::NEEDS)
                && (after.is_empty() || after.starts_with([' ', '\t']))
            {
                let head = text.get(..byte_idx).unwrap_or("").trim_end_matches([' ', '\t']);
                return (head, Some((rest, Pos { line, column: col })));
            }
        }

        match ch {
            '"' | '`' => {
                in_quote = Some(ch);
                if expect_type {
                    in_type = true;
                }
                prev_space = false;
            }
            '(' | '[' | '<' => {
                depth = depth.saturating_add(1);
                if expect_type {
                    in_type = true;
                }
                prev_space = false;
            }
            ')' | ']' | '>' => {
                depth = depth.saturating_sub(1);
                if ch == ')' && depth == 0 && matches!(mode, NeedsSplitAfter::CloseParen) {
                    ready = true;
                }
                prev_space = false;
            }
            ':' if depth == 0 && matches!(mode, NeedsSplitAfter::Colon | NeedsSplitAfter::CloseParen) => {
                expect_type = true;
                in_type = false;
                ready = false;
                prev_space = false;
            }
            '=' if depth == 0 && matches!(mode, NeedsSplitAfter::Colon) => {
                // `resource name: Type retry=backoff(...) needs server` is a
                // handed-in resource with a misplaced `retry=` clause; keep
                // scanning so trailing `needs` still splits and the checker
                // reports `resource.retry`.
                let before_eq = text.get(..byte_idx).unwrap_or("").trim_end_matches([' ', '\t']);
                let is_retry_clause = ready
                    && before_eq.strip_suffix(words::RETRY).is_some_and(|prefix| {
                        prefix.ends_with([' ', '\t', '\n'])
                            && !prefix.trim_end_matches([' ', '\t', '\n']).ends_with(':')
                    });
                if !is_retry_clause {
                    // `resource name[: Type] = source(...)` is an asked resource, not a handed-in resource.
                    return (text, None);
                }
                prev_space = false;
            }
            '\n' => {
                line = line.saturating_add(1);
                col = 1;
                if expect_type && in_type && depth == 0 {
                    expect_type = false;
                    in_type = false;
                    ready = true;
                }
                prev_space = true;
                i = i.saturating_add(1);
                continue;
            }
            ' ' | '\t' => {
                if expect_type && in_type && depth == 0 {
                    expect_type = false;
                    in_type = false;
                    ready = true;
                }
                if in_tag_name {
                    in_tag_name = false;
                    ready = true;
                }
                prev_space = true;
            }
            _ => {
                if expect_type {
                    in_type = true;
                }
                if matches!(mode, NeedsSplitAfter::TagName) && !ready {
                    let rest = text.get(byte_idx..).unwrap_or("");
                    if (!seen_tag_kw && (prev_space || i == 0)) && rest.starts_with(words::TAG) {
                        let after = rest.get(words::TAG.len()..).unwrap_or("");
                        if after.starts_with([' ', '\t']) {
                            seen_tag_kw = true;
                        }
                    } else if seen_tag_kw && prev_space {
                        in_tag_name = true;
                    }
                }
                prev_space = false;
            }
        }
        col = col.saturating_add(1);
        i = i.saturating_add(1);
    }

    (text, None)
}

fn parse_raw_needs_clause(raw: &str, origin: Pos) -> Read<NeedsClause> {
    parse_raw_keyword_needs_clause(raw, origin, words::NEEDS)
}

fn parse_raw_keyword_needs_clause(raw: &str, origin: Pos, keyword: &str) -> Read<NeedsClause> {
    let Some(after) = raw.strip_prefix(keyword) else {
        return Ok(NeedsClause::default());
    };
    let word_end = Pos { line: origin.line, column: origin.column.saturating_add(keyword.len() as u32) };
    if after.trim().is_empty() {
        return Err(Refused::new(
            SYNTAX_EXPECTED,
            Span::new(origin, word_end),
            "expected a capability name (for example `ui`, `drafts.read`, or `draft`)",
        ));
    }
    let items = parse_raw_needs_items(after, word_end)?;
    let end = items.last().map_or(word_end, |item| item.span.end);
    Ok(NeedsClause { span: Some(Span::new(origin, end)), items })
}

/// Reads an inline `<keyword> <cap>, ...` clause starting at `cursor`'s
/// current position in `line.text`, stopping before any whitespace-separated
/// word in `stop_words` (or end of line), and advances `cursor` past it.
fn read_inline_needs(cursor: &mut Cursor, line: &Line, keyword: &str, stop_words: &[&str]) -> Read<NeedsClause> {
    let start_pos = cursor.here();
    let mut cur_line = line.start.line;
    let mut cur_col = line.start.column;
    let mut start_byte: Option<usize> = None;
    for (byte_idx, ch) in line.text.char_indices() {
        if cur_line == start_pos.line && cur_col == start_pos.column {
            start_byte = Some(byte_idx);
            break;
        }
        if ch == '\n' {
            cur_line = cur_line.saturating_add(1);
            cur_col = 1;
        } else {
            cur_col = cur_col.saturating_add(1);
        }
    }
    let Some(start_byte) = start_byte else {
        return Err(cursor.expected(SYNTAX_EXPECTED, &format!("`{keyword}`")));
    };
    let slice = line.text.get(start_byte..).unwrap_or("");
    let kw_bytes = keyword.len();
    let mut end_byte = slice.len();
    let mut end_pos = Pos {
        line: start_pos.line,
        column: start_pos.column.saturating_add(slice.chars().count() as u32),
    };
    if !stop_words.is_empty() && slice.len() > kw_bytes {
        let mut prev_ws = false;
        let mut col = start_pos.column;
        let mut scan_line = start_pos.line;
        for (rel_byte, ch) in slice.char_indices() {
            if rel_byte >= kw_bytes && prev_ws && !matches!(ch, ' ' | '\t') {
                let tail = slice.get(rel_byte..).unwrap_or("");
                let matched_stop = stop_words.iter().any(|stop| {
                    tail.strip_prefix(stop).is_some_and(|after| {
                        after.is_empty() || after.starts_with([' ', '\t', '=', '\n'])
                    })
                });
                if matched_stop {
                    end_byte = rel_byte;
                    end_pos = Pos { line: scan_line, column: col };
                    break;
                }
            }
            if ch == '\n' {
                scan_line = scan_line.saturating_add(1);
                col = 1;
                prev_ws = true;
            } else {
                prev_ws = matches!(ch, ' ' | '\t');
                col = col.saturating_add(1);
            }
        }
    }
    let raw = slice.get(..end_byte).unwrap_or("").trim_end_matches([' ', '\t']);
    let clause = parse_raw_keyword_needs_clause(raw, start_pos, keyword)?;
    cursor.skip_before(end_pos);
    Ok(clause)
}

fn parse_raw_needs_items(raw: &str, origin: Pos) -> Read<Vec<Need>> {
    let mut items = Vec::new();
    let mut chunk_start_byte = 0usize;
    let mut chunk_start_col = origin.column;
    let mut col = origin.column;

    let finish_chunk = |chunk: &str, start_col: u32, empty_span: Span| -> Read<Need> {
        let lead_trimmed = chunk.trim_start_matches([' ', '\t']);
        let lead_ws = chunk.chars().count().saturating_sub(lead_trimmed.chars().count()) as u32;
        let trimmed = lead_trimmed.trim_end_matches([' ', '\t']);
        let item_start = Pos { line: origin.line, column: start_col.saturating_add(lead_ws) };
        if trimmed.is_empty() {
            return Err(Refused::new(
                SYNTAX_EXPECTED,
                empty_span,
                "expected a capability name (for example `drafts.read` or `draft`)",
            ));
        }
        if let Some(ws_idx) = trimmed.find([' ', '\t']) {
            let after_ws = trimmed.get(ws_idx..).unwrap_or("");
            let next_word = after_ws.trim_start_matches([' ', '\t']);
            let offset = trimmed.chars().count().saturating_sub(next_word.chars().count()) as u32;
            let err_start = Pos { line: origin.line, column: item_start.column.saturating_add(offset) };
            let err_end = Pos {
                line: origin.line,
                column: err_start.column.saturating_add(next_word.chars().count() as u32),
            };
            return Err(Refused::new(
                SYNTAX_EXPECTED,
                Span::new(err_start, err_end),
                "expected `,` or the end of the line",
            ));
        }
        let item_end = Pos {
            line: origin.line,
            column: item_start.column.saturating_add(trimmed.chars().count() as u32),
        };
        Ok(Need { span: Span::new(item_start, item_end), pattern: trimmed.to_owned() })
    };

    for (byte_idx, ch) in raw.char_indices() {
        if ch == ',' {
            let chunk = raw.get(chunk_start_byte..byte_idx).unwrap_or("");
            let comma_span = Span::new(
                Pos { line: origin.line, column: col },
                Pos { line: origin.line, column: col.saturating_add(1) },
            );
            items.push(finish_chunk(chunk, chunk_start_col, comma_span)?);
            chunk_start_byte = byte_idx.saturating_add(1);
            chunk_start_col = col.saturating_add(1);
        }
        col = col.saturating_add(1);
    }
    let last_chunk = raw.get(chunk_start_byte..).unwrap_or("");
    let last_empty_span = if chunk_start_byte > 0 {
        Span::new(
            Pos { line: origin.line, column: chunk_start_col.saturating_sub(1) },
            Pos { line: origin.line, column: chunk_start_col },
        )
    } else {
        Span::new(
            Pos { line: origin.line, column: origin.column.saturating_sub(1).max(1) },
            Pos { line: origin.line, column: origin.column.max(2) },
        )
    };
    items.push(finish_chunk(last_chunk, chunk_start_col, last_empty_span)?);
    Ok(items)
}

fn is_indented_needs_line(line: &Line) -> bool {
    let Some(rest) = line.text.strip_prefix(words::NEEDS) else {
        return false;
    };
    if rest.is_empty() {
        return !line.children.is_empty();
    }
    if !rest.starts_with([' ', '\t']) {
        return false;
    }
    let after = rest.trim_start_matches([' ', '\t']);
    if after.is_empty() {
        return !line.children.is_empty();
    }
    if let Some(after_open) = after.strip_prefix('<') {
        let mut chars = after_open.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !(first.is_ascii_alphabetic() || first == '_') {
            return false;
        }
        for ch in chars {
            if ch == '>' {
                return true;
            }
            if !(ch.is_ascii_alphanumeric() || ch == '_') {
                return false;
            }
        }
        return false;
    }
    let first = after.chars().next();
    if !first.is_some_and(|c| c.is_ascii_alphabetic() || c == '_') {
        return false;
    }
    let token_end = after
        .find([' ', '\t', ','])
        .unwrap_or(after.len());
    let token = after.get(..token_end).unwrap_or("");
    let ends_with_comma = after.as_bytes().get(token_end) == Some(&b',');
    if !ends_with_comma && matches!(token, words::AND | words::OR | words::IN) {
        return false;
    }
    true
}

fn read_indented_needs(line: &Line) -> Read<NeedsClause> {
    let clause_start = line.start;
    let Some(after) = line.text.strip_prefix(words::NEEDS) else {
        return Err(Refused::new(SYNTAX_EXPECTED, line.own(), format!("expected `{}`", words::NEEDS)));
    };
    if !after.trim().is_empty() {
        let clause = parse_raw_needs_clause(&line.text, clause_start)?;
        childless(line, &format!("a `{}` line", words::NEEDS))?;
        return Ok(clause);
    }
    if line.children.is_empty() {
        return Err(Refused::new(
            SYNTAX_NOTHING_BENEATH,
            line.own(),
            format!("expected at least one capability listed after `{}` or indented beneath it", words::NEEDS),
        ));
    }
    let mut items = Vec::new();
    for child in &line.children {
        childless(child, &format!("a capability under `{}`", words::NEEDS))?;
        items.extend(parse_raw_needs_items(&child.text, child.start)?);
    }
    Ok(NeedsClause { span: Some(line.block()), items })
}

/// `resource [side] name: Type [needs ...]`: a value a host hands in, at the
/// top of a file or, refused by the checker, in a component.
fn handed_in(mut cursor: Cursor, line: &Line, inline_needs: NeedsClause) -> Read<Resource> {
    cursor.expect_word(words::RESOURCE)?;
    persist_before_name(&cursor, PERSIST_RESOURCE)?;
    let place = if cursor.name_follows() && words::SIDES.iter().any(|(side, _)| cursor.is_word(side)) { Some(cursor.side()?) } else { None };
    persist_before_name(&cursor, PERSIST_RESOURCE)?;
    let name = cursor.name("the resource's name")?;
    cursor.expect(words::COLON)?;
    let is = cursor.a_type()?;
    // `retry=`, `transient`, which only a resource that asks a source takes,
    // and `persist`, which only a state takes: read, for the checker to refuse.
    let mut retry = if cursor.is_word(words::RETRY) { Some(retry_clause(&mut cursor)?) } else { None };
    let (transient, persist) = last_words(&mut cursor)?;
    if retry.is_none() && cursor.is_word(words::RETRY) {
        retry = Some(retry_clause(&mut cursor)?);
    }
    persist_last(&cursor, &persist, PERSIST_RESOURCE)?;
    let mut needs = inline_needs;
    cursor.finish()?;
    if let [only] = line.children.as_slice()
        && first_word(only).as_deref() == Some(words::NEEDS)
    {
        if !needs.is_empty() {
            return Err(Refused::new(
                SYNTAX_TWICE,
                only.own(),
                format!("`{}` is written twice: put it either on the header line or indented beneath it", words::NEEDS),
            ));
        }
        needs = read_indented_needs(only)?;
    } else {
        childless(line, &format!("a `{}`", words::RESOURCE))?;
    }
    Ok(Resource { span: line.block(), place, name, is, retry, transient, persist, needs, comments: noted(line) })
}

/// The words last on a `resource`'s line, in any order: `transient`, once,
/// and each `persist`, where each is written.
fn last_words(cursor: &mut Cursor) -> Read<(Option<Span>, Vec<Span>)> {
    let mut transient = None;
    let mut persist = Vec::new();
    loop {
        let at = cursor.here();
        if transient.is_none() && cursor.eat_word(words::TRANSIENT) {
            transient = Some(cursor.since(at));
        } else if cursor.eat_word(words::PERSIST) {
            persist.push(cursor.since(at));
        } else {
            return Ok((transient, persist));
        }
    }
}

/// `state name[: Type] = value [persist]`. `persist` is read last on the
/// line, after a value written there; anywhere else on the line or beneath
/// it, it is refused at the word ([`persist_refused`]).
fn state(mut cursor: Cursor, line: &Line) -> Read<State> {
    cursor.expect_word(words::STATE)?;
    persist_before_name(&cursor, PERSIST_PLACE)?;
    let name = cursor.name("the state's name")?;
    let is = if cursor.eat(words::COLON) { Some(cursor.a_type()?) } else { None };
    cursor.expect(words::EQUALS)?;
    let (value, beneath, persist) = persisted_value(cursor, line, PERSIST_PLACE)?;
    let mut comments = noted(line);
    comments.extend(beneath);
    Ok(State { span: line.block(), name, is, value, persist, comments })
}

/// What follows `=` on a `state` or a `derive` ([`value`]), and each
/// `persist` written last on the line after a value written there. The
/// word anywhere else it can be met here is refused at it with `kind`: as
/// the value itself, before a value written on the line or alone on a line
/// whose value is beneath it; or with more written after it.
fn persisted_value(mut cursor: Cursor, line: &Line, kind: Kind) -> Read<(Expr, Vec<Comment>, Vec<Span>)> {
    if cursor.done() {
        let (value, beneath) = value(cursor, line)?;
        return Ok((value, beneath, Vec::new()));
    }
    let value = cursor.expression()?;
    // A value named `persist` (an enum's, say) may itself be marked:
    // `= persist persist` is that value, then the word.
    let named = matches!(&value.kind, ExprKind::Name(name) if name == words::PERSIST);
    if named && !cursor.is_word(words::PERSIST) && (!cursor.done() || !line.children.is_empty()) {
        let place = if cursor.done() { Met::Beneath } else { Met::Before };
        return Err(Refused::new(kind, value.span, persist_said(kind, place)));
    }
    let mut persist = Vec::new();
    loop {
        let at = cursor.here();
        if !cursor.eat_word(words::PERSIST) {
            break;
        }
        persist.push(cursor.since(at));
    }
    persist_last(&cursor, &persist, kind)?;
    cursor.finish()?;
    childless(line, "a value that is written on its line")?;
    Ok((value, Vec::new(), persist))
}

/// Where `persist` was met where a line cannot carry it.
#[derive(Clone, Copy)]
enum Met {
    /// Before the name the line declares.
    BeforeName,
    /// Before the value.
    Before,
    /// On a line whose value is written beneath it, or on that value.
    Beneath,
    /// With more written after it on the line.
    NotLast,
}

/// What a refusal of `persist` met where a line cannot carry it says, by
/// the line's kind: a `state`'s (`persist.place`), a `derive`'s or a
/// `resource`'s.
fn persist_said(kind: Kind, met: Met) -> String {
    let persist = words::PERSIST;
    if kind.id == PERSIST_DERIVE.id {
        return format!("`{persist}` is written on a `{}`, which has nothing of its own to save", words::DERIVE);
    }
    if kind.id == PERSIST_RESOURCE.id {
        return format!("`{persist}` is written on a `{}`, whose value comes from a source or a host", words::RESOURCE);
    }
    match met {
        Met::BeforeName => format!("`{persist}` is written before the state's name"),
        Met::Before => format!("`{persist}` is written before the state's value"),
        Met::Beneath => format!("`{persist}` is written on a state whose value is on the line beneath"),
        Met::NotLast => format!("more is written after `{persist}`, which ends a state's line"),
    }
}

/// Refuses `persist` written straight after the word that starts a line,
/// before the name it declares (`state persist goal = ""`), with `kind`.
fn persist_before_name(cursor: &Cursor, kind: Kind) -> Read<()> {
    if cursor.is_word(words::PERSIST) && cursor.name_follows() {
        return Err(Refused::new(kind, cursor.wrong(), persist_said(kind, Met::BeforeName)));
    }
    Ok(())
}

/// Refuses the first of the `persist` words read last on a line when more
/// is written after them, with `kind`.
fn persist_last(cursor: &Cursor, persist: &[Span], kind: Kind) -> Read<()> {
    match persist.first() {
        Some(first) if !cursor.done() => Err(Refused::new(kind, *first, persist_said(kind, Met::NotLast))),
        _ => Ok(()),
    }
}

/// A refusal of a `state`, `derive` or `resource` line at the word
/// `persist`, on the line or on a line beneath it, as `kind`: the word met
/// where the line cannot carry it, so it is never read and dropped. Any
/// other refusal is as it was. Looks at each line beneath once.
fn persist_refused(line: &Line, refused: Box<Refused>, kind: Kind) -> Box<Refused> {
    if refused.id == kind.id {
        return refused;
    }
    let at = refused.at;
    let met = |text: &Line| start(text).is_ok_and(|cursor| cursor.word_at(words::PERSIST, at));
    if met(line) {
        return Refused::new(kind, at, persist_said(kind, Met::Before));
    }
    let mut lines: Vec<&Line> = line.children.iter().collect();
    while let Some(below) = lines.pop() {
        if met(below) {
            return Refused::new(kind, at, persist_said(kind, Met::Beneath));
        }
        lines.extend(below.children.iter());
    }
    refused
}

/// Whether `line` is a send into a mutation, `send bought = …`: `send`,
/// a name, then `=`.
fn sends_into(line: &Line) -> bool {
    let mut salvage = Salvage::new(line);
    salvage.name().is_some() && salvage.name().is_some() && salvage.eat(words::EQUALS)
}

/// Whether a line's first word starts what may stand at the top of a
/// file: a declaration of the top ([`TOP`]) or a test.
fn starts_top(word: &str) -> bool {
    TOP.contains(&word) || word == words::TEST || word == words::EXPORT
}

/// Whether a line is written as a field, `name: …`: a name, then `:`,
/// whatever the name is and whatever follows.
fn written_as_field(line: &Line) -> bool {
    let mut salvage = Salvage::new(line);
    salvage.name().is_some() && salvage.eat(words::COLON)
}

/// What a declaration of the top written a level too deep among the
/// lines of a block leaves, refused with `id` ([`broken`]): `lines[start]`
/// read with the lines after it, up to `end`, beneath its own as its
/// block. Each line is copied once, as the blocks so read never overlap.
fn deeper_top(lines: &[Line], start: usize, end: usize, id: &str) -> Option<Broken> {
    let line = lines.get(start)?;
    let after = lines.get(start.saturating_add(1)..end).unwrap_or_default();
    let children = line.children.iter().chain(after).cloned().collect();
    let held = Line { start: line.start, end: line.end, text: line.text.clone(), children, comments: Vec::new(), displaced: line.displaced };
    Some(broken(&held, id))
}

/// Whether `text`, past what the tokens skip, starts a declaration: of
/// the language, or of another.
fn declares(text: &str) -> bool {
    let rest = past_skipped(text);
    let word = leading_name(rest);
    if word == words::EXPORT {
        let after = past_skipped(rest.get(word.len()..).unwrap_or_default());
        return declares(after);
    }
    if word == words::EVENT {
        return declares_event(text);
    }
    TOP.contains(&word) || member_word(word) || foreign::names_declaration(text)
}

/// Whether `text`, past what the tokens skip, starts `event` and a side:
/// the declaration of an event, where `event "started"` is a step of a
/// test and `event(…)` a call on a line of an action.
fn declares_event(text: &str) -> bool {
    let rest = past_skipped(text);
    let word = leading_name(rest);
    if word != words::EVENT {
        return false;
    }
    let after = past_skipped(rest.get(word.len()..).unwrap_or_default());
    let side = leading_name(after);
    words::SIDES.iter().any(|(name, _)| *name == side)
}

/// Whether `text`, past what the tokens skip, starts `on` and a name: a
/// line that hears an event, where `on: boolean` is a field.
fn hears(text: &str) -> bool {
    let rest = past_skipped(text);
    let word = leading_name(rest);
    word == words::ON && !leading_name(past_skipped(rest.get(word.len()..).unwrap_or_default())).is_empty()
}

/// What a refusal on a line of a declaration or a member the reader kept
/// leaves ([`account`]): the lines beneath it, read for what they may
/// declare ([`beneath`]). A line beneath that starts a declaration
/// (`action leave`, or `component App`, indented a level too deep) may
/// declare a name, or be a component; one that starts none declares
/// nothing. It covers the declaration's lines, so each declaration or
/// member is walked once.
fn nested(line: &Line) -> Broken {
    let mut names = Vec::new();
    let sure = beneath(line, false, &mut names);
    let component = holds_component(line);
    Broken { span: line.block(), names, more: !sure, component, brought: false }
}

/// The words that start a declaration of no name.
const NOTHING_NAMED: &[&str] = &[words::VIEW, words::ON, words::TEST, words::TAKE, words::PREVIEW, words::PERSON, words::THEME, words::FONT, words::GOAL];

fn names_segment(word: &str) -> bool {
    word == words::SEGMENT || word == words::IN_SEGMENT
}

/// `goal "$purchase_completed" within 14d` at the top of the root file.
///
/// Also reads common mistakes (segment spellings, the removed `goal(...)`
/// call form, missing `within`, negative or fractional durations) so the
/// checker can refuse each with its own id and fix.
fn goal_line(mut cursor: Cursor, line: &Line) -> Read<Goal> {
    let at = cursor.here();
    cursor.expect_word(words::GOAL)?;
    let word = cursor.since(at);
    if cursor.is_mark(words::OPEN) {
        let is_segment = cursor.has_name(names_segment);
        while !cursor.done() {
            cursor.skip_one();
        }
        childless(line, &format!("a `{}` line", words::GOAL))?;
        let target = if is_segment { GoalTarget::Segment(line.own()) } else { GoalTarget::Call(line.own()) };
        return Ok(Goal { span: line.block(), word, target, within: None, comments: noted(line) });
    }
    if cursor.first_name().is_some_and(names_segment) {
        while !cursor.done() {
            cursor.skip_one();
        }
        childless(line, &format!("a `{}` line", words::GOAL))?;
        return Ok(Goal { span: line.block(), word, target: GoalTarget::Segment(line.own()), within: None, comments: noted(line) });
    }
    let event = cursor.text("the goal's event name in quotes, as `\"$purchase_completed\"`")?;
    if cursor.has_name(names_segment) {
        while !cursor.done() {
            cursor.skip_one();
        }
        childless(line, &format!("a `{}` line", words::GOAL))?;
        return Ok(Goal { span: line.block(), word, target: GoalTarget::Segment(line.own()), within: None, comments: noted(line) });
    }
    let within = if cursor.done() {
        None
    } else if cursor.eat_word(words::WITHIN) {
        if cursor.done() {
            Some(GoalLimit { span: line.own(), within: true, kind: GoalLimitKind::Missing })
        } else if cursor.eat(words::EQUALS) {
            let eq_start = cursor.here();
            while !cursor.done() {
                cursor.skip_one();
            }
            let _ = eq_start;
            Some(GoalLimit { span: line.own(), within: true, kind: GoalLimitKind::Missing })
        } else if cursor.is_mark(words::MINUS) {
            let neg_start = cursor.here();
            while !cursor.done() {
                cursor.skip_one();
            }
            Some(GoalLimit { span: Span::new(neg_start, line.own().end), within: true, kind: GoalLimitKind::Negative })
        } else {
            let (span, kind) = cursor.goal_limit("a length of time, as `14d`")?;
            cursor.finish()?;
            Some(GoalLimit { span, within: true, kind })
        }
    } else {
        let missing_start = cursor.here();
        while !cursor.done() {
            cursor.skip_one();
        }
        Some(GoalLimit { span: Span::new(missing_start, line.own().end), within: false, kind: GoalLimitKind::Missing })
    };
    childless(line, &format!("a `{}` line", words::GOAL))?;
    Ok(Goal { span: line.block(), word, target: GoalTarget::Event(event), within, comments: noted(line) })
}

/// Whether a line is all its own: it is where it was written, and carries
/// nothing over from the lines beneath it.
fn whole(line: &Line) -> bool {
    !line.displaced && !line.text.contains('\n')
}

/// Whether a line beneath `line`, at any depth, or a line it carries on
/// over, starts `component` or a form of another language's component.
/// Looks at the first words of each once.
fn holds_component(line: &Line) -> bool {
    if line.text.split('\n').skip(1).any(starts_component) {
        return true;
    }
    let mut beneath: Vec<&Line> = line.children.iter().collect();
    while let Some(child) = beneath.pop() {
        if child.text.split('\n').any(starts_component) {
            return true;
        }
        beneath.extend(child.children.iter());
    }
    false
}

/// Whether `text`, past what the tokens skip, starts `component`, or a
/// form of another language's component.
fn starts_component(text: &str) -> bool {
    let rest = past_skipped(text);
    let word = leading_name(rest);
    if word == words::EXPORT {
        let after = past_skipped(rest.get(word.len()..).unwrap_or_default());
        return leading_name(after) == words::COMPONENT;
    }
    word == words::COMPONENT || foreign::names_component(text)
}

/// The name a line of `props` (`field`) or of `routes` starts with, and
/// whether that is surely all it declares: it is all its own ([`whole`]),
/// the name is followed as its grammar has it (a field's `:`, a row's
/// component), and what is beneath it is nothing (a field) or a row's
/// attribute lines.
fn first_of(line: &Line, field: bool) -> (Option<Name>, bool) {
    let mut salvage = Salvage::new(line);
    let first = salvage.name();
    // A row is its name, the component that fills it, then its props, how
    // it is presented, or nothing; a line led by a word of the language is
    // not surely one.
    let keyword = first.as_ref().is_some_and(|name| TOP.contains(&name.text.as_str()) || member_word(&name.text));
    let follows = if field {
        salvage.eat(words::COLON)
    } else {
        !keyword && salvage.name().is_some() && (salvage.ends() || salvage.eat(words::OPEN) || salvage.name().is_some())
    };
    let beneath = if field {
        line.children.is_empty()
    } else {
        line.children.iter().all(|child| whole(child) && child.children.is_empty() && starts_attribute(child))
    };
    let sure = first.is_some() && follows && beneath && whole(line);
    (first, sure)
}

/// What a refused line of a `theme` leaves behind: the token's name it
/// starts with, which is all a token's line declares, and the name each
/// line beneath it starts with (tokens written a level too deep). A line
/// that starts with no name, or with a word of the language, may have
/// declared any. One that starts `component`, or holds a line that does,
/// may have been a component written a level too deep.
fn broken_token(line: &Line) -> Broken {
    let mut names = Vec::new();
    let mut more = false;
    let mut lines = vec![line];
    while let Some(next) = lines.pop() {
        match Salvage::new(next).name() {
            Some(name) if !TOP.contains(&name.text.as_str()) && !member_word(&name.text) => names.push(name),
            _ => more = true,
        }
        lines.extend(next.children.iter());
    }
    let component = starts_component(&line.text) || holds_component(line);
    Broken { span: line.block(), more, names, component, brought: false }
}

/// What a refused line of `props` (`field`) or `routes` leaves behind: the
/// name it starts with, which is the field's or the route's, and whether
/// it may have declared any other ([`first_of`]).
fn broken_first(line: &Line, field: bool) -> Broken {
    let (first, sure) = first_of(line, field);
    Broken { span: line.block(), more: !sure, names: first.into_iter().collect(), component: false, brought: false }
}

/// The names written on the first line of a line the reader refused, read
/// one after another past what the tokens skip, by the one rule for where
/// a name ends. It goes forward only, and counts the columns of the text
/// it passes as it passes it, so reading all of a line's names looks at
/// each character once.
struct Salvage<'l> {
    line: &'l Line,
    /// The byte of the line's text it has got to.
    at: usize,
    /// The column of that byte.
    column: u32,
}

impl<'l> Salvage<'l> {
    fn new(line: &'l Line) -> Self {
        Self { line, at: 0, column: line.start.column }
    }

    /// Passes what the tokens skip, on the first line: `false` at its end.
    fn skip(&mut self) -> bool {
        let rest = self.line.text.get(self.at..).unwrap_or_default();
        let gap = rest.get(..rest.len().saturating_sub(past_skipped(rest).len())).unwrap_or_default();
        if gap.contains('\n') {
            return false;
        }
        self.at = self.at.saturating_add(gap.len());
        self.column = self.column.saturating_add(crate::syntax::count(gap));
        true
    }

    /// The next name, when the next thing written on the first line is one.
    fn name(&mut self) -> Option<Name> {
        if !self.skip() {
            return None;
        }
        let word = leading_name(self.line.text.get(self.at..).unwrap_or_default());
        if word.is_empty() {
            return None;
        }
        let start = crate::syntax::Pos::new(self.line.start.line, self.column);
        let length = crate::syntax::count(word);
        self.at = self.at.saturating_add(word.len());
        self.column = self.column.saturating_add(length);
        Some(Name { text: word.to_string(), span: crate::syntax::along(start, length) })
    }

    /// Whether nothing more is written on the first line.
    fn ends(&self) -> bool {
        let rest = self.line.text.get(self.at..).unwrap_or_default();
        let past = past_skipped(rest);
        let gap = rest.get(..rest.len().saturating_sub(past.len())).unwrap_or_default();
        gap.contains('\n') || past.is_empty() || past.starts_with('\n')
    }

    /// Passes `mark` when it is the next thing written on the first line.
    fn eat(&mut self, mark: &str) -> bool {
        if !self.skip() || !self.line.text.get(self.at..).unwrap_or_default().starts_with(mark) {
            return false;
        }
        self.at = self.at.saturating_add(mark.len());
        self.column = self.column.saturating_add(crate::syntax::count(mark));
        true
    }
}

/// `fn name(parameters): Type = value`. A `fn` is worked out from its
/// body: one with nothing after its signature, or anything there but
/// `=`, is refused at `fn` (`fn.no_body`), and what follows the signature
/// is not read.
fn function(mut cursor: Cursor, line: &Line) -> Read<Function> {
    let at = cursor.wrong();
    cursor.expect_word(words::FN)?;
    let name = cursor.name("the function's name")?;
    let parameters = cursor.parameters((&line.text, line.start))?;
    cursor.expect(words::COLON)?;
    let returns = cursor.a_type()?;
    let span = line.block();
    if !cursor.eat(words::EQUALS) {
        return Err(no_body(line, at, &name, &parameters, &returns));
    }
    let (body, beneath) = value(cursor, line)?;
    let mut comments = noted(line);
    comments.extend(beneath);
    Ok(Function { span, name, parameters, returns, body, comments })
}

/// The refusal of a `fn` with no body, at `at`, its `fn`: the fix writes
/// a body on its own signature, or the line a host answers, on the
/// server's side, with the read of it: a `source` read in the root for one
/// that takes parameters, the handed-in `resource` for one that takes
/// none. Built from the signature as written on the line, once, so it is
/// linear in the line.
fn no_body(line: &Line, at: Span, name: &crate::syntax::Name, parameters: &[crate::syntax::Parameter], returns: &crate::syntax::Type) -> Box<Refused> {
    let fn_word = words::FN;
    let text = line.text.trim_end();
    let column = |pos: Pos| usize::try_from(pos.column.saturating_sub(line.start.column)).ok();
    // The parameters and type as written: `(code: string)` and `number`.
    let chars: Vec<char> = text.chars().collect();
    let slice = |from: Pos, to: Pos| match (from.line == line.start.line && to.line == line.start.line, column(from), column(to)) {
        (true, Some(from), Some(to)) => chars.get(from..to).map(|part| part.iter().collect::<String>()),
        _ => None,
    };
    // Parameters written over several lines are not copied out: the fix
    // stands `(…)` for them.
    let signature = match slice(name.span.end, returns.span.start) {
        Some(written) => written.trim_end().trim_end_matches(words::COLON).trim_end().to_string(),
        None => format!("{}{}{}", words::OPEN, words::REST, words::CLOSE),
    };
    let answer = slice(returns.span.start, returns.span.end).unwrap_or_else(|| words::REST.to_string());
    let name = name.text.as_str();
    let message = format!("`{fn_word} {name}` has no body, and a `{fn_word}` is worked out from its body: what a host answers is a `{}`", words::SOURCE);
    let body = format!("give it a body, `{fn_word} {name}{signature}: {answer} {} {}`", words::EQUALS, words::REST);
    let host = if parameters.is_empty() {
        format!(
            "write `{resource} {name}: {answer}  {needs} {server}` (`{needs} {client}` when the app answers it) and read `{name}` in place of `{name}{}{}`",
            words::OPEN,
            words::CLOSE,
            resource = words::RESOURCE,
            needs = words::NEEDS,
            server = words::SERVER,
            client = words::CLIENT,
        )
    } else {
        let mut call = format!("{name}{}", words::OPEN);
        for (index, parameter) in parameters.iter().enumerate() { // unmetered: the reader's work, linear in the line
            if index > 0 {
                call.push_str(words::COMMA);
                call.push(' ');
            }
            call.push_str(&parameter.name.text);
            call.push_str(words::EQUALS);
            call.push_str(words::REST);
        }
        call.push_str(words::CLOSE);
        format!(
            "write `{source} {name}{signature}: {answer}  {needs} {server}` (`{needs} {client}` when the app answers it) and read it in the root: `{resource} {name}_now {} {call}`",
            words::EQUALS,
            source = words::SOURCE,
            needs = words::NEEDS,
            server = words::SERVER,
            client = words::CLIENT,
            resource = words::RESOURCE,
        )
    };
    let fix = crate::refusals::Remedy::one_of(crate::refusals::Written::FnNoBody, "", &[body, host], ".");
    Box::new(Refused { id: FN_NO_BODY.id, at, message, fix, write: None })
}

/// `enum Name a b c`, at the top of a file or in a component, refused
/// over its `enum` (`enum.declaration`): there is no `enum` declaration,
/// and a set of values is written where it is used, `enum<"a", "b">`.
/// When the line's values, on it and on the lines beneath it, each read
/// as a name or quoted text and none repeats, the fix shows that type;
/// otherwise it is the rule's own. It has no edit: the places that hold
/// one of the values are elsewhere.
fn enum_declared(mut cursor: Cursor, line: &Line) -> Box<Refused> {
    let at = cursor.wrong();
    let written = (|| {
        cursor.expect_word(words::ENUM).ok()?;
        cursor.name("the enum's name").ok()?;
        let mut values = Vec::new();
        let mut read = |cursor: &mut Cursor| -> Option<()> {
            while !cursor.done() { // unmetered: the tokens of one line
                values.push(if cursor.at_text() { cursor.text("a value").ok()?.text } else { cursor.name("a value").ok()?.text });
            }
            Some(())
        };
        read(&mut cursor)?;
        for child in &line.children { // unmetered: the lines beneath one line, each read once
            if !child.children.is_empty() {
                return None;
            }
            read(&mut start(child).ok()?)?;
        }
        let mut seen: crate::hashed::HashSet<&str> = crate::hashed::HashSet::new();
        if values.is_empty() || !values.iter().all(|value| seen.insert(value.as_str())) { // unmetered: as above
            return None;
        }
        crate::expr::enum_written(values.iter().map(String::as_str))
    })();
    let message = format!(
        "there is no `{enum_}` declaration: a set of values is written where it is used, each quoted inside `{enum_}{}` and `{}`",
        words::ENUM_OPEN,
        words::ENUM_CLOSE,
        enum_ = words::ENUM,
    );
    let fix = match written {
        Some(written) => crate::refusals::Remedy::written(
            crate::refusals::Written::EnumDeclaration,
            format!("Write `{written}` as the type of each place that holds one of these values, and remove this line."),
        ),
        None => ENUM_DECLARATION.remedy(),
    };
    Box::new(Refused { id: ENUM_DECLARATION.id, at, message, fix, write: None })
}

/// `derive name = value`, and `persist` read where a `state` takes it, for
/// the checker to refuse.
fn derive(mut cursor: Cursor, line: &Line) -> Read<Derive> {
    cursor.expect_word(words::DERIVE)?;
    persist_before_name(&cursor, PERSIST_DERIVE)?;
    let name = cursor.name("the name of the derived value")?;
    cursor.expect(words::EQUALS)?;
    let (value, beneath, persist) = persisted_value(cursor, line, PERSIST_DERIVE)?;
    let mut comments = noted(line);
    comments.extend(beneath);
    Ok(Derive { span: line.block(), name, value, persist, comments })
}

/// The line beneath a task: its schedule, `after(6h, give_up)`,
/// `after(next 18:00, mark_ready)`, `every(1h, check)`,
/// `change(show_offer)` or `change(once(begin))`. `already` is the
/// schedule a line above it read. Whether a task may write `once` is the
/// checker's to say.
fn schedule_line(already: Option<&Schedule>, line: &Line) -> Read<Schedule> {
    let mut cursor = start(line)?;
    let word = cursor.first_name().unwrap_or_default().to_string();
    let forms: Vec<String> = words::SCHEDULES.iter().map(|schedule| format!("{schedule}(…)")).collect();
    let forms: Vec<&str> = forms.iter().map(String::as_str).collect();
    let schedules = words::either(&forms);
    if !words::SCHEDULES.contains(&word.as_str()) {
        return Err(Refused::new(TASK_SCHEDULE, line.own(), format!("expected a schedule beneath the task: {schedules}")));
    }
    cursor.expect_word(&word)?;
    cursor.expect(words::OPEN)?;
    let runs = match word.as_str() {
        words::AFTER => {
            let runs = if cursor.is_word(words::NEXT) {
                let start = cursor.here();
                cursor.expect_word(words::NEXT)?;
                let time = cursor.time_of_day("a time of day: `18:00`")?;
                Runs::AfterNext { span: cursor.since(start), time }
            } else {
                let what = format!("a length of time, `6h`, or `{}` and a time of day, `{} 18:00`", words::NEXT, words::NEXT);
                Runs::After(length(&mut cursor, &what)?)
            };
            cursor.expect(words::COMMA)?;
            runs
        }
        words::EVERY => {
            if cursor.is_word(words::NEXT) {
                let start = cursor.here();
                cursor.expect_word(words::NEXT)?;
                let _ = cursor.time_of_day("a time of day: `18:00`")?;
                let message = format!("`{}` takes a length of time, and this is a time of day", words::EVERY);
                return Err(Refused::new(TASK_EVERY_TIME, cursor.since(start), message));
            }
            let runs = Runs::Every(length(&mut cursor, "a length of time: `1h`")?);
            cursor.expect(words::COMMA)?;
            runs
        }
        _ => Runs::Change,
    };
    let written = cursor.expression()?;
    cursor.expect(words::CLOSE)?;
    let within = if cursor.eat_word(words::WITHIN) {
        Some(length(&mut cursor, "a length of time: `6h`")?)
    } else {
        None
    };
    let otherwise = if cursor.eat_word(words::ELSE) {
        Some(cursor.name("the fallback action to run when the `within` window expires")?)
    } else {
        None
    };
    cursor.finish()?;
    childless(line, "a task's schedule")?;
    if already.is_some() {
        let message = "a task has one schedule, and this one has a schedule above this line: write a second task for a second schedule".to_string();
        return Err(Refused::new(TASK_SCHEDULE, line.own(), message));
    }
    let once = match runs {
        Runs::Change => once_on_task(&written)?,
        _ => None,
    };
    let (action, once) = match once {
        Some((action, word)) => (action, Some(word)),
        None => (written, None),
    };
    Ok(Schedule { span: line.own(), runs, action, once, within, otherwise })
}

/// `change(once(begin))`: the action inside `once`, and the word's span;
/// none when the action is not written inside `once`. On a task `once`
/// takes the action alone; `per=` there is `once.task_per`.
fn once_on_task(written: &Expr) -> Read<Option<(Expr, Span)>> {
    let ExprKind::Call { name, arguments } = &written.kind else {
        return Ok(None);
    };
    if name.text != words::ONCE {
        return Ok(None);
    }
    match arguments.as_slice() {
        [action] if action.name.is_none() => Ok(Some((action.value.clone(), name.span))),
        [action, per] if action.name.is_none() && per.name.as_ref().is_some_and(|named| named.text == words::PER) => {
            let message = format!("on a task, `{}` is once ever for her, and takes no `{}=`", words::ONCE, words::PER);
            Err(Refused::new(ONCE_TASK_PER, per.span, message))
        }
        _ => {
            let message = format!("on a task, `{}` takes the action it runs once ever: `{}({}(begin))`", words::ONCE, primer_plan::property::words::CHANGE, words::ONCE);
            Err(Refused::new(TASK_SCHEDULE, written.span, message))
        }
    }
}

/// The line beneath an `on` line: an action alone, `once(begin)`, or
/// `once(begin, per=7d)`. Whether the action is one of the root's is the
/// checker's to say.
fn heard_line(line: &Line) -> Read<Heard> {
    let mut cursor = start(line)?;
    let written = cursor.expression()?;
    cursor.finish()?;
    childless(line, "the action an `on` line runs")?;
    let ExprKind::Call { name, arguments } = &written.kind else {
        return Ok(Heard { limit: Limit::None, action: written });
    };
    if name.text != words::ONCE {
        return Ok(Heard { limit: Limit::None, action: written });
    }
    let shape = || {
        format!(
            "`{}` takes the action it starts, `{}(begin)`, and may take how long must pass before the next start, `{}(begin, {}=7d)`",
            words::ONCE,
            words::ONCE,
            words::ONCE,
            words::PER
        )
    };
    let (action, rest) = match arguments.split_first() {
        Some((action, rest)) if action.name.is_none() => (action, rest),
        _ => return Err(Refused::new(ON_ACTION, written.span, shape())),
    };
    let limit = match rest {
        [] => Limit::Once(name.span),
        [per] => {
            let named_per = per.name.as_ref().is_some_and(|named| named.text == words::PER);
            match &per.value.kind {
                ExprKind::Duration { count, unit } if named_per && *count > 0 => Limit::Per(Duration { span: per.value.span, count: *count, unit: *unit }),
                ExprKind::Duration { .. } if named_per => {
                    let message = format!("`{}=` is a length of time more than none", words::PER);
                    return Err(Refused::new(ONCE_PER, per.value.span, message));
                }
                _ => {
                    let message = format!("in `{}`, `{}=` is a length of time, as `{}(begin, {}=7d)`", words::ONCE, words::PER, words::ONCE, words::PER);
                    return Err(Refused::new(ONCE_PER, per.span, message));
                }
            }
        }
        _ => return Err(Refused::new(ON_ACTION, written.span, shape())),
    };
    Ok(Heard { limit, action: action.value.clone() })
}

/// `event client|server|web <name>(<parameters>)` at the top of a file. An
/// answer type after it, or lines beneath it, are read so the checker
/// refuses them (`event.answer`).
fn event(mut cursor: Cursor, line: &Line) -> Read<Event> {
    cursor.expect_word(words::EVENT)?;
    let place = if cursor.name_follows() && words::EVENT_SIDES.iter().any(|(side, _)| cursor.is_word(side)) { Some(cursor.event_side()?) } else { None };
    let name = cursor.name("the event's name")?;
    let parameters = cursor.parameters((&line.text, line.start))?;
    let answer = if cursor.eat(words::COLON) { Some(cursor.a_type()?) } else { None };
    cursor.finish()?;
    let beneath = match (line.children.first(), line.children.last()) {
        (Some(first), Some(last)) => Some(Span::new(first.block().start, last.block().end)),
        _ => None,
    };
    Ok(Event { span: line.block(), place, name, parameters, answer, beneath, comments: noted(line) })
}

/// A schedule's length of time, more than zero.
fn length(cursor: &mut Cursor, what: &str) -> Read<Duration> {
    let length = cursor.duration(what)?;
    if length.count == 0 {
        return Err(Refused::new(TASK_LENGTH, length.span, format!("`{}` is no time at all", length.written())));
    }
    Ok(length)
}

/// One step of a test. A line refused is answered as the table of forms
/// from other languages answers it, where its form is one of them
/// ([`foreign::test_step`]).
fn test_step(line: &Line) -> Read<TestStep> {
    let rest = past_skipped(&line.text);
    if leading_name(rest) == words::TAKE {
        let after = leading_name(past_skipped(rest.get(words::TAKE.len()..).unwrap_or_default()));
        if after != words::ANSWERS && after != words::FAILS {
            let message = format!("a `{}` is written at the top of a file, not inside another story", words::TAKE);
            return Err(Refused::new(TAKE_PLACE, line.own(), message));
        }
    }
    if leading_name(rest) == words::PREVIEW {
        let after = leading_name(past_skipped(rest.get(words::PREVIEW.len()..).unwrap_or_default()));
        if after != words::ANSWERS && after != words::FAILS {
            let message = format!("a `{}` is written at the top of a file, not inside a story", words::PREVIEW);
            return Err(Refused::new(PREVIEW_PLACE, line.own(), message));
        }
    }
    if leading_name(rest) == words::PERSON {
        let after = leading_name(past_skipped(rest.get(words::PERSON.len()..).unwrap_or_default()));
        if after != words::ANSWERS && after != words::FAILS {
            let message = format!("a `{}` is written at the top of the root file, not inside a story", words::PERSON);
            return Err(Refused::new(PERSON_PLACE, line.own(), message));
        }
    }
    childless(line, "a step of a test")?;
    test_step_read(line).map_err(|refused| foreign::test_step(line, refused))
}

fn test_step_read(line: &Line) -> Read<TestStep> {
    if leading_name(past_skipped(&line.text)) == words::SIZE {
        return size_step(line);
    }
    let mut cursor = start(line)?;
    let does = match cursor.first_name().and_then(words::step_word) {
        Some(StepWord::Given) => {
            cursor.expect_word(words::GIVEN)?;
            let start = cursor.here();
            let read = cursor.term()?;
            if cursor.at_text() {
                return Err(given_quoted(line, &mut cursor, start));
            }
            cursor.expect(words::EQUALS)?;
            let value = cursor.expression()?;
            Does::Given { read, value }
        }
        Some(StepWord::Provide) => {
            let needs = read_inline_needs(&mut cursor, line, words::PROVIDE, &[])?;
            Does::Provide(needs)
        }
        Some(StepWord::Offline) => {
            cursor.expect_word(words::OFFLINE)?;
            Does::Offline
        }
        Some(StepWord::Online) => {
            cursor.expect_word(words::ONLINE)?;
            Does::Online
        }
        Some(StepWord::On) => {
            cursor.expect_word(words::ON)?;
            let device = cursor.name("the name of the device the steps after it act on")?;
            Does::On(device)
        }
        Some(StepWord::Clock) => {
            cursor.expect_word(words::CLOCK)?;
            if cursor.eat_word(words::TO) {
                Does::ClockTo(cursor.time_of_day("a time of day: `18:00`")?)
            } else if cursor.eat(words::PLUS) {
                Does::ClockBy(cursor.duration("a length of time: `2d`")?)
            } else {
                let what = format!("`{} 18:00` or `{}2d`: a time to move the clock to, or a length to move it by", words::TO, words::PLUS);
                return Err(cursor.expected(SYNTAX_EXPECTED, &what));
            }
        }
        Some(StepWord::Event) => {
            cursor.expect_word(words::EVENT)?;
            let event = cursor.name("the event's name, as `event signed_up`")?;
            Does::Heard { event, fields: cursor.step_attributes()? }
        }
        Some(StepWord::Wait) => {
            cursor.expect_word(words::WAIT)?;
            Does::Wait(cursor.take_time("a length of time: `1s`, `1.5s` or `500ms`")?)
        }
        Some(StepWord::Tap) => {
            cursor.expect_word(words::TAP)?;
            let target = element_target(&mut cursor, "an element's `id` in quotes")?;
            let twice = cursor.eat_word(words::TWICE);
            Does::Tap { target, twice }
        }
        Some(StepWord::Press) => {
            cursor.expect_word(words::PRESS)?;
            if cursor.eat_word(words::KEY) {
                Does::PressKey(cursor.text("a key name in quotes, such as `\"Escape\"`")?)
            } else {
                Does::Press(element_target(&mut cursor, "an element's `id` in quotes")?)
            }
        }
        Some(StepWord::Focus) => {
            cursor.expect_word(words::FOCUS)?;
            Does::Focus(element_target(&mut cursor, "a focusable control's `id` in quotes")?)
        }
        Some(StepWord::Blur) => {
            cursor.expect_word(words::BLUR)?;
            Does::Blur(element_target(&mut cursor, "a focusable control's `id` in quotes")?)
        }
        Some(StepWord::Type) => {
            cursor.expect_word(words::TYPE)?;
            let target = element_target(&mut cursor, "an `input`'s `id` in quotes")?;
            let typed = if cursor.eat_word(words::KEY) {
                Typed::Key(cursor.text("the key in quotes: `\"Enter\"`")?)
            } else if cursor.at_text() {
                Typed::Text(cursor.text("the text typed, in quotes")?)
            } else {
                let what = format!("the text typed, in quotes, or `{} \"{}\"`", words::KEY, words::ENTER);
                return Err(cursor.expected(SYNTAX_EXPECTED, &what));
            };
            Does::Type { target, typed }
        }
        Some(StepWord::Slide) => {
            cursor.expect_word(words::SLIDE)?;
            let target = element_target(&mut cursor, "a `slider`'s `id` in quotes")?;
            let value = cursor.signed_number(SYNTAX_EXPECTED, "a number value for the `slider`")?;
            Does::Slide { target, value }
        }
        Some(StepWord::Select) => {
            cursor.expect_word(words::SELECT)?;
            let target = element_target(&mut cursor, "a `select`'s `id` in quotes")?;
            let value = cursor.text("the chosen option's `value` in quotes")?;
            Does::Select { target, value }
        }
        Some(StepWord::Swipe) => {
            cursor.expect_word(words::SWIPE)?;
            if cursor.eat_word(words::BACK) {
                Does::SwipeBack
            } else if cursor.at_text() {
                let target = element_target(&mut cursor, "an element's `id` in quotes")?;
                let direction = swipe_direction(&mut cursor)?;
                let share = if cursor.at_signed_number() {
                    Some(cursor.signed_number(SYNTAX_EXPECTED, "a share of the element's box from 0 to 1")?)
                } else {
                    None
                };
                Does::SwipeElement { target, direction, share }
            } else if cursor.done() || cursor.at_pacing_word() {
                Does::Swipe
            } else {
                let what = format!("an element's `id` in quotes or `{}`", words::BACK);
                return Err(cursor.expected(SYNTAX_EXPECTED, &what));
            }
        }
        Some(StepWord::Flick) => {
            cursor.expect_word(words::FLICK)?;
            let target = element_target(&mut cursor, "an element's `id` in quotes")?;
            let direction = swipe_direction(&mut cursor)?;
            Does::Flick { target, direction }
        }
        Some(StepWord::Scroll) => {
            cursor.expect_word(words::SCROLL)?;
            let element = element_target(&mut cursor, "a `scroll` element's `id` in quotes")?;
            if cursor.eat_word(words::TO) {
                let (target, _) = cursor.signed_number(SYNTAX_EXPECTED, "a 0-based snap index or scroll offset, such as `2`")?;
                Does::ScrollTo { element, target }
            } else {
                cursor.expect_word(words::BY)?;
                let (x, _) = cursor.signed_number(SYNTAX_EXPECTED, "a horizontal distance in points, such as `0`")?;
                let (y, _) = cursor.signed_number(SYNTAX_EXPECTED, "a vertical distance in points, such as `-240`")?;
                Does::Scroll { target: element, x, y }
            }
        }
        Some(StepWord::Drag) => {
            cursor.expect_word(words::DRAG)?;
            let target = element_target(&mut cursor, "an element's `id` in quotes")?;
            cursor.expect_word(words::BY)?;
            let (x, _) = cursor.signed_number(SYNTAX_EXPECTED, "a horizontal distance in points, such as `120`")?;
            let (y, _) = cursor.signed_number(SYNTAX_EXPECTED, "a vertical distance in points, such as `0`")?;
            Does::Drag { target, x, y }
        }
        Some(StepWord::Pull) => {
            cursor.expect_word(words::PULL)?;
            cursor.expect_word(words::SHEET)?;
            cursor.expect_word(words::BY)?;
            let (x, _) = cursor.signed_number(SYNTAX_EXPECTED, "a horizontal distance in points, such as `0`")?;
            let (y, _) = cursor.signed_number(SYNTAX_EXPECTED, "a vertical distance in points, such as `180`")?;
            Does::PullSheet { x, y }
        }
        Some(StepWord::Back) => {
            cursor.expect_word(words::BACK)?;
            Does::Back
        }
        Some(StepWord::Navigate) => {
            cursor.expect_word(words::NAVIGATE)?;
            let address = cursor.text("a quoted path")?;
            let refused = cursor.eat_word(words::REFUSED);
            Does::Navigate { address, refused }
        }
        Some(StepWord::App) => {
            cursor.expect_word(words::APP)?;
            if cursor.eat_word(words::CLOSES) {
                Does::AppCloses
            } else if cursor.eat_word(words::OPENS) {
                Does::AppOpens
            } else {
                return Err(cursor.expected(SYNTAX_EXPECTED, &words::either(&[words::CLOSES, words::OPENS])));
            }
        }
        Some(StepWord::Expect) => {
            cursor.expect_word(words::EXPECT)?;
            expectation(&mut cursor)?
        }
        Some(StepWord::Call) => {
            cursor.expect_word(words::CALL)?;
            let send = cursor.name("the send whose steps are called")?;
            Does::Call { send, fields: cursor.step_attributes()? }
        }
        // Read from the line's text, above.
        Some(StepWord::Size) => return size_step(line),
        Some(StepWord::Prefer) => {
            cursor.expect_word(words::PREFER)?;
            prefer(&mut cursor)?
        }
        Some(StepWord::TextSize) => {
            cursor.expect_word(words::TEXT_SIZE)?;
            let what = format!("the body text size as a number of points, `{} 23`", words::TEXT_SIZE);
            let (size, at) = cursor.number(TEST_TEXT_SIZE, &what)?;
            if size <= 0.0 {
                let message = format!("`{}` is a number of points above zero, and `{size}` is not", words::TEXT_SIZE);
                return Err(Refused::new(TEST_TEXT_SIZE, at, message));
            }
            Does::TextSize(size)
        }
        // `create_contact answers id="c_1"`, `create_contact fails "timeout"`:
        // a send, then what comes back for it.
        // A step from another language that starts like an answer is
        // refused, and answered from the table.
        None if cursor.first_name().is_some_and(|name| !foreign::starts_test_step(name)) && cursor.name_follows() => {
            let send = cursor.name("a send")?;
            if cursor.eat_word(words::ANSWERS) {
                // Fields by name, or one value.
                let value = if cursor.done() || cursor.at_attribute() { None } else { Some(cursor.expression()?) };
                Does::Answers { send, value, fields: cursor.step_attributes()? }
            } else if cursor.eat_word(words::FAILS) {
                let code = if cursor.done() || cursor.at_attribute() {
                    None
                } else if cursor.at_text() {
                    let code = cursor.quoted_name("the failure's code, such as `\"timeout\"`")?;
                    Some(FailsCode { name: Name { text: code.text, span: code.span }, quoted: true })
                } else {
                    Some(FailsCode { name: cursor.name("the failure's code, such as `\"timeout\"`")?, quoted: false })
                };
                Does::Fails { send, code, fields: cursor.step_attributes()? }
            } else {
                let word = cursor.name("`answers` or `fails`")?;
                let message = format!(
                    "a send is answered with the fields of its answer, `{name} {answers} status=\"{word}\"`, or fails, `{name} {fails} \"{offline}\"`; `{word}` is neither",
                    name = send.text,
                    word = word.text,
                    answers = words::ANSWERS,
                    fails = words::FAILS,
                    offline = words::OFFLINE,
                );
                return Err(Refused::new(TEST_UNKNOWN_STEP, word.span, message));
            }
        }
        None => {
            let steps: Vec<&str> = words::STEP_WORDS.iter().map(|(spelling, _)| *spelling).collect();
            let message = format!(
                "expected a step of a test: {}, or a send and `{}` or `{}` after it",
                words::either(&steps),
                words::ANSWERS,
                words::FAILS
            );
            return Err(Refused::new(TEST_UNKNOWN_STEP, line.own(), message));
        }
    };
    let pacing = step_pacing(&mut cursor)?;
    cursor.finish()?;
    Ok(TestStep { span: line.own(), does, pacing, comments: noted(line) })
}

/// Element target in a test step: `"<id>" [in "<scope>" ...] [key=<lit>[, <lit>...]]`.
fn element_target(cursor: &mut Cursor, what: &str) -> Read<ElementTarget> {
    let id = cursor.quoted_name(what)?;
    let mut scopes = Vec::new();
    while cursor.eat_word(words::IN) {
        scopes.push(cursor.quoted_name("an enclosing component's `id` in quotes")?);
    }
    let mut keys = Vec::new();
    if cursor.at_key_clause() {
        cursor.expect_word(words::KEY)?;
        cursor.expect(words::EQUALS)?;
        keys.push(cursor.plain_key()?);
        while cursor.eat(words::COMMA) {
            keys.push(cursor.plain_key()?);
        }
    }
    Ok(ElementTarget { id, scopes, keys })
}

/// Direction after `swipe "<id>"` or `flick "<id>"`: `up`, `down`,
/// `left`, or `right`.
fn swipe_direction(cursor: &mut Cursor) -> Read<SwipeDirection> {
    if cursor.eat_word(words::UP) {
        Ok(SwipeDirection::Up)
    } else if cursor.eat_word(words::DOWN) {
        Ok(SwipeDirection::Down)
    } else if cursor.eat_word(words::LEFT) {
        Ok(SwipeDirection::Left)
    } else if cursor.eat_word(words::RIGHT) {
        Ok(SwipeDirection::Right)
    } else {
        Err(cursor.expected(SYNTAX_EXPECTED, &words::either(&[words::UP, words::DOWN, words::LEFT, words::RIGHT])))
    }
}

/// Trailing pacing words after a step: `hold=<time>`, `duration=<time>`,
/// `at=<time>`, `from=<x> <y>`.
fn step_pacing(cursor: &mut Cursor) -> Read<Vec<StepPacing>> {
    let mut pacing = Vec::new();
    while cursor.at_pacing_word() {
        let start = cursor.here();
        let kind = if cursor.eat_word(words::HOLD) {
            cursor.expect(words::EQUALS)?;
            StepPacingKind::Hold(cursor.take_time("a length of time, such as `500ms`")?)
        } else if cursor.eat_word(words::DURATION) {
            cursor.expect(words::EQUALS)?;
            StepPacingKind::Duration(cursor.take_time("a length of time, such as `350ms`")?)
        } else if cursor.eat_word(words::AT) {
            cursor.expect(words::EQUALS)?;
            StepPacingKind::At(cursor.take_time("a moment from the start of the take, such as `2s`")?)
        } else {
            cursor.expect_word(words::FROM)?;
            cursor.expect(words::EQUALS)?;
            let (x, x_span) = cursor.signed_number(SYNTAX_EXPECTED, "a horizontal share from 0 to 1, such as `0.5`")?;
            let (y, y_span) = cursor.signed_number(SYNTAX_EXPECTED, "a vertical share from 0 to 1, such as `0.5`")?;
            StepPacingKind::From { x, y, x_span, y_span }
        };
        pacing.push(StepPacing { span: cursor.since(start), kind });
    }
    Ok(pacing)
}

/// Whether `text` is written as a line that sets what a test starts with:
/// `size`, `prefer` or `text-size`, then a space or the end of the line,
/// and not a field, a token or a call that starts with the same word
/// (`size: number`, `size = 4`, `size(...)`), which is read as on any
/// other line.
pub(crate) fn sets_a_test(text: &str) -> bool {
    let text = past_skipped(text);
    let word = leading_name(text);
    if !words::SETTING_WORDS.contains(&word) {
        return false;
    }
    let rest = text.get(word.len()..).unwrap_or_default();
    let spaced = rest.chars().next().is_none_or(skipped);
    spaced && !past_skipped(rest).starts_with([':', '='])
}

/// What follows `prefer`: `prefers-color-scheme` with `dark` or `light`,
/// or `prefers-reduced-motion` with `reduce` or `no-preference`.
fn prefer(cursor: &mut Cursor) -> Read<Does> {
    let what = format!("what the device prefers and its value, `{} {} {}`", words::PREFER, words::PREFERS_COLOR_SCHEME, words::DARK);
    let Some(name) = cursor.first_name().map(str::to_string) else { return Err(cursor.expected(TEST_PREFER, &what)) };
    let at = cursor.wrong();
    if name == words::DARK || name == words::LIGHT {
        let message = format!("`{}` names what the device prefers before its value: `{} {} {name}`", words::PREFER, words::PREFER, words::PREFERS_COLOR_SCHEME);
        return Err(Refused::new(TEST_PREFER, at, message));
    }
    if name == words::REDUCE || name == words::NO_PREFERENCE {
        let message = format!(
            "`{}` names what the device prefers before its value: `{} {} {name}`",
            words::PREFER,
            words::PREFER,
            words::PREFERS_REDUCED_MOTION
        );
        return Err(Refused::new(TEST_PREFER, at, message));
    }
    match name.as_str() {
        words::PREFERS_COLOR_SCHEME => {
            cursor.expect_word(words::PREFERS_COLOR_SCHEME)?;
            let either = words::either(&[words::DARK, words::LIGHT]);
            let Some(value) = cursor.first_name().map(str::to_string) else { return Err(cursor.expected(TEST_PREFER, &either)) };
            let dark = match value.as_str() {
                words::DARK => true,
                words::LIGHT => false,
                _ => {
                    let message = format!("`{}` is {either}, and not `{value}`", words::PREFERS_COLOR_SCHEME);
                    return Err(Refused::new(TEST_PREFER, cursor.wrong(), message));
                }
            };
            cursor.expect_word(&value)?;
            Ok(Does::Prefer(Preference::Scheme { dark }))
        }
        words::PREFERS_REDUCED_MOTION => {
            cursor.expect_word(words::PREFERS_REDUCED_MOTION)?;
            let either = words::either(&[words::REDUCE, words::NO_PREFERENCE]);
            let Some(value) = cursor.first_name().map(str::to_string) else { return Err(cursor.expected(TEST_PREFER, &either)) };
            let reduce = match value.as_str() {
                words::REDUCE => true,
                words::NO_PREFERENCE => false,
                _ => {
                    let message = format!("`{}` is {either}, and not `{value}`", words::PREFERS_REDUCED_MOTION);
                    return Err(Refused::new(TEST_PREFER, cursor.wrong(), message));
                }
            };
            cursor.expect_word(&value)?;
            Ok(Does::Prefer(Preference::Motion { reduce }))
        }
        _ => {
            let message = format!(
                "`{}` takes `{}` ({} or {}) or `{}` ({} or {}), and not `{name}`",
                words::PREFER,
                words::PREFERS_COLOR_SCHEME,
                words::DARK,
                words::LIGHT,
                words::PREFERS_REDUCED_MOTION,
                words::REDUCE,
                words::NO_PREFERENCE
            );
            Err(Refused::new(TEST_PREFER, at, message))
        }
    }
}

/// `size 390x844`, read from the line's text: a number run into `x`
/// reads into no token ([`crate::tokens`]). Two whole numbers of points,
/// each above zero, with `x` between them and no space, refused at what
/// is written after `size` (`test.size`), or at `size` when nothing is.
fn size_step(line: &Line) -> Read<TestStep> {
    // A line a bracket carries on over is read to its first break.
    let text = line.text.split('\n').next().unwrap_or_default();
    let word = past_skipped(text);
    let word_at = line.start.column.saturating_add(count(text).saturating_sub(count(word)));
    let rest = word.get(words::SIZE.len()..).unwrap_or_default();
    let written = past_skipped(rest).trim_end_matches(skipped);
    let written_at = Pos::new(line.start.line, word_at.saturating_add(count(words::SIZE)).saturating_add(count(rest).saturating_sub(count(past_skipped(rest)))));
    let wanted = format!("`{}` takes a width and a height in whole points with an `{}` between them, `{} 390x844`", words::SIZE, words::SIZE_BY, words::SIZE);
    if written.is_empty() {
        let at = along(Pos::new(line.start.line, word_at), count(words::SIZE));
        return Err(Refused::new(TEST_SIZE, at, format!("{wanted}, and none is written")));
    }
    let whole = |digits: &str| (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())).then(|| digits.parse::<u32>());
    let (dims, trailing, trailing_at) = match written.find(skipped) {
        Some(split) => {
            let head = written.get(..split).unwrap_or_default();
            let after = written.get(split..).unwrap_or_default();
            let tail = past_skipped(after);
            let head_valid = head.split_once(words::SIZE_BY).and_then(|(width, height)| Some((whole(width)?, whole(height)?))).is_some();
            let tail_word = leading_name(tail);
            let tail_rest = past_skipped(tail.get(tail_word.len()..).unwrap_or_default());
            if head_valid && words::PACING_WORDS.contains(&tail_word) && tail_rest.starts_with(words::EQUALS) {
                let offset = count(written).saturating_sub(count(tail));
                (head, tail, Pos::new(written_at.line, written_at.column.saturating_add(offset)))
            } else {
                (written, "", written_at)
            }
        }
        None => (written, "", written_at),
    };
    let at = along(written_at, count(dims));
    let Some((width, height)) = dims.split_once(words::SIZE_BY).and_then(|(width, height)| Some((whole(width)?, whole(height)?))) else {
        return Err(Refused::new(TEST_SIZE, at, format!("{wanted}, and `{dims}` is not that")));
    };
    let (Ok(width), Ok(height)) = (width, height) else {
        let message = format!("a width and a height are each at most {} points, and `{dims}` is past that", u32::MAX);
        return Err(Refused::new(TEST_SIZE, at, message));
    };
    if width == 0 || height == 0 {
        let message = format!("a width and a height are each above zero, and `{dims}` has a zero");
        return Err(Refused::new(TEST_SIZE, at, message));
    }
    let pacing = if trailing.is_empty() {
        Vec::new()
    } else {
        let mut cursor = Cursor::of(trailing, trailing_at)?.noting(&line.comments);
        let pacing = step_pacing(&mut cursor)?;
        cursor.finish()?;
        pacing
    };
    Ok(TestStep { span: line.own(), does: Does::Size { width, height }, pacing, comments: noted(line) })
}

/// What follows `expect`.
fn expectation(cursor: &mut Cursor) -> Read<Does> {
    if cursor.eat_word(words::ROUTE) {
        let route: Name = cursor.name(&format!("a route's name, or `{}`", words::NONE))?;
        return Ok(Does::ExpectRoute(Some(route).filter(|route| route.text != words::NONE)));
    }
    if cursor.eat_word(words::OWED) {
        return Ok(Does::ExpectOwed(cursor.name("the action that is owed")?));
    }
    if cursor.eat_word(words::HELD) {
        return Ok(Does::ExpectHeld(cursor.side()?));
    }
    if cursor.eat_word(words::ENDED) {
        return Ok(Does::ExpectEnded);
    }
    if cursor.eat_word(words::STATE) {
        let not = cursor.eat_word(words::NOT);
        let read = cursor.term()?;
        if let ExprKind::Call { name, .. } = &read.kind {
            if name.text == words::PENDING || name.text == words::FAILED || name.text == words::CURRENT {
                return Ok(Does::ExpectAsked { not, ask: read });
            }
        }
        if not {
            let message = format!(
                "expected `{}(…)` or `{}(…)` of a mutation or a resource, or `{}(…)` of a resource, after `{}`",
                words::PENDING,
                words::FAILED,
                words::CURRENT,
                words::NOT
            );
            return Err(Refused::new(SYNTAX_EXPECTED, read.span, message));
        }
        held(&read)?;
        if cursor.eat_word(words::IS) {
            let (qualifier, variant) = cursor.is_variant_target()?;
            return Ok(Does::ExpectStateIs { read, qualifier, variant });
        }
        let equal = words::spelled(crate::syntax::Operator::Equal);
        let unequal = words::spelled(crate::syntax::Operator::NotEqual);
        let equal_to = if cursor.eat(equal) {
            true
        } else if cursor.eat(unequal) {
            false
        } else {
            let form = format!("`{} {} {} {equal} …`", words::EXPECT, words::STATE, spelled_held(&read));
            return Err(cursor.expected(SYNTAX_EXPECTED, &format!("`{equal}` or `{unequal}` and a value written out: {form}")));
        };
        let value = cursor.expression()?;
        return Ok(Does::ExpectState { read, equal: equal_to, value });
    }
    if cursor.eat_word(words::SAVED) {
        let name = cursor.name(&format!("a root state marked `{}`, by its name", words::PERSIST))?;
        if cursor.eat_word(words::IS) {
            let (qualifier, variant) = cursor.is_variant_target()?;
            let read = Expr { span: name.span, kind: ExprKind::Name(name.text) };
            return Ok(Does::ExpectSavedIs { read, qualifier, variant });
        }
        let equal = words::spelled(crate::syntax::Operator::Equal);
        let unequal = words::spelled(crate::syntax::Operator::NotEqual);
        let equal_to = if cursor.eat(equal) {
            true
        } else if cursor.eat(unequal) {
            false
        } else {
            let form = format!("`{} {} {} {equal} …`", words::EXPECT, words::SAVED, name.text);
            return Err(cursor.expected(SYNTAX_EXPECTED, &format!("`{equal}` or `{unequal}` and a value written out: {form}")));
        };
        let value = cursor.expression()?;
        let read = Expr { span: name.span, kind: ExprKind::Name(name.text) };
        return Ok(Does::ExpectSaved { read, equal: equal_to, value });
    }
    if cursor.eat_word(words::TEXT) {
        let target = element_target(cursor, "an element's `id` in quotes")?;
        let equal = words::spelled(crate::syntax::Operator::Equal);
        if !cursor.eat(equal) || cursor.done() {
            // A mark from another language is answered as that mark is.
            let refused = cursor.expected(SYNTAX_EXPECTED, equal);
            if refused.id != SYNTAX_EXPECTED.id {
                return Err(refused);
            }
            return Err(Refused::expect_text_form(refused.at, &target.id.text));
        }
        let value = cursor.expression()?;
        return Ok(Does::ExpectText { target, value });
    }
    if cursor.eat_word(words::HAS) {
        return Ok(Does::ExpectHas(element_target(cursor, "an element's `id` in quotes")?));
    }
    if cursor.eat_word(words::MISSING) {
        return Ok(Does::ExpectMissing(element_target(cursor, "an element's `id` in quotes")?));
    }
    if cursor.eat_word(words::FOCUSED) {
        if cursor.eat_word(words::NONE) {
            return Ok(Does::ExpectFocused(None));
        }
        return Ok(Does::ExpectFocused(Some(element_target(cursor, "a focusable control's `id` in quotes")?)));
    }
    if cursor.eat_word(words::SENT) {
        let send = made_name(cursor, Made::Sent, false)?;
        let (fields, paths) = cursor.sent_fields()?;
        return Ok(Does::ExpectSent { send, fields, paths });
    }
    if cursor.eat_word(words::CALLED) {
        let ext = made_name(cursor, Made::Called, false)?;
        let (fields, paths) = cursor.sent_fields()?;
        return Ok(Does::ExpectCalled { ext, fields, paths });
    }
    if cursor.eat_word(words::HAPTIC) {
        let preset = cursor.text("a haptic preset in quotes, as `\"selection\"`")?;
        let intensity = if cursor.eat_word(words::INTENSITY) {
            cursor.expect(words::EQUALS)?;
            Some(cursor.expression()?)
        } else {
            None
        };
        return Ok(Does::ExpectHaptic { preset, intensity });
    }
    if cursor.eat_word(words::STATUS_BAR) {
        let value = cursor.text("a resolved status-bar value in quotes: `\"light-content\"`, `\"dark-content\"`, or `\"hidden\"`")?;
        return Ok(Does::ExpectStatusBar(value));
    }
    if cursor.eat_word(words::HOME_BAR) {
        let value = cursor.text("a resolved home-bar value in quotes: `\"light-content\"`, `\"dark-content\"`, or `\"auto-hide\"`")?;
        return Ok(Does::ExpectHomeBar(value));
    }
    if cursor.eat_word(words::NOT) {
        if cursor.eat_word(words::HAPTIC) {
            let preset = if cursor.at_text() {
                Some(cursor.text("a haptic preset in quotes, as `\"selection\"`")?)
            } else {
                None
            };
            return Ok(Does::ExpectNotHaptic(preset));
        }
        let made = if cursor.eat_word(words::SENT) {
            Made::Sent
        } else if cursor.eat_word(words::CALLED) {
            Made::Called
        } else {
            let forms = format!(
                "`{}`, `{}` or `{}`: `{} {} {} exposed`, `{} {} {} redeem`, `{} {} {}`",
                words::SENT,
                words::CALLED,
                words::HAPTIC,
                words::EXPECT,
                words::NOT,
                words::SENT,
                words::EXPECT,
                words::NOT,
                words::CALLED,
                words::EXPECT,
                words::NOT,
                words::HAPTIC
            );
            return Err(cursor.expected(SYNTAX_EXPECTED, &forms));
        };
        let name = made_name(cursor, made, true)?;
        let fields = cursor.step_attributes_before_pacing()?;
        if let (Some(first), Some(last)) = (fields.first(), fields.last()) {
            return Err(Refused::expect_not_made_fields(Span::new(first.span.start, last.span.end), made, &name.text));
        }
        return Ok(match made {
            Made::Sent => Does::ExpectNotSent(name),
            Made::Called => Does::ExpectNotCalled(name),
        });
    }
    let not_sent = format!("{} {}", words::NOT, words::SENT);
    let not_called = format!("{} {}", words::NOT, words::CALLED);
    let not_haptic = format!("{} {}", words::NOT, words::HAPTIC);
    Err(cursor.expected(
        SYNTAX_EXPECTED,
        &words::either(&[
            words::ROUTE,
            words::HELD,
            words::ENDED,
            words::STATE,
            words::SAVED,
            words::TEXT,
            words::HAS,
            words::MISSING,
            words::SENT,
            &not_sent,
            words::CALLED,
            &not_called,
            words::HAPTIC,
            &not_haptic,
            words::STATUS_BAR,
            words::HOME_BAR,
        ]),
    ))
}

/// The send `expect sent` or `expect called` names: a
/// name, refused with the whole form when nothing follows, and with the
/// name out of its quotes when it is quoted.
fn made_name(cursor: &mut Cursor, made: Made, not: bool) -> Read<Name> {
    if cursor.done() {
        return Err(Refused::expect_made_form(cursor.wrong(), made, not));
    }
    if cursor.at_text() {
        let quoted = cursor.text("the name")?;
        return Err(Refused::expect_made_quoted(quoted.span, made, &quoted.text));
    }
    match made {
        Made::Sent => cursor.name("the name of a send"),
        Made::Called => cursor.name("the name of a send"),
    }
}

/// Refuses what `expect state` reads unless it is a name, then fields
/// read with `.` and keys in `[ ]`: `offer.label`, `picked["annual"]`.
fn held(read: &Expr) -> Read<()> {
    let mut at = read;
    loop {
        match &at.kind {
            ExprKind::Name(_) => return Ok(()),
            ExprKind::Field { of, optional: false, .. } | ExprKind::Index { of, .. } => at = of,
            ExprKind::Field { name, optional: true, .. } => {
                let message = format!(
                    "expected `{}` before `{}`: a test reads a field with `.`, and fails where the value is `{}`",
                    words::DOT,
                    name.text,
                    words::NONE
                );
                return Err(Refused::new(SYNTAX_EXPECTED, name.span, message));
            }
            _ => {
                let message = format!(
                    "expected a `{}` or a `{}` of the root by its name, then any fields and keys it is read by: `{} {} seen == true`, `{} {} offer.label == \"Yearly\"`",
                    words::STATE,
                    words::DERIVE,
                    words::EXPECT,
                    words::STATE,
                    words::EXPECT,
                    words::STATE
                );
                return Err(Refused::new(SYNTAX_EXPECTED, at.span, message));
            }
        }
    }
}

/// What `expect state` reads, written out again for a refusal: its name,
/// fields and keys, and `…` for a key that is not a name or a number.
fn spelled_held(read: &Expr) -> String {
    match &read.kind {
        ExprKind::Name(name) => name.clone(),
        ExprKind::Field { of, name, .. } => format!("{}.{}", spelled_held(of), name.text),
        ExprKind::Index { of, index, .. } => {
            let key = match &index.kind {
                ExprKind::Name(name) => name.clone(),
                ExprKind::Number(number) => number.to_string(),
                _ => words::REST.to_string(),
            };
            format!("{}[{key}]", spelled_held(of))
        }
        _ => words::REST.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{members_offered, read, top_offered};
    use crate::refusals::SYNTAX_UNKNOWN_DECLARATION;
    use crate::words;

    /// The lists an author reads are the reader's: the rule of
    /// `syntax.unknown_declaration` and the two messages name the words
    /// each place takes, and each word named starts a line the reader
    /// reads there. The rule is fixed text, so this fails when either it
    /// or the reader's lists change without the other.
    #[test]
    fn the_lists_an_author_reads_are_the_readers() {
        let top = words::either(&top_offered());
        let members = words::either(&members_offered());
        let rule = format!(
            "Top-level lines start with {top}, or `{}` (in test files); component lines start with {members}.",
            words::TEST
        );
        assert_eq!(SYNTAX_UNKNOWN_DECLARATION.rule, rule);
        let said = |source: &str| read(source).refusals.into_iter().map(|refused| (refused.id, refused.message)).collect::<Vec<_>>();
        let unknown = SYNTAX_UNKNOWN_DECLARATION.id;
        assert_eq!(said("component A\nplatforms ios android\n"), [(unknown, format!("expected a declaration: {top}, and in a test file `{}`", words::TEST))]);
        assert_eq!(said("component A\n  platforms ios android\n"), [(unknown, format!("expected a declaration inside a component: {members}"))]);
        let read_there = |source: String| !said(&source).iter().any(|(id, _)| *id == unknown);
        for word in top_offered() {
            assert!(read_there(format!("{word} x\n")), "`{word}` at the top of a file");
        }
        for word in members_offered() {
            assert!(read_there(format!("component A\n  {word} x\n")), "`{word}` in a component");
        }
        // `test` is read in a component, for the checker to refuse.
        assert!(read_there("component A\n  test \"t\"\n".to_string()));
        assert!(read_there("test \"t\"\n".to_string()));
    }
}
