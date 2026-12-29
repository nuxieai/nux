//! The table held to what the reader reads and to the collected lists.
//! The programs are compiled from outside the crate too (`tests/words.rs`).

#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use primer_plan::property::words::{CHANGE, SUBMIT, VALUE};

use super::*;
use crate::syntax::{self as syn, Operator, Pos, Unit};
use crate::tokens::{Token, tokens};

const HEADER: crate::Header<'static> = crate::Header { app: "app", experience: "words", version: 1 };

/// A name no program here declares, written in a word's place.
const MADE_UP: &str = "made_up_word";

/// A word of a file as the reader reads it: its line, from 1, the
/// columns it covers, from 1, and its spelling.
struct Read {
    line: usize,
    start: usize,
    end: usize,
    text: String,
}

/// The words of `text` as the reader reads them: each name and mark,
/// the unit of each length of time, `rem` after a number, `//` for a
/// comment, and the words of a look value in quotes ([`look_words`]).
/// Other quoted text, templates, numbers and times of day hold no word.
fn read(text: &str) -> Vec<Read> {
    let mut words = Vec::new();
    for (index, line) in text.split('\n').enumerate() {
        let number = index + 1;
        let indent = line.len() - line.trim_start().len();
        if line.trim_start().starts_with(COMMENT) {
            words.push(Read { line: number, start: indent + 1, end: indent + 1 + COMMENT.len(), text: COMMENT.to_string() });
            continue;
        }
        // `size 390x844`: the reader reads the size from the line's
        // text, since a number run into `x` is no token.
        if crate::read::sets_a_test(line) && crate::tokens::leading_name(line.trim_start()) == SIZE {
            words.push(Read { line: number, start: indent + 1, end: indent + 1 + SIZE.len(), text: SIZE.to_string() });
            continue;
        }
        let (placed, _) = tokens(line, Pos::new(number as u32, 1)).unwrap_or_else(|refused| panic!("line {number} of an example is refused: {refused:?}\n{line}"));
        let mut at = 0usize;
        while at < placed.len() {
            let current = &placed[at];
            let (start, end) = (current.start.column as usize, current.end.column as usize);
            if matches!(current.token, Token::Mark(MINUS))
                && let Some(next) = placed.get(at + 1)
                && next.start == current.end
                && let Token::Name(name) = &next.token
                && placed.get(at + 2).is_some_and(|after| matches!(after.token, Token::Mark(EQUALS)))
            {
                words.push(Read { line: number, start, end: next.end.column as usize, text: format!("{MINUS}{name}") });
                at += 2;
                continue;
            }
            match &current.token {
                Token::Name(name) => words.push(Read { line: number, start, end, text: name.clone() }),
                Token::Mark(mark) => words.push(Read { line: number, start, end, text: (*mark).to_string() }),
                Token::Duration(_, unit) | Token::Time(_, unit) => {
                    let (spelling, _) = UNITS.iter().find(|(_, known)| *known == *unit).unwrap();
                    words.push(Read { line: number, start: end - spelling.chars().count(), end, text: spelling.to_string() });
                }
                Token::Rem(_) => words.push(Read { line: number, start: end - REM.chars().count(), end, text: REM.to_string() }),
                Token::Text(content) => words.extend(look_words(content, number, start)),
                _ => {}
            }
            at += 1;
        }
    }
    words
}

/// The words of quoted text whose opening quote is at column `quote`
/// of `line`, when it is a look value the checker reads part by part
/// as each part is written bare, `"calc(env(safe-area-inset-top) + 8)"`
/// or `"1.5rem"`: each name written straight before `(`, and `rem`
/// after a number. Other quoted text holds no word.
fn look_words(content: &str, line: usize, quote: usize) -> Vec<Read> {
    if content.contains('\\') {
        return Vec::new();
    }
    let Ok((placed, _)) = tokens(content, Pos::new(line as u32, (quote + 1) as u32)) else {
        return Vec::new();
    };
    let mut words = Vec::new();
    for (index, part) in placed.iter().enumerate() {
        let (start, end) = (part.start.column as usize, part.end.column as usize);
        match &part.token {
            Token::Name(name) if placed.get(index + 1).is_some_and(|next| next.token == Token::Mark(OPEN) && next.start == part.end) => {
                words.push(Read { line, start, end, text: name.clone() });
            }
            Token::Rem(_) => words.push(Read { line, start: end - REM.chars().count(), end, text: REM.to_string() }),
            _ => {}
        }
    }
    words
}

fn rows_at(place: Place) -> impl Iterator<Item = &'static Word> {
    all().iter().filter(move |row| row.place == place)
}

fn has(text: &str, place: Place) -> bool {
    rows_at(place).any(|row| row.text == text)
}

#[test]
fn each_word_is_written_in_its_example() {
    let missing: Vec<String> = all()
        .iter()
        .filter(|row| !row.example.files.iter().map(|file| file.text).chain(brought(row.example.files)).any(|text| read(text).iter().any(|word| word.text == row.text)))
        .map(|row| format!("`{}` ({})", row.text, row.place.name()))
        .collect();
    assert!(missing.is_empty(), "not written in their examples as words the reader reads: {}", missing.join(", "));
}

/// The text of each library Nuxie ships that a `use` line of `files`
/// brings names from: where the words only a library writes, such as
/// `tag`, are written for an example that uses them.
fn brought(files: &[File]) -> Vec<&'static str> {
    crate::library::LIBRARIES
        .iter()
        .filter(|(path, _)| files.iter().any(|file| file.text.lines().any(|line| line.starts_with(USE) && line.ends_with(&format!("{FROM} \"{path}\"")))))
        .map(|(_, text)| *text)
        .collect()
}

/// Every entry of the lists above has its row, and every row at a
/// place a list holds is in that list.
#[test]
fn each_list_has_its_rows() {
    let mut failures = Vec::new();
    let mut want = |list: &str, text: &str, place: Place| {
        if !has(text, place) {
            failures.push(format!("{list}: `{text}` has no row at {}", place.name()));
        }
    };
    for (text, _) in STEP_WORDS {
        want("STEP_WORDS", text, Place::Step);
    }
    // A tag a view is not drawn with is refused by name, and has no row.
    for text in offered_tags() {
        want("TAGS", text, Place::Tag);
    }
    for text in BUILT_IN_TYPES {
        want("BUILT_IN_TYPES", text, Place::Type);
    }
    for text in TAG_TYPES {
        want("TAG_TYPES", text, Place::Type);
    }
    for text in ROUTER_TYPES {
        want("ROUTER_TYPES", text, Place::Type);
    }
    for (text, _) in OPERATORS {
        want("OPERATORS", text, Place::Operator);
    }
    for (text, _) in UNITS {
        want("UNITS", text, Place::Unit);
    }
    for (text, _) in SIDES {
        want("SIDES", text, Place::Signature);
        want("SIDES", text, Place::Step);
    }
    for text in UNDRAWN_TAGS {
        if has(text, Place::Tag) {
            failures.push(format!("UNDRAWN_TAGS: `{text}` has a row at {}", Place::Tag.name()));
        }
        if !TAGS.contains(text) {
            failures.push(format!("UNDRAWN_TAGS: `{text}` is not in TAGS"));
        }
    }
    for text in NOT_VALUES {
        if !all().iter().any(|row| row.text == *text) {
            failures.push(format!("NOT_VALUES: `{text}` has no row"));
        }
    }
    let held: [(Place, Vec<&str>); 3] = [
        (Place::Tag, TAGS.to_vec()),
        (Place::Operator, OPERATORS.iter().map(|(text, _)| *text).chain([NOT, IS]).collect()),
        (Place::Unit, UNITS.iter().map(|(text, _)| *text).collect()),
    ];
    for (place, list) in held {
        for row in rows_at(place).filter(|row| !list.contains(&row.text)) {
            failures.push(format!("`{}` is a row at {} and in no list of them", row.text, place.name()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Each attribute that takes a few quoted words has its row.
#[test]
fn each_worded_attribute_has_its_row() {
    let mut failures = Vec::new();
    for worded in WORDED {
        let place = if worded.name == FORMAT { Place::Field } else { Place::Attribute };
        if !rows_at(place).any(|row| row.text == worded.name) {
            failures.push(format!("`{}` has no row at {}", worded.name, place.name()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A word written as a name is what the compiler reads it as: the
/// example with each place the reader reads the word given a made-up
/// name instead is refused, or compiles to another plan.
#[test]
fn a_word_written_otherwise_changes_the_program() {
    let mut failures = Vec::new();
    // A word only a library writes is not in the example's own files,
    // and changing it there changes nothing.
    let written = |row: &Word| row.example.files.iter().any(|file| read(file.text).iter().any(|word| word.text == row.text));
    for row in all().iter().filter(|row| row.place != Place::Unit && row.text.starts_with(|c: char| c.is_ascii_alphabetic()) && written(row)) {
        let Program { files, root, assets, drawings } = row.example;
        let handed: Vec<(&str, &str)> = files.iter().map(|file| (file.path, file.text)).collect();
        let before = crate::compile_with_tests_in(&handed, assets, drawings, root, &HEADER).expect("the example compiles");
        let changed: Vec<String> = files
            .iter()
            .map(|file| {
                let mut lines: Vec<Vec<char>> = file.text.split('\n').map(|line| line.chars().collect()).collect();
                // Last first, so each place is where it was read.
                for word in read(file.text).iter().rev().filter(|word| word.text == row.text) {
                    lines[word.line - 1].splice(word.start - 1..word.end - 1, MADE_UP.chars());
                }
                lines.iter().map(|line| line.iter().collect::<String>()).collect::<Vec<_>>().join("\n")
            })
            .collect();
        let handed: Vec<(&str, &str)> = files.iter().zip(&changed).map(|(file, text)| (file.path, text.as_str())).collect();
        if let Ok(after) = crate::compile_with_tests_in(&handed, assets, drawings, root, &HEADER) {
            if after == before {
                failures.push(format!("`{}` ({}): the example with `{MADE_UP}` in its place compiles to the same plan", row.text, row.place.name()));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The words a request is written with, on a line that runs one.
const REQUESTS: &[&str] = &[EXIT];
/// The words a value is written with that no library declares.
const VALUE_NAMES: &[&str] = &[EXIT, SINCE];
/// The value words that are words only when called: a declared name
/// may share their spelling.
const CALLED_NAMES: &[&str] = &[
    PENDING,
    FAILED,
    FAILURE,
    CURRENT,
    VALID,
    PROBLEM,
    PARSE_DIGITS,
    PARSE_INT,
    PARSE_NUMBER,
    app::BUILTIN_FIND,
    app::BUILTIN_ANY,
    app::BUILTIN_ALL,
    app::BUILTIN_COUNT,
    app::BUILTIN_CONTAINS,
    app::BUILTIN_REMOVE,
    app::BUILTIN_APPEND,
    app::BUILTIN_TOGGLE,
];
/// The rules a shape's field takes after its type.
const RULE_NAMES: &[&str] = &[REQUIRED, MIN, MAX, FORMAT];
/// The router's functions, words only when called.
const ROUTER_NAMES: &[&str] = &[PATH, PUSH, BACK, REPLACE, GO, EMPTY, TOP, DEPTH, ROUTER_OPEN, "stack", QUERY];

/// Each word of the table's kinds in a file the reader read, at the
/// place the reader read it: worked out from the tree the reader gives,
/// each of its forms matched with no arm for "anything else", so a form
/// the reader gains is placed here before this compiles.
#[derive(Default)]
struct Found(Vec<(String, Place)>);

impl Found {
    fn at(&mut self, text: &str, place: Place) {
        self.0.push((text.to_string(), place));
    }

    fn side(&mut self, side: syn::Side, place: Place) {
        let (spelling, _) = EVENT_SIDES.iter().find(|(_, known)| *known == side).unwrap();
        self.at(spelling, place);
    }

    fn unit(&mut self, unit: Unit) {
        let (spelling, _) = UNITS.iter().find(|(_, known)| *known == unit).unwrap();
        self.at(spelling, Place::Unit);
    }

    fn ty(&mut self, ty: &syn::Type) {
        match &ty.kind {
            syn::TypeKind::Named(name) if BUILT_IN_TYPES.contains(&name.as_str()) || ROUTER_TYPES.contains(&name.as_str()) => self.at(name, Place::Type),
            syn::TypeKind::Named(_) => {}
            syn::TypeKind::Enum(_) => self.at(ENUM, Place::Type),
            syn::TypeKind::List(inner) => {
                self.at(OPEN_LIST, Place::Mark);
                self.at(CLOSE_LIST, Place::Mark);
                self.ty(inner);
            }
            syn::TypeKind::Optional(inner) => {
                self.at(OPTIONAL, Place::Mark);
                self.ty(inner);
            }
            syn::TypeKind::Action(receives) => {
                self.at(ACTION, Place::Type);
                if let Some(inner) = receives {
                    self.at(OPEN, Place::Mark);
                    self.at(CLOSE, Place::Mark);
                    self.ty(inner);
                }
            }
            syn::TypeKind::Map { key, value } => {
                self.at(MAP, Place::Type);
                self.at(OPEN, Place::Mark);
                self.at(COMMA, Place::Mark);
                self.at(CLOSE, Place::Mark);
                self.ty(key);
                self.ty(value);
            }
        }
    }

    fn fields(&mut self, fields: &[syn::Field]) {
        for field in fields {
            self.at(COLON, Place::Mark);
            self.ty(&field.is);
            if let Some(default) = &field.default {
                self.at(EQUALS, Place::Mark);
                self.value(default);
            }
            self.rules(&field.rules);
        }
    }

    fn rules(&mut self, rules: &[syn::Rule]) {
        for rule in rules {
            if RULE_NAMES.contains(&rule.name.text.as_str()) {
                self.at(&rule.name.text, Place::Field);
            }
            if let Some(value) = &rule.value {
                self.at(EQUALS, Place::Mark);
                self.value(value);
            }
        }
    }

    fn parameters(&mut self, parameters: &[syn::Parameter]) {
        self.at(OPEN, Place::Mark);
        self.at(CLOSE, Place::Mark);
        if parameters.len() > 1 {
            self.at(COMMA, Place::Mark);
        }
        for parameter in parameters {
            if parameter.optional {
                self.at(OPTIONAL, Place::Mark);
            }
            if let Some(is) = &parameter.is {
                self.at(COLON, Place::Mark);
                self.ty(is);
            }
        }
    }

    fn arguments(&mut self, arguments: &[syn::Argument]) {
        self.at(OPEN, Place::Mark);
        self.at(CLOSE, Place::Mark);
        if arguments.len() > 1 {
            self.at(COMMA, Place::Mark);
        }
        for argument in arguments {
            if argument.name.is_some() {
                self.at(EQUALS, Place::Mark);
            }
            if argument.spread.is_some() {
                self.at(SPREAD, Place::Mark);
            }
            self.value(&argument.value);
        }
    }

    fn attributes(&mut self, attributes: &[syn::Attribute]) {
        for attribute in attributes {
            self.at(EQUALS, Place::Mark);
            if [ID, SHARED_ELEMENT, ANCHOR, PLACEMENT, OFFSET, FLIP, DISMISS_ATTR, TRAP_FOCUS, FOCUS, BLUR, PRESS, SWIPERIGHT, SWIPELEFT, SWIPEUP, SWIPEDOWN, SWIPE_MODE, SWIPE_THRESHOLD, DRAG_CROSS_AXIS, DRAG_TIMELINE, SCROLL_AXIS, SCROLL_SNAP, SCROLL_SNAP_ALIGN, SCROLL_INDEX, SCROLL_TO, CLASS, DISABLED, LABEL, ROLE, CHECKED, APPEARANCE, MIN, MAX, STEP, COLOR_SCHEME, STATUS_BAR, HOME_BAR, ANIMATION, ENTER_ANIMATION, EXIT_ANIMATION, ANIMATIONEND, ANIMATIONCUE, TRANSITIONEND, PRESENTATIONEND, PRESENTATION_TIMING, SCROLL_TIMELINE, ANIMATION_TIMELINE, ANIMATION_RANGE, FIT, POSTER, AUTOPLAY, MUTED, LOOP, VALUE, CHANGE, SUBMIT, PLACEHOLDER, MAXLENGTH, TYPE, AUTOFOCUS, AUTOCOMPLETE, RETURN_KEY, PRESENTATION, DETENT, SWIPE].contains(&attribute.name.text.as_str()) {
                self.at(&attribute.name.text, Place::Attribute);
            }
            self.value(&attribute.value);
        }
    }

    /// The settings of a line of an `animator`, each a word of it.
    fn animator_settings(&mut self, attributes: &[syn::Attribute]) {
        for attribute in attributes {
            self.at(EQUALS, Place::Mark);
            if [ANIMATION, STATE_ACTION, MOVE_WHEN, MOVE_DURATION, EXIT_TIME].contains(&attribute.name.text.as_str()) {
                self.at(&attribute.name.text, Place::Animator);
            }
            self.value(&attribute.value);
        }
    }

    fn value(&mut self, expr: &syn::Expr) {
        match &expr.kind {
            syn::ExprKind::Number(_) | syn::ExprKind::Percent(_) | syn::ExprKind::TimeOfDay { .. } | syn::ExprKind::Text(_) | syn::ExprKind::Color(_) => {}
            syn::ExprKind::Rem(_) => self.at(REM, Place::Value),
            syn::ExprKind::Duration { unit, .. } | syn::ExprKind::Time { unit, .. } => self.unit(*unit),
            syn::ExprKind::Template(parts) => {
                for part in parts {
                    match part {
                        syn::TemplatePart::Text(_) => {}
                        syn::TemplatePart::Value(value) => self.value(value),
                    }
                }
            }
            syn::ExprKind::Boolean(true) => self.at(TRUE, Place::Value),
            syn::ExprKind::Boolean(false) => self.at(FALSE, Place::Value),
            syn::ExprKind::None => self.at(NONE, Place::Value),
            syn::ExprKind::Name(name) => {
                if VALUE_NAMES.contains(&name.as_str()) {
                    self.at(name, Place::Value);
                }
            }
            syn::ExprKind::List(items) => {
                self.at(OPEN_LIST, Place::Mark);
                self.at(CLOSE_LIST, Place::Mark);
                if items.len() > 1 {
                    self.at(COMMA, Place::Mark);
                }
                items.iter().for_each(|item| self.value(item));
            }
            syn::ExprKind::Field { of, optional, .. } => {
                self.at(if *optional { OPTIONAL_DOT } else { DOT }, Place::Mark);
                self.value(of);
            }
            syn::ExprKind::Index { of, index, at } => {
                if *at {
                    self.at(DOT, Place::Mark);
                } else {
                    self.at(OPEN_LIST, Place::Mark);
                    self.at(CLOSE_LIST, Place::Mark);
                }
                self.value(of);
                self.value(index);
            }
            syn::ExprKind::Call { name, arguments } => {
                if VALUE_NAMES.contains(&name.text.as_str())
                    || CALLED_NAMES.contains(&name.text.as_str())
                    || ROUTER_NAMES.contains(&name.text.as_str())
                    || [LIGHT_DARK, ENV, CALC].contains(&name.text.as_str())
                {
                    self.at(&name.text, Place::Value);
                }
                self.arguments(arguments);
            }
            syn::ExprKind::QualifiedCall { target, arguments, .. } => {
                self.at(DOT, Place::Mark);
                self.value(target);
                self.arguments(arguments);
            }
            syn::ExprKind::Is { value, qualifier, .. } => {
                self.at(IS, Place::Operator);
                if qualifier.is_some() {
                    self.at(DOT, Place::Mark);
                }
                self.value(value);
            }
            syn::ExprKind::Lambda { value, .. } => {
                self.at(LAMBDA, Place::Mark);
                self.value(value);
            }
            syn::ExprKind::Not(inner) => {
                self.at(NOT, Place::Operator);
                self.value(inner);
            }
            syn::ExprKind::Negative(inner) => {
                self.at(MINUS, Place::Operator);
                self.value(inner);
            }
            syn::ExprKind::Binary { operator, left, right } => {
                self.at(spelled(*operator), Place::Operator);
                self.value(left);
                self.value(right);
            }
            syn::ExprKind::If { condition, then, otherwise } => {
                self.at(OPTIONAL, Place::Mark);
                self.at(COLON, Place::Mark);
                self.value(condition);
                self.value(then);
                self.value(otherwise);
            }
            syn::ExprKind::Match { value, cases, chooser } => {
                self.at(MATCH, Place::Value);
                self.value(value);
                self.case_heads(chooser, Place::Value);
                for case in cases {
                    self.pattern(&case.pattern, Place::Value);
                    self.value(&case.value);
                }
            }
        }
    }

    fn pattern(&mut self, pattern: &syn::Pattern, else_place: Place) {
        match pattern {
            syn::Pattern::Name(_) | syn::Pattern::Text(_) | syn::Pattern::Number(_) | syn::Pattern::Some(_) => {}
            syn::Pattern::Variant { qualifier, binders, .. } => {
                if qualifier.is_some() {
                    self.at(DOT, Place::Mark);
                }
                if let Some(binders) = binders {
                    self.at(OPEN, Place::Mark);
                    self.at(CLOSE, Place::Mark);
                    if binders.len() > 1 {
                        self.at(COMMA, Place::Mark);
                    }
                }
            }
            syn::Pattern::None => self.at(NONE, Place::Value),
            syn::Pattern::Else => self.at(ELSE, else_place),
            syn::Pattern::Or(items) => {
                self.at(COMMA, Place::Mark);
                for (_, item) in items {
                    self.pattern(item, else_place);
                }
            }
        }
    }

    /// What a line runs: a line of an action, or what an `on` line or
    /// a task's schedule runs.
    fn runs(&mut self, call: &syn::Expr) {
        match &call.kind {
            syn::ExprKind::Name(name) if REQUESTS.contains(&name.as_str()) => self.at(name, Place::Action),
            syn::ExprKind::Call { name, arguments } => {
                if REQUESTS.contains(&name.text.as_str()) {
                    self.at(&name.text, Place::Action);
                }
                self.arguments(arguments);
            }
            _ => self.value(call),
        }
    }

    fn steps(&mut self, steps: &[syn::Step]) {
        for step in steps {
            match step {
                syn::Step::Assign { value, .. } => {
                    self.at(EQUALS, Place::Mark);
                    self.value(value);
                }
                syn::Step::Call { call, .. } => self.runs(call),
                syn::Step::Send { call, .. } => {
                    self.at(SEND, Place::Action);
                    self.at(EQUALS, Place::Mark);
                    self.runs(call);
                }
                syn::Step::Let { is, value, .. } => {
                    self.at(LET, Place::Action);
                    if let Some(is) = is {
                        self.at(COLON, Place::Mark);
                        self.ty(is);
                    }
                    self.at(EQUALS, Place::Mark);
                    self.value(value);
                }
                syn::Step::Refresh { .. } => self.at(REFRESH, Place::Action),
                syn::Step::Fire { .. } => self.at(FIRE, Place::Action),
                syn::Step::Haptic { preset, intensity, .. } => {
                    self.at(HAPTIC, Place::Action);
                    self.value(preset);
                    if let Some(intensity) = intensity {
                        self.at(INTENSITY, Place::Action);
                        self.at(EQUALS, Place::Mark);
                        self.value(intensity);
                    }
                }
                syn::Step::If { condition, then, otherwise, .. } => {
                    self.at(IF, Place::Action);
                    self.value(condition);
                    self.steps(then);
                    if let Some(otherwise) = otherwise {
                        self.at(ELSE, Place::Action);
                        self.steps(&otherwise.steps);
                    }
                }
                syn::Step::IfCase { head, then, otherwise, .. } => {
                    self.at(IF, Place::Action);
                    self.at(CASE, Place::Action);
                    self.pattern(&head.pattern, Place::Action);
                    self.at(EQUALS, Place::Mark);
                    self.value(&head.value);
                    self.steps(then);
                    if let Some(otherwise) = otherwise {
                        self.at(ELSE, Place::Action);
                        self.steps(&otherwise.steps);
                    }
                }
                syn::Step::Match { value, cases, chooser, .. } => {
                    self.at(MATCH, Place::Action);
                    self.value(value);
                    self.case_heads(chooser, Place::Action);
                    for case in cases {
                        self.pattern(&case.pattern, Place::Action);
                        self.steps(&case.steps);
                    }
                }
            }
        }
    }

    fn operation_steps(&mut self, steps: &[syn::OperationStep]) {
        for step in steps {
            match step {
                syn::OperationStep::Let { is, value, .. } => {
                    self.at(LET, Place::Action);
                    if let Some(is) = is {
                        self.at(COLON, Place::Mark);
                        self.ty(is);
                    }
                    self.at(EQUALS, Place::Mark);
                    self.value(value);
                }
                syn::OperationStep::If { condition, then, otherwise, .. } => {
                    self.at(IF, Place::Action);
                    self.value(condition);
                    self.operation_steps(then);
                    if let Some(otherwise) = otherwise {
                        self.at(ELSE, Place::Action);
                        self.operation_steps(&otherwise.steps);
                    }
                }
                syn::OperationStep::IfCase { head, then, otherwise, .. } => {
                    self.at(IF, Place::Action);
                    self.at(CASE, Place::Action);
                    self.pattern(&head.pattern, Place::Action);
                    self.at(EQUALS, Place::Mark);
                    self.value(&head.value);
                    self.operation_steps(then);
                    if let Some(otherwise) = otherwise {
                        self.at(ELSE, Place::Action);
                        self.operation_steps(&otherwise.steps);
                    }
                }
                syn::OperationStep::Match { subject, cases, .. } => {
                    self.at(MATCH, Place::Action);
                    self.value(subject);
                    for case in cases {
                        self.at(CASE, Place::Action);
                        self.pattern(&case.pattern, Place::Action);
                        self.operation_steps(&case.steps);
                    }
                }
                syn::OperationStep::Expr { value, .. } => self.value(value),
            }
        }
    }

    fn nodes(&mut self, nodes: &[syn::Node]) {
        for node in nodes {
            match node {
                syn::Node::Element(element) => {
                    // A use names the author's component, which is no
                    // word of the language, and a tag a library
                    // declares is that library's name, not a word.
                    let library_tag = crate::library::LIBRARIES.iter().any(|(_, text)| text.lines().any(|line| line.strip_prefix(TAG).and_then(|rest| rest.strip_prefix(' ')).is_some_and(|rest| rest.split_whitespace().next() == Some(element.tag.text.as_str()))));
                    if element.tag.text == CHILDREN {
                        self.at(CHILDREN, Place::View);
                    } else if element.tag.text == OVERRIDE {
                        self.at(OVERRIDE, Place::View);
                    } else if !element.tag.text.starts_with(|first: char| first.is_ascii_uppercase()) && !library_tag {
                        self.at(&element.tag.text, Place::Tag);
                    }
                    if let Some(arguments) = &element.arguments {
                        self.arguments(arguments);
                    }
                    if let Some(content) = &element.content {
                        self.value(content);
                    }
                    self.attributes(&element.attributes);
                    // An `svg`'s parts are SVG's own tags and names,
                    // read by the drawing (`crate::check`'s `svg`),
                    // not words of the language.
                    if element.tag.text != SVG {
                        self.nodes(&element.children);
                    }
                }
                syn::Node::If { keep, condition, then, otherwise, .. } => {
                    if *keep {
                        self.at(KEEP, Place::View);
                    }
                    self.at(IF, Place::View);
                    self.value(condition);
                    self.nodes(then);
                    if let Some(otherwise) = otherwise {
                        self.at(ELSE, Place::View);
                        self.nodes(&otherwise.nodes);
                    }
                }
                syn::Node::IfCase { keep, head, then, otherwise, .. } => {
                    if *keep {
                        self.at(KEEP, Place::View);
                    }
                    self.at(IF, Place::View);
                    self.at(CASE, Place::View);
                    self.pattern(&head.pattern, Place::View);
                    self.at(EQUALS, Place::Mark);
                    self.value(&head.value);
                    self.nodes(then);
                    if let Some(otherwise) = otherwise {
                        self.at(ELSE, Place::View);
                        self.nodes(&otherwise.nodes);
                    }
                }
                syn::Node::For { index, list, attributes, body, .. } => {
                    self.at(FOR, Place::View);
                    if index.is_some() {
                        self.at(COMMA, Place::Mark);
                    }
                    self.at(IN, Place::View);
                    self.value(list);
                    if attributes.iter().any(|attribute| attribute.name.text == KEY) {
                        self.at(KEY, Place::Attribute);
                    }
                    self.attributes(attributes);
                    self.nodes(body);
                }
                syn::Node::Match { value, cases, chooser, .. } => {
                    self.at(MATCH, Place::View);
                    self.value(value);
                    self.case_heads(chooser, Place::View);
                    for case in cases {
                        self.pattern(&case.pattern, Place::View);
                        self.nodes(&case.nodes);
                    }
                }
            }
        }
    }

    fn task(&mut self, task: &syn::Task) {
        if let Some(when) = &task.when {
            self.at(WHEN, Place::Task);
            self.value(when);
        }
        if !task.needs.is_empty() {
            self.at(NEEDS, Place::Top);
            if task.needs.items.len() > 1 {
                self.at(COMMA, Place::Mark);
            }
        }
        if let Some(key) = &task.key {
            self.at(KEY, Place::Task);
            self.at(EQUALS, Place::Mark);
            self.value(key);
        }
        let Some(schedule) = &task.schedule else { return };
        match &schedule.runs {
            syn::Runs::After(length) => {
                self.at(AFTER, Place::Task);
                self.unit(length.unit);
            }
            syn::Runs::AfterNext { .. } => [AFTER, NEXT].iter().for_each(|word| self.at(word, Place::Task)),
            syn::Runs::Every(length) => {
                self.at(EVERY, Place::Task);
                self.unit(length.unit);
            }
            syn::Runs::Change => self.at(CHANGE, Place::Task),
        }
        if let Some(within) = &schedule.within {
            self.at(WITHIN, Place::Top);
            self.unit(within.unit);
        }
        if schedule.otherwise.is_some() {
            self.at(ELSE, Place::Step);
        }
        if schedule.once.is_some() {
            self.at(ONCE, Place::Task);
            self.at(OPEN, Place::Mark);
            self.at(CLOSE, Place::Mark);
        }
        self.at(OPEN, Place::Mark);
        if !matches!(schedule.runs, syn::Runs::Change) {
            self.at(COMMA, Place::Mark);
        }
        self.runs(&schedule.action);
        self.at(CLOSE, Place::Mark);
    }

    fn test_step(&mut self, step: &syn::TestStep) {
        let step_words = |found: &mut Self, words: &[&str]| words.iter().for_each(|word| found.at(word, Place::Step));
        match &step.does {
            syn::Does::Given { read, value } => {
                step_words(self, &[GIVEN]);
                self.at(EQUALS, Place::Mark);
                self.value(read);
                self.value(value);
            }
            syn::Does::ClockTo(_) => step_words(self, &[CLOCK, TO]),
            syn::Does::ClockBy(length) => {
                step_words(self, &[CLOCK, PLUS]);
                self.unit(length.unit);
            }
            syn::Does::Heard { fields, .. } => {
                step_words(self, &[EVENT]);
                self.attributes(fields);
            }
            syn::Does::Wait(length) => {
                step_words(self, &[WAIT]);
                self.unit(length.unit);
            }
            syn::Does::Tap { twice, .. } => {
                step_words(self, &[TAP]);
                if *twice {
                    step_words(self, &[TWICE]);
                }
            }
            syn::Does::Press(_) => step_words(self, &[PRESS]),
            syn::Does::PressKey(_) => step_words(self, &[PRESS, KEY]),
            syn::Does::Focus(_) => step_words(self, &[FOCUS]),
            syn::Does::Blur(_) => step_words(self, &[BLUR]),
            syn::Does::Type { typed: syn::Typed::Text(_), .. } => step_words(self, &[TYPE]),
            syn::Does::Type { typed: syn::Typed::Key(_), .. } => step_words(self, &[TYPE, KEY]),
            syn::Does::Slide { .. } => step_words(self, &[SLIDE]),
            syn::Does::Select { .. } => step_words(self, &[SELECT]),
            syn::Does::Swipe => step_words(self, &[SWIPE]),
            syn::Does::SwipeBack => step_words(self, &[SWIPE, BACK]),
            syn::Does::SwipeElement { direction, .. } => step_words(self, &[SWIPE, direction.word()]),
            syn::Does::Flick { direction, .. } => step_words(self, &[FLICK, direction.word()]),
            syn::Does::Scroll { .. } => step_words(self, &[SCROLL, BY]),
            syn::Does::ScrollTo { .. } => step_words(self, &[SCROLL, TO]),
            syn::Does::Drag { .. } => step_words(self, &[DRAG, BY]),
            syn::Does::PullSheet { .. } => step_words(self, &[PULL, SHEET, BY]),
            syn::Does::Back => step_words(self, &[BACK]),
            syn::Does::Navigate { refused: false, .. } => step_words(self, &[NAVIGATE]),
            syn::Does::Navigate { refused: true, .. } => step_words(self, &[NAVIGATE, REFUSED]),
            syn::Does::Provide(needs) => {
                step_words(self, &[PROVIDE]);
                if needs.items.len() > 1 {
                    self.at(COMMA, Place::Mark);
                }
            }
            syn::Does::AppCloses => step_words(self, &[APP, CLOSES]),
            syn::Does::AppOpens => step_words(self, &[APP, OPENS]),
            syn::Does::ExpectRoute(Some(_)) => step_words(self, &[EXPECT, ROUTE]),
            syn::Does::ExpectRoute(None) => step_words(self, &[EXPECT, ROUTE, NONE]),
            syn::Does::ExpectOwed(_) => step_words(self, &[EXPECT, OWED]),
            syn::Does::ExpectHeld(side) => {
                step_words(self, &[EXPECT, HELD]);
                self.side(side.side, Place::Step);
            }
            syn::Does::ExpectEnded => step_words(self, &[EXPECT, ENDED]),
            syn::Does::ExpectState { read, equal, value } => {
                let compared = if *equal { spelled(Operator::Equal) } else { spelled(Operator::NotEqual) };
                step_words(self, &[EXPECT, STATE, compared]);
                self.value(read);
                self.value(value);
            }
            syn::Does::ExpectStateIs { read, qualifier, .. } => {
                step_words(self, &[EXPECT, STATE]);
                self.at(IS, Place::Operator);
                if qualifier.is_some() {
                    self.at(DOT, Place::Mark);
                }
                self.value(read);
            }
            syn::Does::ExpectSaved { read, equal, value } => {
                let compared = if *equal { spelled(Operator::Equal) } else { spelled(Operator::NotEqual) };
                step_words(self, &[EXPECT, SAVED, compared]);
                self.value(read);
                self.value(value);
            }
            syn::Does::ExpectSavedIs { read, qualifier, .. } => {
                step_words(self, &[EXPECT, SAVED]);
                self.at(IS, Place::Operator);
                if qualifier.is_some() {
                    self.at(DOT, Place::Mark);
                }
                self.value(read);
            }
            syn::Does::ExpectAsked { not, ask } => {
                step_words(self, &[EXPECT, STATE]);
                if *not {
                    step_words(self, &[NOT]);
                }
                self.value(ask);
            }
            syn::Does::ExpectText { value, .. } => {
                step_words(self, &[EXPECT, TEXT, spelled(Operator::Equal)]);
                self.value(value);
            }
            syn::Does::ExpectHas(_) => step_words(self, &[EXPECT, HAS]),
            syn::Does::ExpectMissing(_) => step_words(self, &[EXPECT, MISSING]),
            syn::Does::ExpectFocused(Some(_)) => step_words(self, &[EXPECT, FOCUSED]),
            syn::Does::ExpectFocused(None) => step_words(self, &[EXPECT, FOCUSED, NONE]),
            syn::Does::Offline => step_words(self, &[OFFLINE]),
            syn::Does::Online => step_words(self, &[ONLINE]),
            syn::Does::Answers { value, fields, .. } => {
                step_words(self, &[ANSWERS]);
                if let Some(value) = value {
                    self.value(value);
                }
                self.attributes(fields);
            }
            syn::Does::Fails { fields, .. } => {
                step_words(self, &[FAILS]);
                self.attributes(fields);
            }
            syn::Does::On(_) => step_words(self, &[ON]),
            syn::Does::ExpectSent { fields, paths, .. } => {
                step_words(self, &[EXPECT, SENT]);
                self.attributes(fields);
                if paths.iter().any(|path| !path.is_empty()) {
                    self.at(DOT, Place::Mark);
                }
            }
            syn::Does::ExpectNotSent(_) => step_words(self, &[EXPECT, NOT, SENT]),
            syn::Does::Call { fields, .. } => {
                step_words(self, &[CALL]);
                self.attributes(fields);
            }
            syn::Does::ExpectCalled { fields, .. } => {
                step_words(self, &[EXPECT, CALLED]);
                self.attributes(fields);
            }
            syn::Does::ExpectNotCalled(_) => step_words(self, &[EXPECT, NOT, CALLED]),
            syn::Does::ExpectHaptic { intensity, .. } => {
                step_words(self, &[EXPECT, HAPTIC]);
                if let Some(intensity) = intensity {
                    self.at(INTENSITY, Place::Step);
                    self.at(EQUALS, Place::Mark);
                    self.value(intensity);
                }
            }
            syn::Does::ExpectNotHaptic(_) => step_words(self, &[EXPECT, NOT, HAPTIC]),
            syn::Does::ExpectStatusBar(_) => step_words(self, &[EXPECT, STATUS_BAR]),
            syn::Does::ExpectHomeBar(_) => step_words(self, &[EXPECT, HOME_BAR]),
            // What `prefer` names and its value, and the numbers, hold
            // no word of the table.
            syn::Does::Size { .. } => step_words(self, &[SIZE]),
            syn::Does::Prefer(_) => step_words(self, &[PREFER]),
            syn::Does::TextSize(_) => step_words(self, &[TEXT_SIZE]),
        }
        for pacing in &step.pacing {
            step_words(self, &[pacing.kind.word()]);
            self.at(EQUALS, Place::Mark);
            match pacing.kind {
                syn::StepPacingKind::Hold(length) | syn::StepPacingKind::Duration(length) | syn::StepPacingKind::At(length) => {
                    self.unit(length.unit);
                }
                syn::StepPacingKind::From { .. } => {}
            }
        }
    }

    /// `place` is where the declaration is written: the top of a
    /// file, or inside a component for what the reader reads there.
    fn declaration(&mut self, declaration: &syn::Declaration, place: Place) {
        match declaration {
            syn::Declaration::Component(component) => {
                self.at(COMPONENT, place);
                if component.transferable.is_some() {
                    self.at(TRANSFERABLE, Place::Top);
                }
                component.members.iter().for_each(|member| self.member(member));
            }
            syn::Declaration::Shape(shape) => {
                self.at(SHAPE, place);
                self.rules(&shape.rules);
                self.fields(&shape.fields);
            }
            syn::Declaration::Enum(decl) => {
                self.at(ENUM, place);
                for variant in &decl.variants {
                    if !variant.fields.is_empty() {
                        self.at(OPEN, Place::Mark);
                        self.at(CLOSE, Place::Mark);
                        if variant.fields.len() > 1 {
                            self.at(COMMA, Place::Mark);
                        }
                        for field in &variant.fields {
                            self.at(COLON, Place::Mark);
                            self.ty(&field.is);
                        }
                    }
                }
            }
            syn::Declaration::TypeAlias(alias) => {
                self.at(TYPE, place);
                self.at(EQUALS, Place::Mark);
                self.ty(&alias.is);
            }
            syn::Declaration::Resource(resource) => {
                self.at(RESOURCE, place);
                if let Some(at) = resource.place {
                    self.side(at.side, Place::Signature);
                }
                self.at(COLON, Place::Mark);
                self.ty(&resource.is);
                if resource.retry.is_some() {
                    self.at(RETRY, Place::Component);
                }
                if resource.transient.is_some() {
                    self.at(TRANSIENT, Place::Component);
                }
            }
            syn::Declaration::Send(send) => {
                self.at(sent_word(send.source), place);
                if let Some(at) = send.place {
                    self.side(at.side, Place::Signature);
                }
                self.parameters(&send.parameters);
                if let Some(answer) = &send.answer {
                    self.at(COLON, Place::Mark);
                    self.ty(answer);
                }
                if let Some(body) = &send.body {
                    self.steps(&body.steps);
                    if let Some(answer) = &body.answer {
                        self.value(answer);
                    }
                }
            }
            syn::Declaration::Function(function) => {
                self.at(FN, place);
                self.parameters(&function.parameters);
                self.at(COLON, Place::Mark);
                self.ty(&function.returns);
                self.at(EQUALS, Place::Mark);
                self.value(&function.body);
            }
            syn::Declaration::Operation(operation) => {
                self.at(OPERATION, place);
                self.parameters(&operation.parameters);
                self.at(COLON, Place::Mark);
                self.ty(&operation.returns);
                self.operation_steps(&operation.steps);
            }
            syn::Declaration::Derive(derive) => {
                self.at(DERIVE, place);
                self.at(EQUALS, Place::Mark);
                self.value(&derive.value);
            }
            syn::Declaration::Style(style) => {
                self.at(STYLE, place);
                if style.from.is_some() {
                    self.at(FROM, place);
                }
                self.attributes(&style.attributes);
                for part in &style.parts {
                    self.at(COLON, Place::Mark);
                    self.at(&part.name.text, Place::Style);
                    for attribute in &part.attributes {
                        if attribute.name.text == PRESS_SCALE {
                            self.at(PRESS_SCALE, Place::Style);
                        }
                    }
                    self.attributes(&part.attributes);
                }
            }
            syn::Declaration::Theme(theme) => {
                self.at(THEME, place);
                for token in &theme.tokens {
                    self.at(EQUALS, Place::Mark);
                    if token.dark.is_some() {
                        for (text, place) in [(LIGHT_DARK, Place::Value), (OPEN, Place::Mark), (COMMA, Place::Mark), (CLOSE, Place::Mark)] {
                            self.at(text, place);
                        }
                    }
                }
            }
            syn::Declaration::Font(font) => {
                self.at(FONT, place);
                for _ in &font.faces {
                    self.at(EQUALS, Place::Mark);
                }
            }
            syn::Declaration::Tag(tag) => {
                self.at(TAG, place);
                self.attributes(&tag.attributes);
                self.fields(&tag.fields);
            }
            syn::Declaration::Keyframes(keyframes) => {
                self.at(KEYFRAMES, place);
                self.attributes(&keyframes.attributes);
                for heading in &keyframes.headings {
                    for attribute in &heading.attributes {
                        self.at(EQUALS, Place::Mark);
                        match &attribute.value {
                            syn::HeadingValue::Time { unit, .. } => self.unit(*unit),
                            syn::HeadingValue::Percent(_) => {}
                            syn::HeadingValue::Other(expr) => self.value(expr),
                        }
                    }
                }
                for frame in keyframes.frames.iter().chain(keyframes.headings.iter().flat_map(|heading| &heading.frames)) {
                    self.attributes(&frame.attributes);
                }
                for track in &keyframes.haptics {
                    self.at(HAPTIC, Place::Animator);
                    self.attributes(&track.attributes);
                    for pulse in &track.pulses {
                        self.attributes(&pulse.attributes);
                    }
                }
            }
            syn::Declaration::Haptic(haptic) => {
                self.at(HAPTIC, place);
                match &haptic.body {
                    syn::HapticBody::Preset { intensity, .. } => {
                        self.at(EQUALS, Place::Mark);
                        if let Some(intensity) = intensity {
                            self.at(INTENSITY, place);
                            self.at(EQUALS, Place::Mark);
                            self.value(intensity);
                        }
                    }
                    syn::HapticBody::Pattern { pulses } => {
                        for pulse in pulses {
                            self.attributes(&pulse.attributes);
                        }
                    }
                }
            }
            syn::Declaration::Event(event) => {
                self.at(EVENT, place);
                if let Some(at) = event.place {
                    self.side(at.side, Place::Signature);
                }
                self.parameters(&event.parameters);
                if let Some(answer) = &event.answer {
                    self.at(COLON, Place::Mark);
                    self.ty(answer);
                }
            }
        }
    }

    fn member(&mut self, member: &syn::Member) {
        match member {
            syn::Member::Props { fields, .. } => {
                self.at(PROPS, Place::Component);
                self.fields(fields);
            }
            syn::Member::State(state) => {
                self.at(STATE, Place::Component);
                if let Some(is) = &state.is {
                    self.at(COLON, Place::Mark);
                    self.ty(is);
                }
                self.at(EQUALS, Place::Mark);
                self.value(&state.value);
                if !state.persist.is_empty() {
                    self.at(PERSIST, Place::Component);
                }
            }
            syn::Member::Derive(derive) => {
                self.at(DERIVE, Place::Component);
                self.at(EQUALS, Place::Mark);
                self.value(&derive.value);
            }
            syn::Member::Action(action) => {
                self.at(ACTION, Place::Component);
                if !action.receives.is_empty() {
                    self.at(OPEN, Place::Mark);
                    self.at(CLOSE, Place::Mark);
                    self.fields(&action.receives);
                }
                if !action.needs.is_empty() {
                    self.at(NEEDS, Place::Top);
                    if action.needs.items.len() > 1 {
                        self.at(COMMA, Place::Mark);
                    }
                }
                self.steps(&action.steps);
            }
            syn::Member::View { nodes, .. } => {
                self.at(VIEW, Place::Component);
                self.nodes(nodes);
            }
            syn::Member::Slot { .. } => {
                self.at(SLOT, Place::Component);
            }
            syn::Member::Table(table) => {
                self.at(ROUTES, Place::Top);
                self.table(table);
            }
            syn::Member::Goal(goal) => {
                self.goal(goal);
            }
            syn::Member::Task(task) => {
                self.at(TASK, Place::Component);
                self.task(task);
            }
            syn::Member::Hearing(hearing) => {
                self.at(ON, Place::Root);
                if !hearing.needs.is_empty() {
                    self.at(NEEDS, Place::Top);
                    if hearing.needs.items.len() > 1 {
                        self.at(COMMA, Place::Mark);
                    }
                }
                if let Some(within) = &hearing.within {
                    self.at(WITHIN, Place::Top);
                    self.unit(within.unit);
                }
                if hearing.otherwise.is_some() {
                    self.at(ELSE, Place::Step);
                }
                match hearing.limit {
                    syn::Limit::None => {}
                    syn::Limit::Once(_) => {
                        self.at(ONCE, Place::Hearing);
                        self.at(OPEN, Place::Mark);
                        self.at(CLOSE, Place::Mark);
                    }
                    syn::Limit::Per(length) => {
                        [ONCE, PER].iter().for_each(|word| self.at(word, Place::Hearing));
                        [OPEN, COMMA, EQUALS, CLOSE].iter().for_each(|mark| self.at(mark, Place::Mark));
                        self.unit(length.unit);
                    }
                }
                if let Some(action) = &hearing.action {
                    self.runs(action);
                }
            }
            syn::Member::Animator(animator) => {
                self.at(ANIMATOR, Place::Component);
                for layer in &animator.layers {
                    self.at(LAYER, Place::Animator);
                    for line in &layer.lines {
                        match &line.kind {
                            syn::AnimatorLineKind::Entry => self.at(ENTRY, Place::Animator),
                            syn::AnimatorLineKind::Any => self.at(ANY, Place::Animator),
                            syn::AnimatorLineKind::State(_) => self.at(STATE, Place::Animator),
                            syn::AnimatorLineKind::Blend(_) => self.at(BLEND, Place::Animator),
                            syn::AnimatorLineKind::Mix(_) => self.at(MIX, Place::Animator),
                        }
                        self.animator_settings(&line.attributes);
                        for one in &line.moves {
                            self.at(MOVE_TO, Place::Animator);
                            self.animator_settings(&one.attributes);
                        }
                    }
                }
            }
            syn::Member::Test(test) => {
                self.at(TEST, Place::Component);
                test.steps.iter().for_each(|step| self.test_step(step));
            }
            syn::Member::Resource(resource) => self.declaration(&syn::Declaration::Resource(resource.clone()), Place::Component),
            syn::Member::Send(send) => self.declaration(&syn::Declaration::Send(send.clone()), Place::Component),
            syn::Member::Mutation(mutation) => {
                self.at(MUTATION, Place::Component);
                self.at(COLON, Place::Mark);
                self.ty(&mutation.is);
                match mutation.mode.map(|mode| mode.mode) {
                    Some(syn::Mode::Latest) => self.at(LATEST, Place::Component),
                    Some(syn::Mode::Queue) => self.at(QUEUE, Place::Component),
                    Some(syn::Mode::Parallel) => self.at(PARALLEL, Place::Component),
                    None => {}
                }
                if !mutation.refreshes.is_empty() {
                    self.at(REFRESHES, Place::Component);
                }
                if mutation.refreshes.len() > 1 {
                    self.at(COMMA, Place::Mark);
                }
                if mutation.then.is_some() {
                    self.at(THEN, Place::Component);
                }
                if mutation.else_action.is_some() {
                    self.at(ELSE, Place::Component);
                }
            }
            syn::Member::Asked(asked) => {
                self.at(RESOURCE, Place::Component);
                if let Some(is) = &asked.is {
                    self.at(COLON, Place::Mark);
                    self.ty(is);
                }
                self.at(EQUALS, Place::Mark);
                self.value(&asked.call);
                if let Some(when) = &asked.when {
                    self.at(WHEN, Place::Component);
                    self.value(when);
                }
                if let Some(retry) = &asked.retry {
                    self.at(RETRY, Place::Component);
                    self.at(EQUALS, Place::Mark);
                    if let syn::ExprKind::Call { name, arguments } = &retry.policy.kind {
                        if name.text == BACKOFF {
                            self.at(BACKOFF, Place::Component);
                        }
                        self.at(OPEN, Place::Mark);
                        if arguments.len() > 1 {
                            self.at(COMMA, Place::Mark);
                        }
                        for argument in arguments {
                            if argument.name.is_some() {
                                self.at(EQUALS, Place::Mark);
                            }
                            self.value(&argument.value);
                        }
                        self.at(CLOSE, Place::Mark);
                    } else {
                        self.value(&retry.policy);
                    }
                }
                if asked.transient.is_some() {
                    self.at(TRANSIENT, Place::Component);
                }
            }
        }
    }

    /// The words of each case's head of a `match` at `place`, as
    /// written: `case`, and the mark after its pattern.
    fn case_heads(&mut self, chooser: &syn::Chooser, place: Place) {
        for case in &chooser.cases {
            if case.word {
                self.at(CASE, place);
            }
            match case.mark {
                syn::CaseMark::None => {}
                syn::CaseMark::Arrow => self.at(ARROW, Place::Mark),
                syn::CaseMark::Lambda => self.at(LAMBDA, Place::Mark),
                syn::CaseMark::Colon => self.at(COLON, Place::Mark),
            }
        }
    }

    /// The rows of a `routes` table: a name and a quoted path each,
    /// which hold no word.
    /// A table's rows are names the author chooses, but for the row
    /// named `notfound`.
    fn table(&mut self, table: &syn::RouteTable) {
        if table.rows.iter().any(|row| row.name.text == NOTFOUND) {
            self.at(NOTFOUND, Place::Top);
        }
        if table.rows.iter().any(|row| row.surface_at.is_some()) {
            self.at(SURFACE, Place::Attribute);
            self.at(EQUALS, Place::Mark);
        }
    }

    fn goal(&mut self, goal: &syn::Goal) {
        self.at(GOAL, Place::Top);
        if let Some(limit) = &goal.within {
            if limit.within {
                self.at(WITHIN, Place::Top);
            }
            match &limit.kind {
                syn::GoalLimitKind::Duration(length) => self.unit(length.unit),
                syn::GoalLimitKind::Time { unit, .. } => self.unit(*unit),
                syn::GoalLimitKind::Negative | syn::GoalLimitKind::Missing => {}
            }
        }
    }

    fn file(&mut self, file: &syn::File) {
        for used in &file.uses {
            if used.exported {
                self.at(EXPORT, Place::Top);
            }
            self.at(USE, Place::Top);
            self.at(FROM, Place::Top);
            if used.names.iter().any(|item| item.alias.is_some()) {
                self.at(AS, Place::Top);
            }
            if used.names.len() > 1 {
                self.at(COMMA, Place::Mark);
            }
        }
        for table in &file.tables {
            self.at(ROUTES, Place::Top);
            self.table(table);
        }
        for goal in &file.goals {
            self.goal(goal);
        }
        for (idx, declaration) in file.declarations.iter().enumerate() {
            if file.is_declaration_exported(idx) {
                self.at(EXPORT, Place::Top);
            }
            self.declaration(declaration, Place::Top);
        }
        // A test file's lines before its tests are steps' words.
        file.settings.iter().for_each(|setting| self.test_step(setting));
        for test in &file.tests {
            self.at(TEST, Place::Top);
            test.steps.iter().for_each(|step| self.test_step(step));
        }
        for take in &file.takes {
            self.at(TAKE, Place::Top);
            take.steps.iter().for_each(|step| self.test_step(step));
        }
        for preview in &file.previews {
            self.at(PREVIEW, Place::Top);
            self.nodes(&preview.nodes);
        }
        for person in &file.people {
            self.at(PERSON, Place::Top);
            for line in &person.given {
                self.at(GIVEN, Place::Step);
                self.at(EQUALS, Place::Mark);
                self.value(&line.read);
                self.value(&line.value);
            }
        }
    }
}

/// Every word the reader reads in the table's programs, at each place
/// it reads it there, has a row at that place.
#[test]
fn each_place_the_reader_reads_a_word_has_its_row() {
    let mut programs: Vec<Program> = Vec::new();
    for row in all() {
        if !programs.contains(&row.example) {
            programs.push(row.example);
        }
    }
    let mut missing = Vec::new();
    for program in &programs {
        for file in program.files {
            let parsed = crate::read(file.text);
            assert!(parsed.refusals.is_empty(), "the reader refuses {}: {:?}", file.path, parsed.refusals);
            let mut found = Found::default();
            found.file(&parsed.file);
            for (text, place) in found.0 {
                let first = file.text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
                let gap = format!("`{text}` at {} (in the file that starts `{first}`)", place.name());
                if !has(&text, place) && !missing.contains(&gap) {
                    missing.push(gap);
                }
            }
        }
    }
    assert!(missing.is_empty(), "read with no row for that place:\n{}", missing.join("\n"));
}

/// Every collected word group file has non-empty, unique `(text, place)` rows.
#[test]
fn each_word_group_file_has_unique_non_empty_words() {
    let mut seen: std::collections::HashMap<(&'static str, Place), &'static str> = std::collections::HashMap::new();
    for &(file, rows) in groups::GROUP_FILES {
        assert!(!rows.is_empty(), "{file} defines an empty WORDS slice");
        for row in rows {
            assert!(!row.text.is_empty(), "{file} has an empty word spelling at {}", row.place.name());
            if let Some(prev) = seen.insert((row.text, row.place), file) {
                panic!("duplicate word `{}` at {} in {prev} and {file}", row.text, row.place.name());
            }
        }
    }
}

/// Every collected look family file has non-empty, unique property names.
#[test]
fn each_look_file_has_unique_non_empty_properties() {
    let mut seen: std::collections::HashMap<&'static str, &'static str> = std::collections::HashMap::new();
    for &(file, rows) in looks::LOOK_FILES {
        assert!(!rows.is_empty(), "{file} defines an empty LOOK slice");
        for &(property, _) in rows {
            assert!(!property.is_empty(), "{file} has an empty look property name");
            if let Some(prev) = seen.insert(property, file) {
                panic!("duplicate look property `{property}` in {prev} and {file}");
            }
        }
    }
}

/// `LOOK_INITIAL` covers every `LOOK` property exactly once with non-empty Nux source text.
#[test]
fn look_initial_covers_every_look_property() {
    let look_names: std::collections::BTreeSet<&str> = LOOK.iter().map(|(name, _)| *name).collect();
    let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for &(name, value) in LOOK_INITIAL {
        assert!(!value.is_empty(), "`{name}` has an empty initial value");
        assert!(seen.insert(name), "duplicate `{name}` in LOOK_INITIAL");
    }
    assert_eq!(seen, look_names, "LOOK_INITIAL must match LOOK 1-to-1");
    assert_eq!(look_initial("row", "flex-direction"), Some("row"));
    assert_eq!(look_initial("column", "flex-direction"), Some("column"));
    assert_eq!(look_initial("spacer", "flex-grow"), Some("1"));
    assert_eq!(look_initial("box", "flex-grow"), Some("0"));
    assert_eq!(look_initial("image", "overflow"), Some("clip"));
    assert_eq!(look_initial("column", "overflow"), Some("visible"));
}

/// `look_applies` and `tag_attributes` reflect tag-specific rules.
#[test]
fn look_applies_and_tag_attributes_reflect_tags() {
    assert!(look_applies("text", "font-size"));
    assert!(look_applies("input", "font-size"));
    assert!(look_applies("button", "font-size"));
    assert!(!look_applies("image", "font-size"));
    assert!(!look_applies("column", "font-size"));
    assert!(look_applies("column", "color"));
    assert!(look_applies("column", "gap"));
    assert!(!look_applies("text", "gap"));
    assert!(!look_applies("unknown", "opacity"));

    assert!(TAG_ATTRIBUTES.contains(&"class"));
    assert!(TAG_ATTRIBUTES.contains(&"fit"));
    assert!(tag_attributes("image").contains(&"fit"));
    assert!(!tag_attributes("symbol").contains(&"fit"));
    assert!(tag_attributes("input").contains(&"placeholder"));
    assert!(!tag_attributes("input").contains(&"press"));
    assert!(tag_attributes("button").contains(&"checked"));
    assert!(tag_attributes("scroll").contains(&"scroll-timeline"));
    assert!(!tag_attributes("scroll").contains(&"swiperight"));
    assert!(tag_attributes("video").contains(&"poster"));
    assert!(tag_attributes("svg").contains(&"viewBox"));
}

/// `KEYABLE_PROPERTIES` covers every `KEYED` property exactly once and
/// `keyable_applies` distinguishes view tags, `svg`, and SVG parts.
#[test]
fn keyable_properties_cover_keyed_and_apply_per_tag() {
    let keyed_names: std::collections::BTreeSet<&str> = KEYED.iter().copied().collect();
    let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for prop in KEYABLE_PROPERTIES {
        assert!(seen.insert(prop.name), "duplicate `{}` in KEYABLE_PROPERTIES", prop.name);
        assert!(!prop.kind.as_str().is_empty());
    }
    assert_eq!(seen, keyed_names, "KEYABLE_PROPERTIES must match KEYED 1-to-1");

    assert!(keyable_applies("box", "opacity"));
    assert!(keyable_applies("box", "translate"));
    assert!(!keyable_applies("box", "font-size"));
    assert!(!keyable_applies("box", "d"));
    assert!(!keyable_applies("box", "fill"));
    assert!(keyable_applies("text", "font-size"));
    assert!(keyable_applies("svg", "fill"));
    assert!(keyable_applies("svg", "opacity"));
    assert!(!keyable_applies("svg", "d"));
    assert!(keyable_applies("path", "d"));
    assert!(keyable_applies("path", "fill"));
    assert!(keyable_applies("path", "opacity"));
    assert!(!keyable_applies("path", "background-color"));
    assert!(!keyable_applies("circle", "d"));
    assert!(keyable_applies("circle", "stroke"));
    assert!(!keyable_properties("text").is_empty());

    // Exhaustive parity check: `primer_map::keyable::keyable_applies` must
    // match `primer_compile::words`'s own `KEYED`/`SVG_PARTS`/`look_applies`
    // tables across every drawn view tag, SVG part, and keyed property so
    // `primer-map` can never drift from `primer-compile`.
    for &tag in DRAWN_VIEW_TAGS.iter().chain(SVG_PARTS.iter()).chain(&["unknown"]) {
        for &prop in KEYED.iter().chain(&["unknown"]) {
            let expected = if !KEYED.contains(&prop) {
                false
            } else if SVG_PARTS.contains(&tag) {
                if prop == PATH_DATA {
                    tag == "path"
                } else {
                    prop == "opacity" || PART_KEYED.contains(&prop)
                }
            } else if tag == SVG {
                if prop == PATH_DATA {
                    false
                } else if PART_PAINT_KEYED.contains(&prop) {
                    true
                } else {
                    look_applies(tag, prop)
                }
            } else if prop == PATH_DATA || PART_PAINT_KEYED.contains(&prop) {
                false
            } else {
                look_applies(tag, prop)
            };
            assert_eq!(
                keyable_applies(tag, prop),
                expected,
                "primer_map::keyable_applies({tag:?}, {prop:?}) drifted from primer-compile"
            );
        }
    }
}
