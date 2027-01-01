//! Tests (phase 8): each `test` of the root and of the test files beside
//! the root's file, its steps resolved.
//!
//! A test file is a file of the Experience whose name ends in `.test.pr`
//! ([`words::TEST_FILE_EXTENSION`]): `main.test.pr` beside `main.pr`,
//! and any other beside it. It holds tests and nothing else, no `use` line
//! among them (`test_file.holds`), and sits beside the root's file
//! (`test_file.place`). Its tests run the one Experience in the folder: a
//! test that plays a person runs the root, and one that starts with `call`
//! runs a send's steps ([`Checker::test_site`]). A step of a test in a
//! test file is refused there, where it is written.
//!
//! A step names what the program declares, and each name is found by the
//! one resolver ([`Checker::find`]) in the root's own context, as a line
//! of the root would find it. A value is typed by [`Checker::expr`], as
//! every value is, and held to what it is given by [`Checker::fit`]. What
//! a test gives must be written out ([`Checker::not_written_out`]): a
//! test's value reads none of the component's state, props or actions.
//!
//! - `given read = value`: `read` is what a host answers as one row of
//!   the plan (a resource read whole), one key, written as a value of the enum, of such a row
//!   that is a map keyed by an enum, or a field of a resource typed by a
//!   shape, given over the rest of the resource's value. `nux/app`'s
//!   `device` is set only by the steps `offline` and `online`
//!   (`test.given_connection`). The value is typed against the type
//!   the program gave that row, as every value is typed against its
//!   place. Before the first step, a read of the root, whole or one
//!   field, is the answer the Experience starts with.
//! - `event name`: an event the root hears on an `on` line.
//! - `tap "id"`, `expect has "id"`, `expect missing "id"` and `expect text
//!   "id" == "words"`: an `id` in the view of a component a route of the
//!   root presents, carried with the view `if` sides above it in each such
//!   component that has it. `expect text` refuses an element with no
//!   text in it (`test.no_text`); its words are written out.
//! - `expect route name`: a route of the root; `expect owed name`: a root
//!   action.
//! - `<send> answers field=value`: a send with an answer type, and a value
//!   for each field of its answer, typed against the field.
//!   `<send> fails [code] reason="…" message="…"`: a send with an answer
//!   type, a failure code (`error` when none is written), and any of the
//!   reason and the message, written out.
//! - `expect state read == value`, or `!=`: a state, a derive or a
//!   mutation of the root, read down its fields and keys; `expect state
//!   [not] pending(m)` and `expect state [not] failed(m)`: a mutation.
//!
//! - `expect sent send field=value` and `expect not sent send`: a send in
//!   reach of the root, found as a line of the root finds one, and for
//!   `expect sent` any of the parameters it declares, each by its name and
//!   once, its value typed against the parameter and written out
//!   (`test.sent`). That a line of the program makes the send is known
//!   only once the plan is written (`emit::test`).
//!
//! - `expect called send param=value` and `expect not called send`: a
//!   send with an answer type in reach of the root, and for `expect
//!   called` any of its
//!   parameters, each by its name and once (`test.called`). A value is
//!   written out, or one key of what a host answers (`prices["monthly"]`,
//!   and fields below it), read when the step runs (`host_key`).
//!
//! - `on name`: one of the person's devices, which the steps after it act
//!   on, until the next `on` line ([`Checker::on_device`]). A test plays
//!   at most [`MAX_TEST_DEVICES`] devices (`test.devices`), and a step
//!   that acts on the device or expects something of it follows each `on`
//!   line (`test.on_alone`).
//!
//! Each step is checked once, and each name in it found once. Every
//! quoted name a step looks up by (an `id`, an event, a test's name) is at
//! most a name long, held there by the reader, so a lookup is one unit.
//! The work that grows with two counts (a tap's `id` against each component
//! presented, once each however many routes present it; a field against
//! an answer's fields) is charged to the meter.

use crate::hashed::HashMap;

use super::expected::{Expected, Plain, Set, Want, held_spelled};
use super::near::{Listing, Missing, Needs, Pick, Reads, Role, Said, Stray, Takes, Unknown, Verdict, What, given_each, listed};
use super::expr::{Callee, Found, Space, count_waiting_said};
use super::flow::mutation_verdict;
use super::types::{bare, is_poison, poison};
use super::headings::IdPlace;
use super::{Checker, Cx, Item, Member, Site};
use crate::checked::{
    AsWritten, Call, CalledField, CheckedStep, Chosen, Compared, ComponentId, ElementDecl, EnumId, FileId, ElementOn, Expr, ExprKind, ExternId, Field, GivenKey, Held, HeldPart, HeldRead, HostKey, Key, Leads,
    Content, Read, ReadIs, RowKeyLiteral, SendId, SentField, ShapeId, ShownCase, TestDecl, TestDoes, TestElement, TestSettings, TestStepDecl, TextLine, Ty, Typed, Under,
    ViewNode,
};
use crate::limits::MAX_TEST_DEVICES;
use crate::refusals::{self as ids, Edit, Raised, Remedy, Seen, WHOLE_FILE, Written};
use crate::syntax::{self as syn, Span};
use crate::take_clock::{self, StepTiming, SwipeDirection};
use crate::words;

/// What the steps a test that starts with `call` calls reach, through the
/// steps of each send with steps they call: the sends with an answer type
/// and the told sends ([`Checker::reached`]). `None` in a test that plays
/// a person.
type Reach<'r> = Option<(&'r [usize], &'r [usize])>;

/// A step of a test that starts with `call` naming `name`, at `at`, which
/// the steps it calls never reach (`test.place`).
fn unreached_said(at: Span, name: &str) -> Said {
    Said {
        at,
        kind: ids::TEST_PLACE,
        message: format!("no step this test calls reaches `{name}`, so it neither waits for its answer nor sends it"),
        fix: ids::TEST_PLACE.remedy(),
    }
}

/// What a test's answer to a send or source is checked against
/// ([`Checker::answer_against`]).
enum AnswerAgainst {
    /// The answer type it declares: the answer is of it.
    Declared(Ty),
    /// It declares none: each type its reads and `let`s in the program
    /// state, once, in the order written.
    Stated(Vec<Ty>),
}

/// Whether `expect saved` compares against a value (`==` / `!=`) or a tagged-enum variant (`is`).
enum SavedCheck<'a> {
    Equal { equal: bool, value: &'a syn::Expr },
    Is { qualifier: Option<&'a syn::Name>, variant: &'a syn::Name },
}

/// Lazily-built per-component reachability index for test-step element `id`
/// lookups: scans each presented-reachable component once to record direct ID
/// owners and reverse component-use edges, then resolves each unique queried
/// `id` on demand via a single reverse BFS from its direct owners (cached per
/// `id`) so ID-free icon/SVG subtrees are skipped in O(1) without eager
/// cross-component propagation.
pub(super) struct ComponentIdIndex {
    scanned: Vec<bool>,
    intern: HashMap<String, u32>,
    owners: Vec<Vec<usize>>,
    parents: Vec<Vec<usize>>,
    reachable_incomplete: Vec<bool>,
    query_cache: HashMap<u32, std::collections::HashSet<usize>>,
}

impl ComponentIdIndex {
    fn may_contain(&self, comp: usize, id: &str) -> bool {
        if self.reachable_incomplete.get(comp).copied().unwrap_or(false) {
            return true;
        }
        let Some(&sym) = self.intern.get(id) else {
            return false;
        };
        self.query_cache.get(&sym).is_some_and(|set| set.contains(&comp))
    }
}

/// One descent step collected while walking a presented screen's view tree.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum RawStep {
    UseComponent { span: Span },
    UseSlot { span: Span, slot: Option<String>, receiver_for_spans: Vec<(FileId, Span)>, receiver_use_spans: Vec<(FileId, Span)> },
    ForRow { span: Span, into_slot: bool, slot: Option<String>, receiver_for_spans: Vec<(FileId, Span)>, receiver_use_spans: Vec<(FileId, Span)> },
}

/// One distinct `children` placement path inside a slotted receiver component:
/// every enclosing `for` loop `((file, span), key_ty)`, every enclosing
/// `id`-bearing component `Use` `(file, span)`, and every enclosing component
/// `id` scope string.
#[derive(Clone)]
struct ReceiverSlotPlacement {
    for_loops: Vec<((FileId, Span), Ty)>,
    pinned_uses: Vec<(FileId, Span)>,
    scopes: Vec<String>,
}

/// Deduplication key for one physical element placement on a presented screen.
type CandidateKey = (usize, usize, Span, Vec<RawStep>);

/// One candidate match for a test step's targeted element `id` on a presented screen.
struct Candidate {
    screen: usize,
    view: usize,
    element: Span,
    tag: syn::Name,
    lines: Vec<TextLine>,
    input: Option<(u32, bool)>,
    has_swiperight: bool,
    has_swipeleft: bool,
    has_swipeup: bool,
    has_swipedown: bool,
    has_drag_timeline: bool,
    pointer_draggable: bool,
    scroll_axis: crate::checked::ScrollAxis,
    scroll_snap: crate::checked::ScrollSnap,
    focusable: bool,
    steps: Vec<RawStep>,
    /// All enclosing component `id` scope chains that reach this exact physical
    /// element (e.g. a component use `Card id="buy"` whose root element is
    /// `button id="buy"` is reachable both unscoped and under `["buy"]`).
    scope_chains: Vec<Vec<String>>,
    under: Vec<(usize, usize, Under)>,
    for_keys: Vec<Ty>,
    /// True when this candidate sits inside an overridden `children` fallback
    /// (or an unplaced slot fill) that slot specialization prunes.
    pruned: bool,
}

/// Reason a candidate's enclosing `for` loops did not match `key=...`.
enum KeyMismatch {
    MissingKey,
    OutsideFor,
    WrongCount { expected: usize, got: usize, span: Span },
    MomentUnsupported { span: Span },
    BadEnumMember { span: Span, key_index: usize, enum_id: EnumId },
    TypeMismatch { span: Span, expected: String, got: String },
}

impl<'a> Checker<'a> {
    /// Where a step of a `take` written in `file` finds its names.
    ///
    /// Working choice, NOT a ruling: a take finds names exactly as a test
    /// does, in the root's own context (`Site::Component(root)`), whichever
    /// file it is in, so no `use` line is needed. Every take step goes
    /// through this one function so it can later be swapped to resolve names
    /// as `file` finds them.
    fn take_context(&self, root: usize, _file: usize) -> Site {
        Site::Component(root)
    }

    /// Phase 8: the tests and takes that play a person, once every view is
    /// checked: each test of a test file beside the root's file whose first
    /// step is not `call` (the files in the order [`Self::test_file_holds`]
    /// keeps them), then each `take` at the top of any non-test `.pr` file
    /// of the Experience in path order. Each test step is resolved in the
    /// root's context, and each take step through [`Self::take_context`],
    /// refused in the file it is written in.
    pub(super) fn tests(&mut self) {
        let root = self.root;
        if self.components.get(root).is_none() {
            return;
        }
        let mut written: Vec<(usize, bool, syn::Span, &'a str, syn::Span, &'a [syn::TestStep])> = Vec::new();
        // What each test file's lines at its top give every test in it.
        let mut by_file: HashMap<usize, TestSettings> = HashMap::new();
        for file in self.test_files.clone() { // unmetered: each test file was walked once in `declare`
            let Some(syntax) = self.files.get(file).map(|info| info.syntax) else { continue };
            for test in self.meter.each(&syntax.tests) {
                if !starts_with_call(test) {
                    written.push((file, false, test.span, test.name.text.as_str(), test.name.span, test.steps.as_slice()));
                }
            }
            // A file with no such line spends nothing on them.
            if !syntax.settings.is_empty() {
                let settings = self.file_settings(file, &syntax.settings);
                by_file.insert(file, settings);
            }
        }
        for file in self.take_files.clone() { // unmetered: each non-test file with takes was walked once in `declare`
            let Some(syntax) = self.files.get(file).map(|info| info.syntax) else { continue };
            for take in self.meter.each(&syntax.takes) {
                written.push((file, true, take.span, take.name.text.as_str(), take.name.span, take.steps.as_slice()));
            }
        }
        let presented = self.presented(root);
        let mut tests = Vec::new();
        for (file, is_take, span, name_text, name_span, raw_steps) in self.meter.each(written) {
            if is_take {
                self.take_named(file, name_text, name_span);
            } else {
                self.test_named_at(file, name_text, name_span);
            }
            let site = if is_take { self.take_context(root, file) } else { Site::Component(root) };
            // A line that sets what every device starts with gives the
            // test no device of its own: a test whose first other step is
            // an `on` line has no device with no name.
            let first = raw_steps.iter().find(|step| setting(&step.does).is_none()); // unmetered: stops at the first step that is not such a line, each charged below
            let unnamed = !matches!(first.map(|step| &step.does), Some(syn::Does::On(_)));
            // A line the reader refused may have been a step after an `on`.
            let incomplete = self.incomplete(file, span);
            let mut devices: Vec<String> = Vec::new();
            let mut steps = Vec::new();
            // The file's lines, each kind replaced by the test's own line
            // of that kind before its first step and before any `on` line.
            let mut settings = if is_take { TestSettings::default() } else { by_file.get(&file).copied().unwrap_or_default() };
            // Each kind of those lines written before the first step, by
            // the device it sets (none before any `on` line), and where.
            let mut set: Vec<(Option<&'a str>, Setting, Span)> = Vec::new();
            // The device the steps act on, by its name, after an `on` line.
            let mut on: Option<&'a str> = None;
            // Whether no step has acted yet: only `given` and `on` lines,
            // and the lines that set what the test starts with, come before
            // it.
            let mut started = false;
            self.in_test_ref_kind = Some(if is_take {
                crate::refs::RefKind::TakeRef
            } else {
                crate::refs::RefKind::StoryRef
            });
            let mut take_now_ms: i64 = 0;
            for (at, step) in self.meter.each(raw_steps.iter().enumerate()) {
                // Whether this line comes before the test's first step as
                // written.
                let leading = !started;
                // A line the reader refused may have begun another test,
                // whose `given`s then read as this one's after its steps:
                // in such a test a `given` is taken as written first.
                let before_first = leading || incomplete;
                started |= !matches!(step.does, syn::Does::Given { .. } | syn::Does::On(_) | syn::Does::Provide(_)) && setting(&step.does).is_none();
                if let syn::Does::On(name) = &step.does {
                    on = Some(name.text.as_str());
                }
                let (field_keep, extra_pacing) = self.peel_step_pacing(root, site, file, step);
                let timing = self.check_step_pacing(file, is_take, step, &extra_pacing, &mut take_now_ms);
                // Before the first step, such a line is what the test starts
                // with: on every device before any `on` line, folded here,
                // and after one, a step on that device. After the first
                // step it is a change, a step.
                if leading && setting(&step.does).is_some() && extra_pacing.is_empty() && step.pacing.is_empty() {
                    if !self.set_once(file, step, on, &mut set, (None, incomplete)) {
                        continue;
                    }
                    if on.is_none() {
                        set_into(&mut settings, &step.does);
                        continue;
                    }
                }
                let does = match &step.does {
                    syn::Does::On(name) if self.root_hears(root, &name.text) => {
                        self.on_heard_event(file, step, name);
                        None
                    }
                    syn::Does::On(name) => {
                        let after = raw_steps.get(at.saturating_add(1)..).unwrap_or_default();
                        self.on_device(file, after, step, name, (unnamed, incomplete), &mut devices)
                    }
                    _ => self.test_step(root, file, site, &presented, step, field_keep, before_first, is_take),
                };
                if let Some(does) = does {
                    steps.push(TestStepDecl { span: step.span, does, timing });
                }
            }
            self.in_test_ref_kind = None;
            // The test's or take's name, copied once.
            self.meter.charge(name_text.len());
            let name = syn::Text { text: name_text.to_string(), span: name_span };
            let duration_ms = is_take.then_some(take_now_ms);
            tests.push(TestDecl { file: FileId(file), span, name, take: is_take, steps, devices, unnamed, settings, duration_ms });
        }
        if let Some(info) = self.components.get_mut(root) {
            info.tests = tests;
        }
    }

    /// The lines at the top of the test file `file` that set what each of
    /// its tests starts with, each kind at most once (`test.set_twice`).
    fn file_settings(&mut self, file: usize, lines: &'a [syn::TestStep]) -> TestSettings {
        let mut settings = TestSettings::default();
        let mut set = Vec::new();
        for step in self.meter.each(lines) {
            if !step.pacing.is_empty() {
                let mut now = 0i64;
                let _ = self.check_step_pacing(file, false, step, &[], &mut now);
            }
            if setting(&step.does).is_some() && self.set_once(file, step, None, &mut set, (Some(file), false)) {
                set_into(&mut settings, &step.does);
            }
        }
        settings
    }

    /// One line that sets what a test starts with, before its first step
    /// for the device `on` names (every device, before any `on` line), or
    /// at the top of the test file `top`: refused at its word when a line
    /// of its kind is in `set` for the same device already
    /// (`test.set_twice`), and false; else added to `set`, and true. In a
    /// test the reader left incomplete (`incomplete`) the second is not
    /// refused, only dropped: the line it refused may have been the step
    /// between the two, which made the second a change.
    fn set_once(
        &mut self,
        file: usize,
        step: &'a syn::TestStep,
        on: Option<&'a str>,
        set: &mut Vec<(Option<&'a str>, Setting, Span)>,
        (top, incomplete): (Option<usize>, bool),
    ) -> bool {
        let Some(setting) = setting(&step.does) else { return true };
        let at = syn::along(step.span.start, syn::count(setting_word(&step.does)));
        self.meter.charge(set.len());
        let Some(&(_, _, first)) = set.iter().find(|(device, written, _)| *device == on && *written == setting) else {
            set.push((on, setting, at));
            return true;
        };
        if incomplete {
            return false;
        }
        let kind = setting.spelled();
        let message = match (top, on) {
            (Some(top), _) => {
                let path = self.files.get(top).map_or("", |info| info.path);
                self.meter.charge(path.len());
                format!("`{path}{}` gives `{kind}` at its top already", words::SOURCE_EXTENSION)
            }
            (None, Some(device)) => format!("this test gives `{kind}` on `{device}` before its first step already"),
            (None, None) => format!("this test gives `{kind}` before its first step already"),
        };
        let mut found = Raised::new(file, at, ids::TEST_SET_TWICE, message, ids::TEST_SET_TWICE.remedy());
        found.also.push(Seen { file, at: first, note: format!("the first `{kind}` line") });
        self.raise(found);
        false
    }

    /// Holds a test's name to the program's one test of that name, of
    /// either kind and in any file: a second is refused at its name, and
    /// gives false.
    fn test_named(&mut self, file: usize, test: &'a syn::Test) -> bool {
        self.test_named_at(file, test.name.text.as_str(), test.name.span)
    }

    fn test_named_at(&mut self, file: usize, text: &'a str, span: Span) -> bool {
        match self.test_names.get(text).copied() {
            Some((first_file, first)) => {
                let message = format!("a test is named \"{text}\" already");
                let fix = Remedy::here(Written::TestTwice, "Give each test a name of its own.");
                let mut found = Raised::new(file, span, ids::NAME_DECLARED_TWICE, message, fix);
                found.also.push(Seen { file: first_file, at: first, note: "the first test of this name".to_string() });
                self.raise(found);
                false
            }
            None => {
                self.test_names.insert(text, (file, span));
                true
            }
        }
    }

    /// Holds a take's name to the Experience's one take of that name, across
    /// all `.pr` files: a second is refused at its name, and gives false.
    fn take_named(&mut self, file: usize, text: &'a str, span: Span) -> bool {
        match self.take_names.get(text).copied() {
            Some((first_file, first)) => {
                let message = format!("a {} is named `{text}` already", words::TAKE);
                let fix = Remedy::here(Written::TakeTwice, "Give each take a name of its own.");
                let mut found = Raised::new(file, span, ids::NAME_DECLARED_TWICE, message, fix);
                found.also.push(Seen { file: first_file, at: first, note: "the first take of this name".to_string() });
                self.raise(found);
                false
            }
            None => {
                self.take_names.insert(text, (file, span));
                true
            }
        }
    }

    /// What a test file holds, refused where it is written: anything but a
    /// test, a `use` line among them (`test_file.holds`); and the file as
    /// a whole when it does not sit beside the root's file, where its tests
    /// would never run (`test_file.place`). A file beside the root's is
    /// kept as one whose tests run: the root's own first (`main.test.pr`
    /// beside `main.pr`), then the others in path order.
    pub(super) fn test_file_holds(&mut self, file: usize, root_file: usize) {
        let Some(info) = self.files.get(file) else { return };
        let (path, syntax) = (info.path, info.syntax);
        let root_path = self.files.get(root_file).map_or("", |info| info.path);
        let shown = format!("{path}{}", words::SOURCE_EXTENSION);
        let root_shown = format!("{root_path}{}", words::SOURCE_EXTENSION);
        self.meter.charge(shown.len().saturating_add(root_shown.len()));
        let (here, root_folder) = (folder(path), folder(root_path));
        if here != root_folder {
            let under = root_folder.is_empty() || here.strip_prefix(root_folder).is_some_and(|rest| rest.starts_with('/'));
            let message = if under {
                format!("`{shown}` is a test file in a folder under the Experience's, where its tests would never run")
            } else {
                format!("`{shown}` is a test file in another folder than `{root_shown}`'s, where its tests would never run")
            };
            self.refuse(file, WHOLE_FILE, ids::TEST_FILE_PLACE, message, ids::TEST_FILE_PLACE.remedy());
        } else if path.strip_suffix(words::TEST_FILE_EXTENSION.strip_suffix(words::SOURCE_EXTENSION).unwrap_or_default()) == Some(root_path) {
            self.test_files.insert(0, file);
        } else {
            self.test_files.push(file);
        }
        for used in self.meter.each(&syntax.uses) {
            let message = format!("`{shown}` is a test file, and a `{}` line is not written in one", words::USE);
            let fix = Remedy::written(Written::TestFileUse, format!("Take the line out: the test finds the name as `{root_shown}` does."));
            self.refuse(file, used.span, ids::TEST_FILE_HOLDS, message, fix);
        }
        for declaration in self.meter.each(&syntax.declarations) {
            let word = declared_word(declaration);
            let start = declaration.span().start;
            let at = Span::new(start, syn::Pos::new(start.line, start.column.saturating_add(u32::try_from(word.len()).unwrap_or(0))));
            let article = if word.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
            let message = format!("`{shown}` is a test file, and {article} `{word}` is not written in one");
            self.refuse(file, at, ids::TEST_FILE_HOLDS, message, ids::TEST_FILE_HOLDS.remedy());
        }
        for take in self.meter.each(&syntax.takes) {
            let at = Span::new(take.span.start, take.name.span.end);
            let message = format!("`{shown}` is a test file: a test file holds tests, not a `{}`", words::TAKE);
            let fix = Remedy::written(
                Written::TakeTestFile,
                format!("Move the `{}` to `{root_shown}` or another `.pr` file that is not a test file.", words::TAKE),
            );
            self.refuse(file, at, ids::TAKE_TEST_FILE, message, fix);
        }
        for preview in self.meter.each(&syntax.previews) {
            let at = Span::new(preview.span.start, preview.name.span.end);
            let message = format!("`{shown}` is a test file: a test file holds tests, not a `{}`", words::PREVIEW);
            let fix = Remedy::written(
                Written::PreviewTestFile,
                format!("Move the `{}` to the file that declares its component.", words::PREVIEW),
            );
            self.refuse(file, at, ids::PREVIEW_TEST_FILE, message, fix);
        }
        for person in self.meter.each(&syntax.people) {
            let at = Span::new(person.span.start, person.name.span.end);
            let message = format!("`{shown}` is a test file: a test file holds tests, not a `{}`", words::PERSON);
            let fix = Remedy::written(
                Written::PersonTestFile,
                format!("Move the `{}` to the root file `{root_shown}`.", words::PERSON),
            );
            self.refuse(file, at, ids::PERSON_TEST_FILE, message, fix);
        }
    }

    /// Checks every top-level `person "<Name>"` block across all non-test
    /// files, once every component's resources and views are checked.
    pub(super) fn people(&mut self) {
        if self.person_files.is_empty() {
            return;
        }
        let root = self.root;
        let Some(root_file) = self.components.get(root).map(|info| info.file) else {
            return;
        };
        let root_path = self.files.get(root_file).map_or("", |info| info.path);
        let root_shown = format!("{root_path}{}", words::SOURCE_EXTENSION);
        let files = self.person_files.clone();
        for file in self.meter.each(files) {
            let Some((path, syntax)) = self.files.get(file).map(|info| (info.path, info.syntax)) else {
                continue;
            };
            let shown = format!("{path}{}", words::SOURCE_EXTENSION);
            for person in self.meter.each(&syntax.people) {
                if file != root_file {
                    let at = Span::new(person.span.start, person.name.span.end);
                    let message = format!(
                        "a `{}` belongs in the root file `{root_shown}`, where the root's `{}`s are declared, not in `{shown}`",
                        words::PERSON,
                        words::RESOURCE
                    );
                    let fix = Remedy::written(
                        Written::PersonOtherFile,
                        format!("Move this `{}` to `{root_shown}`.", words::PERSON),
                    );
                    self.refuse(file, at, ids::PERSON_OTHER_FILE, message, fix);
                    continue;
                }
                if let Some((first_file, first_span)) = self.person_names.get(person.name.text.as_str()).copied() {
                    let message = format!("this Experience already has a `{}` named \"{}\"", words::PERSON, person.name.text);
                    let fix = Remedy::here(Written::PersonTwice, "Give each person a name of her own.");
                    let mut found = Raised::new(file, person.name.span, ids::NAME_DECLARED_TWICE, message, fix);
                    found.also.push(Seen { file: first_file, at: first_span, note: "the first person of this name".to_string() });
                    self.raise(found);
                } else {
                    self.person_names.insert(person.name.text.as_str(), (file, person.name.span));
                }
                let mut given = Vec::new();
                for line in self.meter.each(&person.given) {
                    let Some(TestDoes::Given { read, key, value }) = self.given(root, file, Site::Component(root), &line.read, &line.value, true) else {
                        continue;
                    };
                    let (read_name, field_name) = match self.person_given_target(root, &read, key.as_ref()) {
                        Ok(target) => target,
                        Err(message) => {
                            self.refuse(file, line.read.span, ids::PERSON_BODY, message, ids::PERSON_BODY.remedy());
                            continue;
                        }
                    };
                    let Some(person_value) = self.person_given_value(&value, 0) else {
                        let message = format!(
                            "a `{}` gives `true`, `false`, a number, quoted text or `none` on each `{}` line",
                            words::PERSON,
                            words::GIVEN
                        );
                        self.refuse(file, line.value.span, ids::PERSON_BODY, message, ids::PERSON_BODY.remedy());
                        continue;
                    };
                    given.push(crate::checked::PersonGivenDecl { span: line.span, read: read_name, field: field_name, value: person_value });
                }
                self.people.push(crate::checked::PersonDecl { file: FileId(file), span: person.span, name: person.name.clone(), given });
            }
        }
    }

    /// Resolves a checked `given` target inside a `person` block to `(read_name, optional_field_name)`,
    /// matching `PlayWorld`'s `WorldGiven` (an emitted `resource` read row of the root component,
    /// optionally one shape field; refuses `count(...)`, publish-time media assets, and client-source
    /// shapes with non-scalar sibling fields that Play's `Slot::empty` cannot synthesize).
    fn person_given_target(&self, root: usize, read: &Expr, key: Option<&GivenKey>) -> Result<(String, Option<String>), String> {
        let default_message = || {
            format!(
                "a `{}` sets a `{}` of the root or one of its fields, such as `{} pro = true` or `{} who.plan = \"pro\"`",
                words::PERSON,
                words::RESOURCE,
                words::GIVEN,
                words::GIVEN
            )
        };
        let ExprKind::Read(Read::Asked(read_idx)) = read.kind else {
            return Err(default_message());
        };
        let Some(root_info) = self.components.get(root) else {
            return Err(default_message());
        };
        let Some(read_name) = root_info.read_syntax.get(read_idx).map(|asked| asked.name.text.clone()) else {
            return Err(default_message());
        };
        let Some(read_decl) = self.meter.each(&root_info.reads).find(|decl| decl.name.text == read_name) else {
            return Err(default_message());
        };
        if read_decl.count {
            return Err(format!(
                "`{read_name}` is a `count(...)` fact, not a host read row Play can set in a `{}` block",
                words::PERSON
            ));
        }
        if read_decl.media_asset.is_some() {
            return Err(format!(
                "`{read_name}` is a publish-time media asset, not a host read row Play can set in a `{}` block",
                words::PERSON
            ));
        }
        let is_client = self.externs.get(read_decl.source.0).is_some_and(|info| info.place == syn::Side::Client);
        let field_name = match key {
            None => {
                if is_client && !person_client_slot_compatible(&read.ty) {
                    return Err(format!(
                        "`{read_name}` is a client `{}` whose answer type Play cannot synthesize in a `{}` block",
                        words::SOURCE,
                        words::PERSON
                    ));
                }
                None
            }
            Some(GivenKey { key: None, fields }) if fields.len() == 1 => {
                if is_client && matches!(&read.ty, Ty::Optional(_)) {
                    return Err(format!(
                        "`{read_name}` is an optional client `{}` whose fields Play cannot set individually in a `{}` block; write `{} {read_name} = none` instead",
                        words::SOURCE,
                        words::PERSON,
                        words::GIVEN
                    ));
                }
                let Some(field_idx) = fields.first().copied() else {
                    return Err(default_message());
                };
                let Ty::Shape(shape_id) = bare(&read.ty) else {
                    return Err(default_message());
                };
                let Some(shape) = self.shapes.get(shape_id.0) else {
                    return Err(default_message());
                };
                let Some(field) = shape.fields.get(field_idx) else {
                    return Err(default_message());
                };
                if is_client {
                    if let Some(bad) = self.meter.each(&shape.fields).find(|sibling| !person_client_slot_compatible(&sibling.ty)) {
                        return Err(format!(
                            "`{read_name}` is a client `{}` whose shape has field `{}` that Play cannot synthesize as a default in a `{}` block",
                            words::SOURCE,
                            bad.name.text,
                            words::PERSON
                        ));
                    }
                }
                Some(field.name.text.clone())
            }
            Some(_) => return Err(default_message()),
        };
        Ok((read_name, field_name))
    }

    /// Lowers a checked `given` value inside a `person` block into a `PersonValue`
    /// (`none`, boolean, finite number, or string / enum word), matching `PlayWorld`'s `WorldValue`.
    fn person_given_value(&self, expr: &Expr, depth: usize) -> Option<crate::checked::PersonValue> {
        const MAX_DEPTH: usize = 8;
        if depth >= MAX_DEPTH {
            return None;
        }
        match &expr.kind {
            ExprKind::As(inner) => self.person_given_value(inner, depth.saturating_add(1)),
            ExprKind::None => Some(crate::checked::PersonValue::None),
            ExprKind::Boolean(b) => Some(crate::checked::PersonValue::Boolean(*b)),
            ExprKind::Number(n) if n.is_finite() => Some(crate::checked::PersonValue::Number(*n)),
            ExprKind::Negative(inner) => match inner.kind {
                ExprKind::Number(n) if n.is_finite() => Some(crate::checked::PersonValue::Number(-n)),
                _ => None,
            },
            ExprKind::Text(s) => Some(crate::checked::PersonValue::String(s.clone())),
            ExprKind::Template(parts) => {
                let mut text = String::new();
                for part in self.meter.each(parts) {
                    match part {
                        crate::checked::Part::Text(piece) => text.push_str(piece),
                        crate::checked::Part::Value(_) => return None,
                    }
                }
                Some(crate::checked::PersonValue::String(text))
            }
            ExprKind::Read(Read::Value { of, value }) => {
                self.member_at(*of, *value).map(|word| crate::checked::PersonValue::String(word.clone()))
            }
            _ => None,
        }
    }

    fn test_step(
        &mut self,
        root: usize,
        file: usize,
        site: Site,
        presented: &[usize],
        step: &'a syn::TestStep,
        field_keep: Option<usize>,
        before_first: bool,
        is_take: bool,
    ) -> Option<TestDoes> {
        let kept_fields = |fields: &'a [syn::Attribute]| match field_keep {
            Some(keep) => fields.get(..keep).unwrap_or(fields),
            None => fields,
        };
        let kept_paths = |paths: &'a [Vec<syn::Name>]| match field_keep {
            Some(keep) => paths.get(..keep).unwrap_or(paths),
            None => paths,
        };
        match &step.does {
            syn::Does::Given { read, value } => self.given(root, file, site, read, value, before_first),
            syn::Does::Provide(needs) => self.provide_step(file, needs),
            syn::Does::ClockTo(time) => Some(TestDoes::ClockTo(*time)),
            syn::Does::ClockBy(length) => Some(TestDoes::ClockBy(*length)),
            syn::Does::Heard { event, fields } => self.heard_step(root, file, site, event, kept_fields(fields)),
            syn::Does::Wait(length) => {
                if !is_take || length.count == 0 {
                    None
                } else {
                    Some(TestDoes::Wait(*length))
                }
            }
            syn::Does::Tap { target, twice: false } => self.tapped(file, presented, target, is_take),
            syn::Does::Tap { target, twice: true } => self.tapped_twice(file, presented, target, is_take),
            syn::Does::Press(target) => self.pressed(file, presented, target, is_take),
            syn::Does::PressKey(key) => {
                if is_take {
                    self.refuse(
                        file,
                        step.span,
                        ids::TEST_PLACE,
                        "`press key` is supported in `test` blocks, not in `take` recordings".to_owned(),
                        ids::TEST_PLACE.remedy(),
                    );
                    return None;
                }
                self.meter.charge(key.text.len());
                Some(TestDoes::PressKey(key.text.clone()))
            }
            syn::Does::Focus(target) => {
                if is_take {
                    self.refuse(
                        file,
                        step.span,
                        ids::TEST_PLACE,
                        "`focus` is supported in `test` blocks, not in `take` recordings".to_owned(),
                        ids::TEST_PLACE.remedy(),
                    );
                    return None;
                }
                self.focused_step(file, presented, target, true, is_take)
            }
            syn::Does::Blur(target) => {
                if is_take {
                    self.refuse(
                        file,
                        step.span,
                        ids::TEST_PLACE,
                        "`blur` is supported in `test` blocks, not in `take` recordings".to_owned(),
                        ids::TEST_PLACE.remedy(),
                    );
                    return None;
                }
                self.focused_step(file, presented, target, false, is_take)
            }
            syn::Does::Type { target, typed } => self.typed_step(file, presented, target, typed, is_take),
            syn::Does::Slide { target, value } => self.slide_step(file, presented, target, *value, is_take),
            syn::Does::Select { target, value } => self.select_step(file, presented, target, value, is_take),
            syn::Does::AppCloses => Some(TestDoes::AppCloses),
            syn::Does::AppOpens => Some(TestDoes::AppOpens),
            syn::Does::Offline => Some(TestDoes::Offline),
            syn::Does::Online => Some(TestDoes::Online),
            // A change between steps, or what a device an `on` line names
            // starts with before the first step ([`Checker::tests`]).
            syn::Does::Size { width, height } => Some(TestDoes::Size { width: *width, height: *height }),
            syn::Does::Prefer(syn::Preference::Scheme { dark }) => Some(TestDoes::Scheme { dark: *dark }),
            syn::Does::Prefer(syn::Preference::Motion { reduce }) => Some(TestDoes::Motion { reduce: *reduce }),
            syn::Does::TextSize(size) => Some(TestDoes::TextSize(*size)),
            syn::Does::Answers { send, value, fields } => self.answers(site, file, send, value.as_ref(), kept_fields(fields), None),
            syn::Does::Fails { send, code, fields } => self.fails(site, file, send, code.as_ref(), kept_fields(fields), None),
            syn::Does::Swipe => self.swipe_step(file, step.span).then_some(TestDoes::Swipe),
            syn::Does::SwipeBack => Some(TestDoes::SwipeBack),
            syn::Does::SwipeElement { target, direction, share } => self.swiped_element(file, presented, target, *direction, *share, is_take),
            syn::Does::Flick { target, direction } => self.flicked(file, presented, target, *direction, is_take),
            syn::Does::Scroll { target, x, y } => self.scrolled(file, presented, target, *x, *y, is_take),
            syn::Does::ScrollTo { element, target } => self.scrolled_to(file, presented, element, *target, is_take),
            syn::Does::Drag { target, x, y } => self.dragged(file, presented, target, *x, *y, is_take),
            syn::Does::PullSheet { x, y } => (self.root_unsure() || self.pull_sheet_step(file, step.span)).then_some(TestDoes::PullSheet { x: *x, y: *y }),
            syn::Does::Back => Some(TestDoes::Back),
            syn::Does::Navigate { address, refused } => self.navigate_step(root, file, step.span, address, *refused),
            syn::Does::ExpectRoute(None) => Some(TestDoes::ExpectEntry(None)),
            syn::Does::ExpectRoute(Some(route)) => self.expected_entry(file, route).map(|route| TestDoes::ExpectEntry(Some(route))),
            syn::Does::ExpectOwed(action) => self.expected_owed(file, site, action).map(TestDoes::ExpectOwed),
            syn::Does::ExpectHeld(side) => Some(TestDoes::ExpectHeld(side.side)),
            syn::Does::ExpectEnded => Some(TestDoes::ExpectEnded),
            syn::Does::ExpectState { read, equal, value } => self.expected_state(root, file, site, step.span, read, *equal, value),
            syn::Does::ExpectStateIs { read, qualifier, variant } => {
                self.expected_state_is(root, file, site, step.span, read, qualifier.as_ref(), variant)
            }
            syn::Does::ExpectSaved { read, equal, value } => {
                self.expected_saved(root, file, site, read, SavedCheck::Equal { equal: *equal, value })
            }
            syn::Does::ExpectSavedIs { read, qualifier, variant } => {
                self.expected_saved(root, file, site, read, SavedCheck::Is { qualifier: qualifier.as_ref(), variant })
            }
            syn::Does::ExpectAsked { not, ask } => self.expected_asked(file, site, *not, ask),
            syn::Does::ExpectText { target, value } => self.expected_text(file, presented, target, value, is_take),
            syn::Does::ExpectHas(target) => self.test_element(file, presented, target, is_take).map(TestDoes::ExpectHas),
            syn::Does::ExpectMissing(target) => self.test_element(file, presented, target, is_take).map(TestDoes::ExpectMissing),
            syn::Does::ExpectFocused(None) => Some(TestDoes::ExpectFocused(None)),
            syn::Does::ExpectFocused(Some(target)) => self.test_element(file, presented, target, is_take).map(|el| TestDoes::ExpectFocused(Some(el))),
            syn::Does::ExpectSent { send, fields, paths } => {
                let (send, fields) = self.expected_sent(site, file, send, kept_fields(fields), kept_paths(paths), None)?;
                Some(TestDoes::ExpectSent { send, fields })
            }
            syn::Does::ExpectNotSent(send) => self.expected_sent(site, file, send, &[], &[], None).map(|(send, _)| TestDoes::ExpectNotSent(send)),
            syn::Does::ExpectCalled { ext, fields, paths } => {
                let (ext, fields) = self.expected_called(root, file, site, ext, kept_fields(fields), kept_paths(paths))?;
                Some(TestDoes::ExpectCalled { ext, fields })
            }
            syn::Does::ExpectNotCalled(ext) => self.expected_called(root, file, site, ext, &[], &[]).map(|(ext, _)| TestDoes::ExpectNotCalled(ext)),
            syn::Does::ExpectHaptic { preset, intensity } => self.expected_haptic(file, preset, intensity.as_ref()),
            syn::Does::ExpectNotHaptic(preset) => self.expected_not_haptic(file, preset.as_ref()),
            syn::Does::ExpectStatusBar(value) => self.expected_status_bar(file, value),
            syn::Does::ExpectHomeBar(value) => self.expected_home_bar(file, value),
            syn::Does::Call { .. } => {
                let message = format!(
                    "`{}` starts a send's steps as a test's first step, and this test plays a person: it answers the send whole, `book_call {} id=\"c_1\"`",
                    words::CALL,
                    words::ANSWERS
                );
                self.refuse(file, step.span, ids::TEST_PLACE, message, ids::TEST_PLACE.remedy());
                None
            }
            // Read by `on_device`, which knows the test's devices.
            syn::Does::On(_) => None,
        }
    }

    /// `expect haptic "<preset>" [intensity=<n>]`: validate built-in preset name
    /// or declared top-level `haptic` preset alias, and optional numeric literal
    /// intensity in `0..=1`.
    fn expected_haptic(&mut self, file: usize, preset: &syn::Text, intensity: Option<&syn::Expr>) -> Option<TestDoes> {
        let resolved = self.resolve_haptic_preset(file, preset.span, preset.text.as_str());
        let mut ok = resolved.is_some();
        let intensity_val = if let Some(expr) = intensity {
            let number = match &expr.kind {
                syn::ExprKind::Number(n) => Some(*n),
                syn::ExprKind::Negative(inner) => match inner.kind {
                    syn::ExprKind::Number(n) => Some(-n),
                    _ => None,
                },
                _ => None,
            };
            match number {
                Some(n) if n.is_finite() && (0.0..=1.0).contains(&n) => Some(n as f32),
                _ => {
                    let message = "`intensity=` must be a finite number literal from `0` to `1`".to_string();
                    self.refuse(file, expr.span, ids::HAPTIC_INTENSITY, message, ids::HAPTIC_INTENSITY.remedy());
                    ok = false;
                    None
                }
            }
        } else {
            None
        };
        if !ok {
            return None;
        }
        let (resolved_preset, _) = resolved?;
        Some(TestDoes::ExpectHaptic { preset: resolved_preset, intensity: intensity_val })
    }

    /// `expect not haptic` or `expect not haptic "<preset>"`.
    fn expected_not_haptic(&mut self, file: usize, preset: Option<&syn::Text>) -> Option<TestDoes> {
        if let Some(preset) = preset {
            let (resolved_preset, _) = self.resolve_haptic_preset(file, preset.span, preset.text.as_str())?;
            return Some(TestDoes::ExpectNotHaptic(Some(resolved_preset)));
        }
        Some(TestDoes::ExpectNotHaptic(None))
    }

    /// `expect status-bar "<value>"`: validate resolved status-bar literal.
    fn expected_status_bar(&mut self, file: usize, value: &syn::Text) -> Option<TestDoes> {
        if let Some(resolved) = primer_plan::ResolvedStatusBar::parse(&value.text) {
            return Some(TestDoes::ExpectStatusBar(resolved));
        }
        let message = format!(
            "`{}` is not a resolved `{}` value; expected `\"light-content\"`, `\"dark-content\"`, or `\"hidden\"`",
            value.text,
            words::STATUS_BAR
        );
        self.refuse(file, value.span, ids::ENUM_NOT_MEMBER, message, ids::ENUM_NOT_MEMBER.remedy());
        None
    }

    /// `expect home-bar "<value>"`: validate resolved home-bar literal.
    fn expected_home_bar(&mut self, file: usize, value: &syn::Text) -> Option<TestDoes> {
        if let Some(resolved) = primer_plan::ResolvedHomeBar::parse(&value.text) {
            return Some(TestDoes::ExpectHomeBar(resolved));
        }
        let message = format!(
            "`{}` is not a resolved `{}` value; expected `\"light-content\"`, `\"dark-content\"`, or `\"auto-hide\"`",
            value.text,
            words::HOME_BAR
        );
        self.refuse(file, value.span, ids::ENUM_NOT_MEMBER, message, ids::ENUM_NOT_MEMBER.remedy());
        None
    }

    /// Peels trailing pacing clauses (`hold=`, `duration=`, `at=`) that
    /// the reader stored in `fields` on attribute-taking steps, when the
    /// attribute name is not a declared parameter or field of that step's
    /// target and its value is a duration or decimal time literal.
    fn peel_step_pacing(&self, root: usize, site: Site, file: usize, step: &'a syn::TestStep) -> (Option<usize>, Vec<syn::StepPacing>) {
        let (fields, paths): (&'a [syn::Attribute], Option<&'a [Vec<syn::Name>]>) = match &step.does {
            syn::Does::Heard { fields, .. }
            | syn::Does::Answers { fields, .. }
            | syn::Does::Fails { fields, .. }
            | syn::Does::Call { fields, .. } => (fields.as_slice(), None),
            syn::Does::ExpectSent { fields, paths, .. } | syn::Does::ExpectCalled { fields, paths, .. } => (fields.as_slice(), Some(paths.as_slice())),
            _ => return (None, Vec::new()),
        };
        if fields.is_empty() {
            return (None, Vec::new());
        }
        let mut keep = fields.len();
        let mut peeled = Vec::new();
        for (next, attr) in self.meter.each(fields.iter().enumerate().rev()) {
            if paths.is_some_and(|paths| paths.get(next).is_some_and(|path| !path.is_empty())) {
                break;
            }
            let name = attr.name.text.as_str();
            if name != words::HOLD && name != words::DURATION && name != words::AT {
                break;
            }
            let length = match attr.value.kind {
                syn::ExprKind::Duration { count, unit } => syn::Duration { span: attr.value.span, count, unit },
                syn::ExprKind::Time { value, unit } => match syn::Duration::of_time(attr.value.span, value, unit) {
                    Some(length) => length,
                    None => break,
                },
                _ => break,
            };
            if self.step_target_declares(root, site, file, &step.does, name) {
                break;
            }
            let kind = if name == words::HOLD {
                syn::StepPacingKind::Hold(length)
            } else if name == words::DURATION {
                syn::StepPacingKind::Duration(length)
            } else {
                syn::StepPacingKind::At(length)
            };
            peeled.push(syn::StepPacing { span: attr.span, kind });
            keep = next;
        }
        if peeled.is_empty() {
            return (None, Vec::new());
        }
        peeled.reverse();
        (Some(keep), peeled)
    }

    fn step_target_declares(&self, root: usize, site: Site, file: usize, does: &'a syn::Does, name: &str) -> bool {
        let cx = self.written_in(site, file);
        match does {
            syn::Does::Heard { event, .. } => {
                let declared = self.components.get(root).and_then(|info| {
                    self.meter.each(&info.hearings).find(|(hearing, ..)| hearing.event.text == event.text).map(|(_, declared, _)| *declared)
                });
                declared
                    .and_then(|declared| self.declared_signature(Callee::Event(declared)))
                    .is_some_and(|(_, sig, _)| self.meter.each(&sig.parameters).any(|p| p.name.text == name))
            }
            syn::Does::Answers { send, .. } => match self.find(&cx, &send.text, Space::Value) {
                Found::Item(Item::Extern(declared)) => match self.externs.get(declared).and_then(|info| info.answer.as_ref()) {
                    Some(Ty::Shape(shape_id)) => {
                        self.shapes.get(shape_id.0).is_some_and(|shape| self.meter.each(&shape.fields).any(|f| f.name.text == name))
                    }
                    _ => false,
                },
                _ => false,
            },
            syn::Does::Fails { .. } => {
                let [_, reason_name, message_name] = words::FAILURE_FIELDS;
                name == reason_name || name == message_name
            }
            syn::Does::ExpectSent { send, .. } => match self.find(&cx, &send.text, Space::Value) {
                Found::Item(Item::Send(declared)) => self
                    .declared_signature(Callee::Send(declared))
                    .is_some_and(|(_, sig, _)| self.meter.each(&sig.parameters).any(|p| p.name.text == name)),
                _ => false,
            },
            syn::Does::ExpectCalled { ext, .. } => match self.find(&cx, &ext.text, Space::Value) {
                Found::Item(Item::Extern(declared)) => self
                    .declared_signature(Callee::Extern(declared))
                    .is_some_and(|(_, sig, _)| self.meter.each(&sig.parameters).any(|p| p.name.text == name)),
                _ => false,
            },
            syn::Does::Call { send, .. } => match self.find(&cx, &send.text, Space::Value) {
                Found::Item(Item::Extern(declared)) => self
                    .declared_signature(Callee::Extern(declared))
                    .is_some_and(|(_, sig, _)| self.meter.each(&sig.parameters).any(|p| p.name.text == name)),
                Found::Item(Item::Send(declared)) => self
                    .declared_signature(Callee::Send(declared))
                    .is_some_and(|(_, sig, _)| self.meter.each(&sig.parameters).any(|p| p.name.text == name)),
                _ => false,
            },
            _ => false,
        }
    }

    /// Checks pacing (`wait`, `hold=`, `duration=`, `at=`, `from=`) on
    /// `step`, and for a `take`, advances `take_now_ms` and returns the
    /// step's [`StepTiming`]. Returns `None` for a `test`.
    fn check_step_pacing(
        &mut self,
        file: usize,
        is_take: bool,
        step: &'a syn::TestStep,
        extra_pacing: &[syn::StepPacing],
        take_now_ms: &mut i64,
    ) -> Option<StepTiming> {
        if !is_take {
            if matches!(step.does, syn::Does::Wait(_)) {
                let message = format!(
                    "`{}` pauses a `{}`'s clock, and a test's steps take no time",
                    words::WAIT,
                    words::TAKE
                );
                self.refuse(file, step.span, ids::STEP_PACING_IN_TEST, message, ids::STEP_PACING_IN_TEST.remedy());
            }
            for clause in self.meter.each(extra_pacing.iter().chain(&step.pacing)) {
                let word = clause.kind.word();
                let message = format!(
                    "`{word}=` paces a `{}`'s clock, and a test's steps take no time",
                    words::TAKE
                );
                self.refuse(file, clause.span, ids::STEP_PACING_IN_TEST, message, ids::STEP_PACING_IN_TEST.remedy());
            }
            return None;
        }
        let allowed = allowed_pacing(&step.does);
        let mut hold_ms: Option<i64> = None;
        let mut duration_override_ms: Option<i64> = None;
        let mut at_ms: Option<(i64, Span)> = None;
        let mut from: Option<(f64, f64)> = None;
        if let syn::Does::Wait(length) = step.does {
            if length.count == 0 {
                let message = format!("`{}` takes a length of time above zero, and `{}` is zero", words::WAIT, length.written());
                self.refuse(file, length.span, ids::STEP_PACING_VALUE, message, ids::STEP_PACING_VALUE.remedy());
            }
        }
        for clause in self.meter.each(extra_pacing.iter().chain(&step.pacing)) {
            let word = clause.kind.word();
            match clause.kind {
                syn::StepPacingKind::Hold(length) => {
                    if !allowed.hold {
                        self.refuse_pacing_word(file, clause.span, word, &step.does, allowed, false);
                    } else if hold_ms.is_some() {
                        self.refuse_pacing_word(file, clause.span, word, &step.does, allowed, true);
                    } else if length.count == 0 {
                        let message = format!("`{}=` takes a length of time above zero, and `{}` is zero", words::HOLD, length.written());
                        self.refuse(file, length.span, ids::STEP_PACING_VALUE, message, ids::STEP_PACING_VALUE.remedy());
                    } else {
                        // A tap lifts before the long-press length and a
                        // press holds at least that long, so the two never
                        // describe the same touch.
                        let held = pacing_duration_ms(length);
                        let long = take_clock::PRESS_HOLD_MS;
                        let crossed = match step.does {
                            syn::Does::Tap { .. } if held >= long => Some(format!(
                                "`{}={}` on a `{}` is a long press: a tap lifts before `{}`; write `{} \"<id>\"` for a long press",
                                words::HOLD,
                                length.written(),
                                words::TAP,
                                take_clock::format_ms(long),
                                words::PRESS
                            )),
                            syn::Does::Press(_) if held < long => Some(format!(
                                "`{}={}` on a `{}` is shorter than a long press, `{}`; write `{} \"<id>\"` for a shorter touch",
                                words::HOLD,
                                length.written(),
                                words::PRESS,
                                take_clock::format_ms(long),
                                words::TAP
                            )),
                            _ => None,
                        };
                        match crossed {
                            Some(message) => self.refuse(file, length.span, ids::STEP_PACING_VALUE, message, ids::STEP_PACING_VALUE.remedy()),
                            None => hold_ms = Some(held),
                        }
                    }
                }
                syn::StepPacingKind::Duration(length) => {
                    if !allowed.duration {
                        self.refuse_pacing_word(file, clause.span, word, &step.does, allowed, false);
                    } else if duration_override_ms.is_some() {
                        self.refuse_pacing_word(file, clause.span, word, &step.does, allowed, true);
                    } else if length.count == 0 {
                        let message = format!("`{}=` takes a length of time above zero, and `{}` is zero", words::DURATION, length.written());
                        self.refuse(file, length.span, ids::STEP_PACING_VALUE, message, ids::STEP_PACING_VALUE.remedy());
                    } else {
                        duration_override_ms = Some(pacing_duration_ms(length));
                    }
                }
                syn::StepPacingKind::At(length) => {
                    if at_ms.is_some() {
                        self.refuse_pacing_word(file, clause.span, word, &step.does, allowed, true);
                    } else {
                        at_ms = Some((pacing_duration_ms(length), clause.span));
                    }
                }
                syn::StepPacingKind::From { x, y, x_span, y_span } => {
                    if !allowed.from {
                        self.refuse_pacing_word(file, clause.span, word, &step.does, allowed, false);
                    } else if from.is_some() {
                        self.refuse_pacing_word(file, clause.span, word, &step.does, allowed, true);
                    } else {
                        let mut ok = true;
                        if !x.is_finite() || !(0.0..=1.0).contains(&x) {
                            let message = format!("`{}=` takes shares from 0 to 1, and `{x}` is outside that", words::FROM);
                            self.refuse(file, x_span, ids::STEP_PACING_VALUE, message, ids::STEP_PACING_VALUE.remedy());
                            ok = false;
                        }
                        if !y.is_finite() || !(0.0..=1.0).contains(&y) {
                            let message = format!("`{}=` takes shares from 0 to 1, and `{y}` is outside that", words::FROM);
                            self.refuse(file, y_span, ids::STEP_PACING_VALUE, message, ids::STEP_PACING_VALUE.remedy());
                            ok = false;
                        }
                        if ok {
                            from = Some((x, y));
                        }
                    }
                }
            }
        }
        let start_ms = match at_ms {
            Some((at, at_span)) => {
                if at < *take_now_ms {
                    let earliest = take_clock::format_ms(*take_now_ms);
                    let written = take_clock::format_ms(at);
                    let message = format!(
                        "`{}={written}` is earlier than the take has reached by this step; the earliest moment it could be is `{earliest}`",
                        words::AT
                    );
                    let fix = Remedy::written_ways(
                        Written::TakeAtPast,
                        format!("Write `{}={earliest}` or later, or remove `{}=` so this step runs straight after the step before it.", words::AT, words::AT),
                        2,
                    );
                    self.refuse(file, at_span, ids::TAKE_AT_PAST, message, fix);
                    *take_now_ms
                } else {
                    at
                }
            }
            None => *take_now_ms,
        };
        let duration_ms = match &step.does {
            syn::Does::Wait(length) => pacing_duration_ms(*length),
            syn::Does::Tap { twice: false, .. } => take_clock::gesture_total_ms(hold_ms.unwrap_or(take_clock::TAP_HOLD_MS)),
            syn::Does::Tap { twice: true, .. } => take_clock::double_tap_total_ms(hold_ms.unwrap_or(take_clock::TAP_HOLD_MS)),
            syn::Does::Press(_) => take_clock::gesture_total_ms(hold_ms.unwrap_or(take_clock::PRESS_HOLD_MS)),
            syn::Does::Swipe | syn::Does::SwipeBack | syn::Does::SwipeElement { .. } => {
                take_clock::gesture_total_ms(duration_override_ms.unwrap_or(take_clock::SWIPE_DURATION_MS))
            }
            syn::Does::Flick { .. } => take_clock::gesture_total_ms(duration_override_ms.unwrap_or(take_clock::FLICK_DURATION_MS)),
            syn::Does::Scroll { .. } | syn::Does::ScrollTo { .. } => {
                take_clock::gesture_total_ms(duration_override_ms.unwrap_or(take_clock::SCROLL_DURATION_MS))
            }
            syn::Does::Drag { .. } => take_clock::gesture_total_ms(duration_override_ms.unwrap_or(take_clock::DRAG_DURATION_MS)),
            syn::Does::PullSheet { .. } => take_clock::gesture_total_ms(duration_override_ms.unwrap_or(take_clock::PULL_SHEET_DURATION_MS)),
            syn::Does::Back => take_clock::gesture_total_ms(take_clock::TAP_HOLD_MS),
            syn::Does::Type { typed: syn::Typed::Text(text), .. } => {
                take_clock::gesture_total_ms(duration_override_ms.unwrap_or_else(|| take_clock::type_text_default_ms(&text.text)))
            }
            syn::Does::Type { typed: syn::Typed::Key(_), .. } => {
                take_clock::gesture_total_ms(duration_override_ms.unwrap_or(take_clock::TYPE_KEY_MS))
            }
            _ => 0,
        };
        *take_now_ms = start_ms.saturating_add(duration_ms);
        Some(StepTiming { start_ms, duration_ms, from })
    }

    fn refuse_pacing_word(&mut self, file: usize, span: Span, word: &str, does: &syn::Does, allowed: AllowedPacing, duplicate: bool) {
        let step_name = step_kind_name(does);
        let (message, fix_text) = if duplicate {
            (
                format!("`{word}=` is already written on this `{step_name}` step"),
                format!("Remove the second `{word}=` on this `{step_name}` step."),
            )
        } else {
            let list = match (allowed.hold, allowed.duration, allowed.from) {
                (true, true, true) => format!("`{}=`, `{}=`, `{}=` and `{}=`", words::HOLD, words::DURATION, words::FROM, words::AT),
                (true, true, false) => format!("`{}=`, `{}=` and `{}=`", words::HOLD, words::DURATION, words::AT),
                (true, false, true) => format!("`{}=`, `{}=` and `{}=`", words::HOLD, words::FROM, words::AT),
                (true, false, false) => format!("`{}=` and `{}=`", words::HOLD, words::AT),
                (false, true, true) => format!("`{}=`, `{}=` and `{}=`", words::DURATION, words::FROM, words::AT),
                (false, true, false) => format!("`{}=` and `{}=`", words::DURATION, words::AT),
                (false, false, true) => format!("`{}=` and `{}=`", words::FROM, words::AT),
                (false, false, false) => format!("`{}=`", words::AT),
            };
            (
                format!("`{word}=` means nothing on `{step_name}`"),
                format!("Remove `{word}=`; `{step_name}` takes {list}."),
            )
        };
        self.refuse(file, span, ids::STEP_PACING_WORD, message, Remedy::written(Written::StepPacingWord, fix_text));
    }

    /// `navigate "/plans?code=FRIEND"`, and `refused` after it: an
    /// address handed to the root's `on navigate` line. A step that
    /// expects the address taken needs that line (`test.navigate_unheard`);
    /// one that expects it turned away does not, since a root with none
    /// turns every address away. What makes the step taken is the
    /// harness's ([`TestDoes::Navigate`]).
    fn navigate_step(&mut self, root: usize, file: usize, at: Span, address: &'a syn::Text, refused: bool) -> Option<TestDoes> {
        let info = self.components.get(root)?;
        let hears = self.meter.each(info.hearings.iter()).any(|(hearing, ..)| hearing.navigate);
        // An `on navigate` line refused where it is written, or a line of
        // the root the reader refused, may be what hears it.
        let (_, name) = crate::library::NAVIGATE;
        if !hears && !refused && !self.root_hears(root, name) && !self.root_unsure() {
            self.ruled(file, at, ids::TEST_NAVIGATE_UNHEARD, ids::TEST_NAVIGATE_UNHEARD.remedy());
            return None;
        }
        self.meter.charge(address.text.len());
        Some(TestDoes::Navigate { address: address.text.clone(), refused })
    }

    /// Whether the root has an `on` line, refused or not, for the event
    /// named `name`.
    fn root_hears(&mut self, root: usize, name: &str) -> bool {
        let Some(info) = self.components.get(root) else { return false };
        let syntaxes: Vec<&'a syn::Hearing> = info.hearing_syntax.clone();
        self.meter.each(syntaxes.iter()).any(|hearing| hearing.event.text == name)
    }

    /// `on signed_up` as a test step, where the root hears `signed_up` on
    /// an `on` line: in a test, `on` names a device, and the event happens
    /// with an `event` step (`test.on_event`), refused at the step.
    fn on_heard_event(&mut self, file: usize, step: &'a syn::TestStep, name: &'a syn::Name) {
        let message = format!(
            "the root hears `{}` on an `{}` line, and in a test `{}` names one of the person's devices: the event happens with `{} {}`",
            name.text,
            words::ON,
            words::ON,
            words::EVENT,
            name.text
        );
        let fix = Remedy::written(Written::OnHeardEvent, format!("Write `{} {}` as the step, with its values by name.", words::EVENT, name.text));
        self.refuse(file, step.span, ids::TEST_ON_EVENT, message, fix);
    }

    /// `on name`: the device the steps after it act on, by its number among
    /// the test's `devices`, the device with no name first when the test
    /// has one. A name's first use adds it to `devices`; one past
    /// [`MAX_TEST_DEVICES`] is refused at the name (`test.devices`). An
    /// `on` line with no step after it that acts on its device or expects
    /// something of it, before the next `on` line or the test's end, is
    /// refused at the line (`test.on_alone`): `clock` moves the person's
    /// clock, not a device. Each step after it is looked at once: the
    /// next `on` line stops the look. In a test the reader left incomplete
    /// (`incomplete`, [`Checker::incomplete`]) that refusal is not made: the
    /// line it refused may be the step. `unnamed` is whether the test has
    /// a device with no name.
    fn on_device(
        &mut self,
        file: usize,
        after: &'a [syn::TestStep],
        step: &'a syn::TestStep,
        name: &'a syn::Name,
        (unnamed, incomplete): (bool, bool),
        devices: &mut Vec<String>,
    ) -> Option<TestDoes> {
        let mut acts = false;
        for later in self.meter.each(after) {
            match later.does {
                syn::Does::On(_) => break,
                syn::Does::ClockTo(_) | syn::Does::ClockBy(_) => {}
                _ => {
                    acts = true;
                    break;
                }
            }
        }
        if !acts {
            if !incomplete {
                let message = format!("nothing acts on `{}` after this line", name.text);
                self.refuse(file, step.span, ids::TEST_ON_ALONE, message, ids::TEST_ON_ALONE.remedy());
            }
            return None;
        }
        let first = usize::from(unnamed);
        self.meter.charge(devices.len().saturating_mul(name.text.len().max(1)));
        let at = match devices.iter().position(|device| *device == name.text) {
            Some(at) => at,
            None if first.saturating_add(devices.len()) >= MAX_TEST_DEVICES => {
                let message = format!("this test has {MAX_TEST_DEVICES} devices already, the most the test runner plays, and `{}` would be one more", name.text);
                self.refuse(file, name.span, ids::TEST_DEVICES, message, ids::TEST_DEVICES.remedy());
                return None;
            }
            None => {
                self.meter.charge(name.text.len());
                devices.push(name.text.clone());
                devices.len().saturating_sub(1)
            }
        };
        u8::try_from(first.saturating_add(at)).ok().map(TestDoes::On)
    }

    /// `given read = value`. Of a read of the root, whole or one field of
    /// it, it is the answer the Experience starts with, and is written
    /// only before the test's first step (`before_first`).
    fn given(&mut self, root: usize, file: usize, site: Site, read: &'a syn::Expr, value: &'a syn::Expr, before_first: bool) -> Option<TestDoes> {
        let before = self.refusals.len();
        let mut cx = self.written_in(site, file);
        let read_written = read;
        if self.given_count(&cx, root, file, read, value) {
            return None;
        }
        // The read gives the value its place's type, its own. The value is
        // then typed against it, as every value is against its place. A
        // read that gives no type of its own reads nothing the program
        // reads.
        let read = if self.rank(&cx, read) == 2 {
            if !self.read_refused {
                self.not_answered(file, read.span);
            }
            return None;
        } else {
            self.expr(&mut cx, read, None)
        };
        if self.given_connection(file, &read, read_written) {
            return None;
        }
        if self.given_media_asset(file, root, &read, read_written) {
            return None;
        }
        // One key of what a host answers, written as a host's call or a
        // `derive` that is exactly one, then any fields of its entry: its
        // form is refused before its value is typed.
        let keyed = if is_poison(&read.ty) {
            None
        } else {
            match self.host_key(file, root, &read, read_written.span, true) {
                HostKeyRead::Keyed(key) => Some(key),
                HostKeyRead::Refused => return None,
                HostKeyRead::Other => None,
            }
        };
        let value_written = value;
        let expected = match self.resource_read(&read) {
            Some((declared_in, name)) => Expected::declared(Set::Resource, declared_in, name),
            None => Expected::by(Plain::Given),
        };
        let value = self.expr(&mut cx, value, Some(Want::new(&read.ty, expected)));
        if is_poison(&read.ty) || is_poison(&value.ty) || self.refusals.len() > before {
            return None;
        }
        let fits = self.fit(&cx, &read.ty, &value, Some(value_written), &expected);
        let value = if fits { super::expr::turned(&read.ty, value) } else { value };
        if let Some(at) = self.not_written_out(&value) {
            let message = "a test gives a value written out: a literal, an enum value, or a list or shape of them".to_string();
            self.refuse(file, at, ids::TEST_VALUE_NOT_FIXED, message, ids::TEST_VALUE_NOT_FIXED.remedy());
        }
        if let Some(key) = keyed {
            return (self.refusals.len() == before).then_some(TestDoes::Given { read: key.call, key: Some(key.at), value });
        }
        let span = read.span;
        if let Some((index, fields)) = held_row(&read) {
            if !before_first {
                self.given_after_start(file, root, index, read_written, value_written);
                return None;
            }
            let key = (!fields.is_empty()).then(|| GivenKey { key: None, fields });
            let row = held_base(read);
            return (self.refusals.len() == before).then_some(TestDoes::Given { read: row, key, value });
        }
        match given_row(read) {
            GivenRow::Set(row, key) => {
                // A key is given by its field in the map's record.
                let key = match (key, bare(&row.ty)) {
                    (Some(GivenKey { key: Some(at), fields }), Ty::Map { key: Key::Enum(enumeration), .. }) => Some(GivenKey { key: Some(self.key_field(*enumeration, at)?), fields }),
                    (key, _) => key,
                };
                (self.refusals.len() == before).then_some(TestDoes::Given { read: row, key, value })
            }
            GivenRow::NotAnswered(row, whole) => {
                self.not_answered_read(file, root, &row, span, whole);
                None
            }
            GivenRow::KeyNotWritten(at) => {
                let message = "a `given` names one key of a map as a value of its enum, quoted: `prices[\"annual\"]`".to_string();
                self.refuse(file, at, ids::TEST_VALUE_NOT_FIXED, message, ids::TEST_VALUE_NOT_FIXED.remedy());
                None
            }
        }
    }

    /// Refuses a `given` of a call of `nuxie/person`'s `count` that a read
    /// of the root reads, counting the same name over the same span:
    /// `given count("offer_shown") = 3` is `given shown = 3`, the read.
    /// With no such read, the call is refused as a count written as a call
    /// anywhere is, with the read to write in the root. True when it
    /// refused.
    fn given_count(&mut self, cx: &Cx<'a>, root: usize, file: usize, read: &'a syn::Expr, value: &'a syn::Expr) -> bool {
        let syn::ExprKind::Call { name, arguments } = &read.kind else { return false };
        let Found::Item(Item::Extern(declared)) = self.find(cx, &name.text, Space::Value) else { return false };
        if !self.is_count(declared) {
            return false;
        }
        let Some(wanted) = count_words(arguments) else { return false };
        let Some(info) = self.components.get(root) else { return false };
        let mut held = None;
        for (index, asked) in self.meter.each(info.read_syntax.iter().enumerate()) {
            let syn::ExprKind::Call { arguments, .. } = &asked.call.kind else { continue };
            // Each read costs its arguments and the name compared, which is
            // no longer than the name the `given` wrote.
            self.meter.charge(arguments.len().saturating_add(wanted.0.len()));
            if self.is_count_read(root, index) && count_words(arguments) == Some(wanted) {
                held = Some(asked.name.text.clone());
                break;
            }
        }
        let Some(held) = held else { return false };
        let call = self.written_at(file, read.span).unwrap_or(words::REST);
        let written = self.written_at(file, value.span).unwrap_or(words::REST);
        self.meter.charge(call.len().saturating_add(held.len().saturating_mul(2)).saturating_add(written.len()));
        let message = format!("the root reads `{call}` as `{held}`, and a `{}` gives a read of the root", words::GIVEN);
        let fix = Remedy::written(Written::CountGiven, format!("Give the read: `{} {held} = {written}`.", words::GIVEN));
        self.refuse(file, read.span, ids::NAME_WRONG_ROLE, message, fix);
        true
    }

    /// Whether a `given` takes `read`, a read the program makes, as the
    /// read of a `given` written so: by the rules [`Self::given`] applies
    /// to every read written, the connection first
    /// ([`Self::connection_read`]), then a read of the root
    /// ([`held_row`]), then [`Self::host_key`] and [`given_row`], with
    /// nothing refused.
    fn given_takes(&mut self, file: usize, root: usize, read: &Expr) -> bool {
        if self.device_read(read).is_some() {
            return false;
        }
        // A read of the root, or a field of one: a `given` before the
        // first step answers it.
        if held_row(read).is_some() {
            return true;
        }
        match self.host_key(file, root, read, read.span, false) {
            HostKeyRead::Keyed(_) => true,
            HostKeyRead::Refused => false,
            HostKeyRead::Other => matches!(given_row(read.clone()), GivenRow::Set(..)),
        }
    }

    /// Refuses a `given` of `nux/app`'s `device`, whole or a field of it
    /// `provide <caps>` or `provide none`: validates capability names and
    /// returns the sorted deduplicated capability list for the test runtime.
    fn provide_step(&mut self, file: usize, clause: &syn::NeedsClause) -> Option<TestDoes> {
        if clause.items.len() == 1
            && clause.items.first().is_some_and(|item| item.pattern == words::NONE)
        {
            return Some(TestDoes::Provide(Vec::new()));
        }
        match crate::capabilities::parse_needs_clause(clause) {
            Ok(Some(needs)) => {
                if let Some(bad) = needs.first_param_pattern() {
                    let message = format!(
                        "`provide {}` cannot use `<param>` placeholders",
                        bad.pattern
                    );
                    self.refuse(
                        file,
                        bad.span,
                        ids::CAPABILITY_INVALID_ANNOTATION,
                        message,
                        ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                    );
                    return None;
                }
                let mut caps: Vec<String> = needs.canonical_names();
                self.meter.charge(caps.len());
                caps.sort(); // unmetered: charged above
                caps.dedup();
                Some(TestDoes::Provide(caps))
            }
            Ok(None) => Some(TestDoes::Provide(Vec::new())),
            Err((span, message)) => {
                self.refuse(
                    file,
                    span,
                    ids::CAPABILITY_INVALID_ANNOTATION,
                    message,
                    ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                );
                None
            }
        }
    }

    /// Refuses a `given` of `nux/app`'s `app` / `app.open` (set by `app opens`
    /// and `app closes`) or `device` ([`crate::library::CONNECTION`]): `onLine`
    /// and whole `device` are set by `offline` and `online`
    /// (`test.given_connection`), and `prefersReducedMotion` is set by
    /// `prefer prefers-reduced-motion` (`test.given_preference`). True when it
    /// refused.
    fn given_connection(&mut self, file: usize, read: &Expr, written: &'a syn::Expr) -> bool {
        let is_app = matches!(read.kind, ExprKind::Read(Read::AppOpen))
            || matches!(read.kind, ExprKind::Read(Read::Resource(res)) if self.is_app_resource(res.0));
        if is_app {
            let spelled = super::expected::spelled(written).unwrap_or_else(|| crate::library::APP.1.to_string());
            self.meter.charge(spelled.len());
            let message = format!(
                "`{spelled}` is set by the steps `{} {}` and `{} {}`, not by a `{}`",
                words::APP,
                words::OPENS,
                words::APP,
                words::CLOSES,
                words::GIVEN
            );
            self.refuse(file, written.span, ids::TEST_NOT_ANSWERED, message, ids::TEST_NOT_ANSWERED.remedy());
            return true;
        }
        let Some(which) = self.device_read(read) else {
            return false;
        };
        let spelled = super::expected::spelled(written).unwrap_or_else(|| crate::library::CONNECTION.1.to_string());
        self.meter.charge(spelled.len());
        match which {
            DeviceRead::Connection => {
                let message = format!("`{spelled}` is set by the steps `{}` and `{}`, not by a `{}`", words::OFFLINE, words::ONLINE, words::GIVEN);
                self.refuse(file, written.span, ids::TEST_GIVEN_CONNECTION, message, ids::TEST_GIVEN_CONNECTION.remedy());
            }
            DeviceRead::ReducedMotion => {
                let message = format!(
                    "`{spelled}` is set by `{} {} {}` and `{} {} {}`, not by a `{}`",
                    words::PREFER,
                    words::PREFERS_REDUCED_MOTION,
                    words::REDUCE,
                    words::PREFER,
                    words::PREFERS_REDUCED_MOTION,
                    words::NO_PREFERENCE,
                    words::GIVEN
                );
                self.refuse(file, written.span, ids::TEST_GIVEN_PREFERENCE, message, ids::TEST_GIVEN_PREFERENCE.remedy());
            }
        }
        true
    }

    /// Refuses a `given` on a publish-time media resource (whole or any field):
    /// a picture made at publish is fixed into the Experience and reads in a
    /// test as its deterministic stand-in (`media/<resource>` or
    /// `media/<resource>/<step>`, size `0` by `0`). True when it refused.
    fn given_media_asset(&mut self, file: usize, root: usize, read: &Expr, written: &'a syn::Expr) -> bool {
        let Some((index, _)) = held_row(read) else {
            return false;
        };
        let Some(decl) = self.components.get(root).and_then(|info| info.reads.get(index)) else {
            return false;
        };
        if decl.media_asset.is_none() {
            return false;
        }
        let resource_name = decl.name.text.clone();
        let standin = self
            .meter
            .each(&self.media_steps)
            .find(|step| step.resource == resource_name)
            .map_or_else(|| format!("{}{resource_name}", crate::media::MEDIA_STANDIN_PREFIX), |step| step.address.clone());
        let spelled = super::expected::spelled(written).unwrap_or_else(|| resource_name.clone());
        self.meter.charge(spelled.len().saturating_add(standin.len()));
        let message = format!(
            "`{spelled}` is a picture made at publish, so in a test it reads as its stand-in (`{standin}`, size `0` by `0`) and no `{}` is written for it",
            words::GIVEN
        );
        self.refuse(file, written.span, ids::MEDIA_ASSET_FIXED, message, ids::MEDIA_ASSET_FIXED.remedy());
        true
    }

    /// Whether `read` is `nux/app`'s `device`, whole or a field of it:
    /// `ReducedMotion` for `device.prefersReducedMotion`, `Connection` for
    /// `device.onLine` or whole `device`. The one rule for what no `given`
    /// sets, which both [`Self::given_connection`] and [`Self::given_takes`]
    /// ask.
    fn device_read(&self, read: &Expr) -> Option<DeviceRead> {
        let mut field_name: Option<&str> = None;
        let mut base = read;
        while let ExprKind::Field { of, field, .. } = &base.kind {
            self.meter.charge(1);
            if matches!(of.kind, ExprKind::Read(Read::Resource(_))) {
                field_name = match field {
                    Field::Shape { shape, index } => self.shapes.get(shape.0).and_then(|info| info.fields.get(*index)).map(|f| f.name.text.as_str()),
                    Field::Entry(_) => None,
                };
            }
            base = of;
        }
        if matches!(&base.kind, ExprKind::Read(Read::Resource(resource)) if self.is_connection(resource.0)) {
            if field_name == Some(crate::library::DEVICE_PLATFORM)
                || field_name == Some(crate::library::DEVICE_SUPPORTS_HAPTICS)
            {
                None
            } else if field_name == Some(crate::library::DEVICE_REDUCED_MOTION) {
                Some(DeviceRead::ReducedMotion)
            } else {
                Some(DeviceRead::Connection)
            }
        } else {
            None
        }
    }

    /// Whether the resource declared at `resource` is the connection:
    /// `device`, as `nux/app` declares it, and no resource of the
    /// program's own of that name.
    fn is_connection(&self, resource: usize) -> bool {
        let (path, name) = crate::library::CONNECTION;
        self.resources
            .get(resource)
            .is_some_and(|info| info.syntax.name.text == name && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path))
    }

    /// Refuses a `given` of a read of the root, the read at `index`, after
    /// the test's first step: what the Experience starts with is given
    /// before it, and an ask made during the test is answered with
    /// `<source> answers …`. The message and fix name the read, its
    /// source and the value as the author wrote them.
    fn given_after_start(&mut self, file: usize, root: usize, index: usize, read: &'a syn::Expr, value: &'a syn::Expr) {
        let asked = self.components.get(root).and_then(|info| info.read_syntax.get(index)).copied();
        let source = match asked.map(|asked| &asked.call.kind) {
            Some(syn::ExprKind::Call { name, .. }) => name.text.clone(),
            Some(syn::ExprKind::Name(name)) => name.clone(),
            _ => String::new(),
        };
        let fallback = asked.map_or_else(String::new, |asked| asked.name.text.clone());
        let spelled = self.written_at(file, read.span).map_or(fallback, str::to_string);
        let written = self.written_at(file, value.span).map_or_else(|| words::REST.to_string(), str::to_string);
        // A field given is answered as that field of the answer.
        let answer = match &read.kind {
            syn::ExprKind::Field { of, name, .. } if matches!(of.kind, syn::ExprKind::Name(_)) => format!("{}={written}", name.text),
            syn::ExprKind::Field { .. } => words::REST.to_string(),
            _ => written,
        };
        self.meter.charge(source.len().saturating_mul(2).saturating_add(spelled.len()).saturating_add(answer.len()));
        // A count is never asked: the steps that track move it.
        let count = self.is_count_read(root, index);
        let message = if count {
            format!("`{spelled}` is a count the Experience starts with, given before the test's first step; during the test the steps that track move it")
        } else {
            format!("`{spelled}` was asked when the Experience started; answer an ask made during the test with `{source} {} {}`", words::ANSWERS, words::REST)
        };
        let moved = format!("move this `{}` above the test's first step", words::GIVEN);
        let ways = if count { vec![moved] } else { vec![moved, format!("answer the ask: `{source} {} {answer}`", words::ANSWERS)] };
        let fix = Remedy::one_of(Written::GivenHeldAfterStart, "", &ways, ".");
        self.refuse(file, read.span, ids::TEST_NOT_ANSWERED, message, fix);
    }

    /// Refuses a `given` of what no host answers.
    fn not_answered(&mut self, file: usize, at: syn::Span) {
        let message = "a `given` sets what a host answers: a resource, its field or key, or a read of the root".to_string();
        self.refuse(file, at, ids::TEST_NOT_ANSWERED, message, ids::TEST_NOT_ANSWERED.remedy());
    }

    /// Refuses a `given` of `read`, which no host answers, saying what the
    /// name it starts from is: a `state` of the root, set by the program's
    /// own actions, or a `derive` of the root, worked out by the program.
    /// A `derive` worked out from exactly one thing a host answers, and
    /// from nothing else the program holds, names it; and when the `given`
    /// is of the derive whole (`whole`, and `read` is the derive), the fix
    /// is a `given` of that read, or of the nearest read it is a key or a
    /// field of, that a `given` written out takes ([`Self::given_of`]);
    /// with none, the kind's general fix. A `derive` worked out from the
    /// connection alone, whole or a field of it, is refused as a `given`
    /// of the connection is (`test.given_connection`), with the steps as
    /// its fix. Any other
    /// read is refused as [`Self::not_answered`]. The refusal is at `at`,
    /// the `given`'s read as written.
    fn not_answered_read(&mut self, file: usize, root: usize, read: &Expr, at: Span, whole: bool) {
        let mut outer_field: Option<&str> = None;
        let mut base = read;
        while let ExprKind::Field { of, .. } | ExprKind::Index { of, .. } | ExprKind::Unwrap(of) = &base.kind {
            self.meter.charge(1);
            if let ExprKind::Field { of, field, .. } = &base.kind
                && matches!(of.kind, ExprKind::Read(_))
            {
                outer_field = match field {
                    Field::Shape { shape, index } => self.shapes.get(shape.0).and_then(|info| info.fields.get(*index)).map(|f| f.name.text.as_str()),
                    Field::Entry(_) => None,
                };
            }
            base = of;
        }
        let info = self.components.get(root);
        let base_read = match &base.kind {
            ExprKind::Read(base_read) => Some(base_read),
            _ => None,
        };
        let (message, fix) = match base_read {
            Some(Read::State(state)) => {
                let name = info.and_then(|info| info.state_syntax.get(*state)).map_or_else(String::new, |state| state.name.text.clone());
                let message = format!("`{name}` is a `{}` of this program, set by its own actions; a `{}` sets what a host answers", words::STATE, words::GIVEN);
                (message, ids::TEST_NOT_ANSWERED.remedy())
            }
            Some(Read::Derive(derive)) => {
                let name = info.and_then(|info| info.derive_syntax.get(*derive)).map_or_else(String::new, |derive| derive.name.text.clone());
                let value = info.and_then(|info| info.derive_values.get(*derive)).cloned().flatten();
                let whole = whole && core::ptr::eq(base, read);
                let device_read_of = |behind: &Expr| match self.device_read(behind) {
                    Some(DeviceRead::Connection)
                        if matches!(behind.kind, ExprKind::Read(Read::Resource(_)))
                            && base.ty == behind.ty
                            && outer_field == Some(crate::library::DEVICE_REDUCED_MOTION) =>
                    {
                        Some(DeviceRead::ReducedMotion)
                    }
                    other => other,
                };
                match value.as_ref().and_then(|value| self.one_host_read(root, value)) {
                    // Worked out from `device.prefersReducedMotion` alone (or
                    // `.prefersReducedMotion` on a derive aliasing `device`):
                    // set by `prefer prefers-reduced-motion`.
                    Some((from, behind)) if device_read_of(&behind) == Some(DeviceRead::ReducedMotion) => {
                        let message = format!(
                            "`{name}` is worked out from `{from}`, which is set by `{} {} {}` and `{} {} {}`, not by a `{}`",
                            words::PREFER,
                            words::PREFERS_REDUCED_MOTION,
                            words::REDUCE,
                            words::PREFER,
                            words::PREFERS_REDUCED_MOTION,
                            words::NO_PREFERENCE,
                            words::GIVEN
                        );
                        let fix = Remedy::here(
                            Written::GivenPreference,
                            "Write `prefer prefers-reduced-motion reduce` or `prefer prefers-reduced-motion no-preference` in place of this `given`.",
                        );
                        self.refuse(file, at, ids::TEST_GIVEN_PREFERENCE, message, fix);
                        return;
                    }
                    // Worked out from the connection alone: set as the
                    // connection is, by the two steps.
                    Some((from, behind)) if device_read_of(&behind) == Some(DeviceRead::Connection) => {
                        let message = format!(
                            "`{name}` is worked out from `{from}`, which is set by the steps `{}` and `{}`, not by a `{}`",
                            words::OFFLINE,
                            words::ONLINE,
                            words::GIVEN
                        );
                        let fix = Remedy::here(Written::GivenConnection, "Write `offline` or `online` as its own step in place of this `given`.");
                        self.refuse(file, at, ids::TEST_GIVEN_CONNECTION, message, fix);
                        return;
                    }
                    Some((from, behind)) => {
                        let message = format!(
                            "`{name}` is a `{}` of this program, worked out from `{from}`; a `{}` sets what a host answers, not what the program works out",
                            words::DERIVE,
                            words::GIVEN
                        );
                        let fix = match self.given_of(file, root, &behind).filter(|_| whole) {
                            Some(given) => Remedy::written(
                                Written::GivenDerive,
                                format!("Give what the host answers for `{given}`, which `{name}` is worked out from: `{} {given} = {}`.", words::GIVEN, words::REST),
                            ),
                            None => ids::TEST_NOT_ANSWERED.remedy(),
                        };
                        (message, fix)
                    }
                    None => {
                        let message = format!(
                            "`{name}` is a `{}` of this program, worked out from other values; a `{}` sets what a host answers, not what the program works out",
                            words::DERIVE,
                            words::GIVEN
                        );
                        (message, ids::TEST_NOT_ANSWERED.remedy())
                    }
                }
            }
            // A case name is read by its own name, never the state or the
            // derive matched: what a `given` is refused for naming.
            Some(
                Read::Matched(_)
                | Read::Prop(_)
                | Read::Parameter(_)
                | Read::Fact(_)
                | Read::Resource(_)
                | Read::Value { .. }
                | Read::AppOpen
                | Read::Mutation(_)
                | Read::Asked(_)
                | Read::Let(_),
            )
            | None => return self.not_answered(file, at),
        };
        self.refuse(file, at, ids::TEST_NOT_ANSWERED, message, fix);
    }

    /// The read a `given` written out takes for `behind`, a read the
    /// program makes of what a host answers: `behind` itself, or the
    /// nearest read it is a key or a field of, written out exactly and
    /// taken by the same rules as any `given` ([`Self::given_takes`]);
    /// none when no such read is.
    fn given_of(&mut self, file: usize, root: usize, behind: &Expr) -> Option<String> {
        let mut at = behind;
        loop {
            if !self.meter.charge(1) {
                return None;
            }
            if let Some(written) = self.host_read(root, at) {
                if self.given_takes(file, root, at) {
                    return Some(written);
                }
            }
            match &at.kind {
                ExprKind::Field { of, .. } | ExprKind::Index { of, .. } => at = of,
                _ => return None,
            }
        }
    }

    /// The one thing a host answers that `value`, a derive's value, is
    /// worked out from, as a `given` writes it; none when it reads none,
    /// more than one, or anything else the program holds or works out: a
    /// prop, a state, a derive, a fact or `pending`. Walks the value once,
    /// on a stack of its own.
    fn one_host_read(&self, root: usize, value: &Expr) -> Option<(String, Expr)> {
        let mut found: Option<(String, Expr)> = None;
        let mut pending: Vec<&Expr> = vec![value];
        while let Some(expr) = pending.pop() { // unmetered: each value charged below
            if !self.meter.charge(1) {
                return None;
            }
            if let Some(written) = self.host_read(root, expr) {
                if found.replace((written, expr.clone())).is_some() {
                    return None;
                }
                continue;
            }
            match &expr.kind {
                ExprKind::Number(_) | ExprKind::Boolean(_) | ExprKind::Text(_) | ExprKind::None | ExprKind::Duration(_) | ExprKind::Refused => {}
                ExprKind::Read(read) => match read {
                    Read::Value { .. } => {}
                    // What was matched, walked where the `match` is: a
                    // derive's value holds the `match` of each case name
                    // it reads.
                    Read::Matched(id) => pending.extend(self.matched_subject(*id)), // unmetered: one value at most, charged when walked
                    Read::Prop(_)
                    | Read::State(_)
                    | Read::Derive(_)
                    | Read::Parameter(_)
                    | Read::Fact(_)
                    | Read::Resource(_)
                    | Read::AppOpen
                    | Read::Mutation(_)
                    | Read::Asked(_)
                    | Read::Let(_) => return None,
                },
                ExprKind::Template(parts) => pending.extend(self.meter.each(parts).filter_map(|part| match part {
                    crate::checked::Part::Value(value) => Some(value),
                    crate::checked::Part::Text(_) => None,
                })),
                ExprKind::List(items) => pending.extend(self.meter.each(items)),
                ExprKind::Field { of, .. }
                | ExprKind::Unwrap(of)
                | ExprKind::Not(of)
                | ExprKind::Negative(of)
                | ExprKind::IsVariant { value: of, .. }
                | ExprKind::As(of)
                | ExprKind::Given { value: of, .. } => pending.push(of),
                ExprKind::Index { of, index } => {
                    pending.push(of);
                    pending.push(index);
                }
                ExprKind::Binary { left, right, .. } => {
                    pending.push(left);
                    pending.push(right);
                }
                ExprKind::If { condition, then, otherwise } => {
                    pending.push(condition);
                    pending.push(then);
                    pending.push(otherwise);
                }
                ExprKind::Match { value, cases } => {
                    pending.push(value);
                    pending.extend(self.meter.each(cases).map(|case| &case.value));
                }
                ExprKind::Call(Call::Function { arguments, .. }) => pending.extend(self.meter.each(arguments).map(|argument| &argument.value)),
                ExprKind::Call(Call::Shape { spread, fields, .. }) => {
                    if let Some(base) = spread.as_deref() {
                        pending.push(base);
                    }
                    pending.extend(self.meter.each(fields).filter_map(crate::checked::ShapeField::explicit));
                }
                ExprKind::Call(Call::TaggedVariant { arguments, .. }) => pending.extend(self.meter.each(arguments)),
                ExprKind::Call(
                    Call::Since(of)
                    | Call::Valid { of, .. }
                    | Call::Problem { of, .. }
                    | Call::BuiltinLength(of)
                    | Call::BuiltinAbs(of)
                    | Call::BuiltinParseInt(of)
                    | Call::BuiltinParseNumber(of)
                    | Call::BuiltinRound { value: of, .. }
                    | Call::BuiltinSum { list: of, .. }
                    | Call::BuiltinSortBy { list: of, .. },
                ) => pending.push(of),
                ExprKind::Call(Call::BuiltinParseDigits { text, width }) => {
                    pending.push(text);
                    pending.push(width);
                }
                ExprKind::Call(
                    Call::BuiltinMap { list, body, .. }
                    | Call::BuiltinFilter { list, body, .. }
                    | Call::BuiltinFind { list, body, .. }
                    | Call::BuiltinAny { list, body, .. }
                    | Call::BuiltinAll { list, body, .. }
                    | Call::BuiltinCount { list, body, .. },
                ) => {
                    pending.push(list);
                    pending.push(body);
                }
                ExprKind::Call(
                    Call::BuiltinContains { list, value }
                    | Call::BuiltinRemove { list, value }
                    | Call::BuiltinAppend { list, value }
                    | Call::BuiltinToggle { list, value },
                ) => {
                    pending.push(list);
                    pending.push(value);
                }
                ExprKind::Call(
                    Call::Pending(_)
                    | Call::Failed(_)
                    | Call::Failure(_)
                    | Call::ReadPending(_)
                    | Call::ReadFailed(_)
                    | Call::ReadFailure(_)
                    | Call::Current(_)
                    | Call::Env(_)
                    | Call::HasSlot(_)
                    | Call::Router(_),
                ) => return None,
            }
        }
        found
    }

    /// `expr` when it reads what a host answers, written out again: a
    /// resource or a read of the root `root`, then any keys below it, each
    /// a value of its enum, and fields. Which of these a `given` takes is
    /// not decided here, but by the rules for a `given` written
    /// ([`Self::given_takes`]).
    fn host_read(&self, root: usize, expr: &Expr) -> Option<String> {
        self.meter.charge(1);
        match &expr.kind {
            ExprKind::Read(read) => match read {
                Read::Resource(resource) => self.resources.get(resource.0).map(|info| info.syntax.name.text.clone()),
                // A read of the root, which a `given` before the first step answers.
                Read::Asked(index) => self.components.get(root).and_then(|info| info.read_syntax.get(*index)).map(|asked| asked.name.text.clone()),
                // Read by its own name: a case name names no host's
                // answer, whatever was matched.
                Read::Matched(_)
                | Read::Prop(_)
                | Read::State(_)
                | Read::Derive(_)
                | Read::Parameter(_)
                | Read::Fact(_)
                | Read::Value { .. }
                | Read::AppOpen
                | Read::Mutation(_)
                | Read::Let(_) => None,
            },
            ExprKind::Field { of, field } => {
                let of = self.host_read(root, of)?;
                let name = match field {
                    Field::Shape { shape, index } => self.shapes.get(shape.0).and_then(|info| info.fields.get(*index))?.name.text.as_str(),
                    Field::Entry(_) => return None,
                };
                Some(format!("{of}{}{name}", words::DOT))
            }
            ExprKind::Index { of, index } => {
                // The key as a step writes it: quoted text.
                let key = key_name(self, index).and_then(|key| words::quoted(&key))?;
                let of = self.host_read(root, of)?;
                Some(format!("{of}[{key}]"))
            }
            _ => None,
        }
    }

    /// `event signed_up plan="free"`: an event the root hears on an `on`
    /// line, and its values by name, each typed as the event declares it,
    /// as a top-level test's `call` gives a send's. One that is optional
    /// and not given is `none`; one that is not optional and not given is
    /// refused. The step carries every value, in the order the event
    /// declares them: each row that hears the event takes from them what
    /// its action takes (`Trigger::heard` in `nux-machine`), as a host's
    /// start does.
    fn heard_step(&mut self, root: usize, file: usize, site: Site, event: &'a syn::Name, fields: &'a [syn::Attribute]) -> Option<TestDoes> {
        let info = self.components.get(root)?;
        let found = self
            .meter
            .each(info.hearings.iter())
            .find(|(hearing, ..)| hearing.event.text == event.text)
            .map(|(hearing, declared, _)| (hearing.host.clone(), hearing.side, *declared, hearing.navigate));
        // An opened link's address is handed by the `navigate` step, which
        // matches it as the app does.
        if let Some((.., true)) = found {
            self.ruled(file, event.span, ids::TEST_NAVIGATE_EVENT, ids::TEST_NAVIGATE_EVENT.remedy());
            return None;
        }
        let Some((host, side, declared, _)) = found else {
            // An `on` line refused where it is written, or a line of the
            // root the reader refused, may be what hears it.
            let syntaxes: Vec<&'a syn::Hearing> = info.hearing_syntax.clone();
            let written = self.meter.each(syntaxes.iter()).any(|hearing| hearing.event.text == event.text);
            if written || self.root_unsure() {
                return None;
            }
            let heard: Vec<&str> = self.meter.each(syntaxes.iter()).map(|hearing| hearing.event.text.as_str()).collect();
            let message = match heard.as_slice() {
                [] => format!("the root has no `{}` line, so nothing hears `{}`", words::ON, event.text),
                _ => format!("the root hears {}, not `{}`", listed(heard.iter().copied(), heard.len()), event.text), // unmetered: `listed` takes at most MAX_LISTED
            };
            self.refuse(file, event.span, ids::TEST_UNKNOWN_EVENT, message, ids::TEST_UNKNOWN_EVENT.remedy());
            return None;
        };
        let scope_file = self.components.get(root).map_or(file, |c| c.file);
        self.record_ref_in_scope(
            file,
            scope_file,
            event.span,
            crate::refs::SymbolId::Event(declared),
            crate::refs::RefKind::StoryRef,
            Some(&event.text),
        );
        let before = self.refusals.len();
        let mut cx = self.written_in(site, file);
        let compared = self.compared(&mut cx, root, file, Callee::Event(declared), Comparing::Event, event, fields, &[]);
        let values: Vec<(String, Ty)> = match self.declared_signature(Callee::Event(declared)) {
            Some((_, signature, _)) => self.meter.each(signature.parameters.iter()).map(|field| (field.name.text.clone(), field.ty.clone())).collect(),
            None => return None,
        };
        let mut given: Vec<Option<Expr>> = self.meter.each(values.iter()).map(|_| None).collect();
        for (at, _, value) in self.meter.each(compared) {
            if let (Compared::Written(value), Some(slot)) = (value, given.get_mut(at)) {
                *slot = Some(value);
            }
        }
        let mut out = Vec::new();
        let mut missing = Vec::new();
        for ((name, ty), value) in self.meter.each(values.into_iter().zip(given)) {
            match value {
                Some(value) => out.push(value),
                None if matches!(ty, Ty::Optional(_)) => out.push(Expr { span: event.span, ty, kind: ExprKind::None }),
                None => missing.push(name),
            }
        }
        if let Some(first) = missing.first() {
            let names = listed(missing.iter().map(String::as_str), missing.len()); // unmetered: at most MAX_LISTED taken
            let message = format!("`{} {}` gives every value `{}` has that is not optional, and not {names}", words::EVENT, event.text, event.text);
            let fix = Remedy::written(Written::EventValueMissing, format!("Give `{first}` and each other value missing, by its name: `{first}=value`."));
            self.refuse(file, event.span, ids::TEST_UNKNOWN_EVENT, message, fix);
        }
        if self.refusals.len() > before {
            return None;
        }
        Some(TestDoes::Heard { host, side, fields: out })
    }

    /// Each component a route of the root presents, once however many routes
    /// present it, in the order the routes first name it: worked out once
    /// for all the root's tests.
    pub(super) fn presented(&self, root: usize) -> Vec<usize> {
        let mut presented = Vec::new();
        let mut seen: HashMap<usize, ()> = HashMap::new();
        if let Some(info) = self.components.get(root) {
            for component in self.meter.each(info.route_components.iter()).flatten() {
                if seen.insert(*component, ()).is_none() {
                    presented.push(*component);
                }
            }
        }
        presented
    }

    /// The element a step names by its `id` (`tap`, `expect text`, `expect
    /// has`, `expect missing`): on each component presented whose view has
    /// the `id`, where it is. An `id` no component presented has is refused
    /// (`test.unknown_id`), naming the `id`s spelled near it. Whether an
    /// element is there turns only on the view's `if`s above it, which the
    /// step carries; `expect text` also reads the lines
    /// [`Self::text_lines`] reads.
    ///
    /// Resolves `"<id>" [in "<scope>" ...] [key=<lit>[, <lit>...]]` across all
    /// presented screen components, descending into nested `Use` components and
    /// keyed `For` loops (both inline and component-row) with filter-first
    /// matching (`in` scopes → `key=` compatibility → per-screen ambiguity).
    fn test_element(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, is_take: bool) -> Option<TestElement> {
        let id = &target.id;
        // 0. `take` recordings lower into PRMR v4 bare-ID steps, so qualified
        //    `in` / `key=` selectors are refused with `test.qualified_in_take`.
        if is_take && (!target.scopes.is_empty() || !target.keys.is_empty()) {
            let at = target
                .scopes
                .first()
                .map(|s| s.span)
                .or_else(|| target.keys.first().map(|k| k.span))
                .unwrap_or(id.span);
            let message = "`in` and `key=` selectors are supported in `test` blocks, not in `take` recordings".to_owned();
            let fix = Remedy::written(
                Written::QualifiedInTake,
                "Use a unique bare element `id` in `take`, or move this qualified step into a `test` block.".to_owned(),
            );
            self.refuse(file, at, ids::TEST_QUALIFIED_IN_TAKE, message, fix);
            return None;
        }

        self.prepare_test_id_query(presented, &id.text);

        let mut candidates: Vec<Candidate> = Vec::new();
        let mut cand_index: HashMap<CandidateKey, usize> = HashMap::new();
        let mut left_out = false;
        let mut refused_in_part = false;
        let mut tag_hit: Option<String> = None;
        let mut visited_ids: std::collections::HashSet<usize> = std::collections::HashSet::new();

        for component in self.meter.each(presented.iter().copied()) {
            if !self.component_may_contain_id(component, &id.text) {
                continue;
            }
            let Some(info) = self.components.get(component) else { continue };
            let mut active_comps = vec![component];
            let mut steps = Vec::new();
            let mut scopes = Vec::new();
            let mut under = Vec::new();
            let mut for_keys = Vec::new();
            let empty_filled = std::collections::BTreeSet::new();
            self.note_component_ids(component, &id.text, &mut visited_ids, &mut tag_hit, &mut left_out);
            self.collect_candidates(
                component,
                component,
                &info.view,
                &id.text,
                &empty_filled,
                false,
                &mut active_comps,
                &mut steps,
                &mut scopes,
                &mut under,
                &mut for_keys,
                &mut candidates,
                &mut cand_index,
                &mut refused_in_part,
                &mut left_out,
                &mut tag_hit,
                &mut visited_ids,
            );
        }

        // 1. Existence check.
        if candidates.is_empty() {
            if let Some(tag) = tag_hit {
                self.step_names_tag(file, id, &tag);
                return None;
            }
            if left_out || refused_in_part || (self.read_refused && self.may_hold_id()) {
                return None;
            }
            self.unknown_id(file, presented, id);
            return None;
        }

        // In `take`, bare-ID PRMR v4 playback cannot distinguish a standalone
        // element from a `for` row sharing the same `id` on the same screen, so
        // check per-screen ambiguity across active candidates BEFORE key-depth
        // filtering.
        if is_take {
            let active_take = self.active_candidates_per_screen(&candidates);
            if !self.check_screen_ambiguity_refs(file, id, &active_take, true) {
                return None;
            }
        }

        // 2. Progressive scope filter (`in "<scope>"` ordered subsequence match)
        //    so a failing later qualifier blames that qualifier and lists the
        //    remaining nested scopes under the matched prefix.
        let scoped: Vec<Candidate> = if target.scopes.is_empty() {
            candidates
        } else {
            let mut active: Vec<(usize, Vec<Option<usize>>)> = Vec::new();
            for (cand_idx, cand) in self.meter.each(candidates.iter().enumerate()) {
                let cursors: Vec<Option<usize>> = self.meter.each(cand.scope_chains.iter()).map(|_| Some(0)).collect();
                active.push((cand_idx, cursors));
            }
            for (step_idx, want) in self.meter.each(target.scopes.iter().enumerate()) {
                let mut next_active: Vec<(usize, Vec<Option<usize>>)> = Vec::new();
                for (cand_idx, cursors) in self.meter.each(&active) {
                    let cand = &candidates[*cand_idx];
                    let mut next_cursors: Vec<Option<usize>> = Vec::new();
                    let mut any_match = false;
                    for (chain, cursor) in self.meter.each(cand.scope_chains.iter().zip(cursors.iter())) {
                        let advanced = if let Some(pos) = *cursor {
                            let found = self
                                .meter
                                .each(chain[pos..].iter().enumerate())
                                .find_map(|(rel, s)| (s == &want.text).then_some(pos.saturating_add(rel).saturating_add(1)));
                            if found.is_some() {
                                any_match = true;
                            }
                            found
                        } else {
                            None
                        };
                        next_cursors.push(advanced);
                    }
                    if any_match {
                        next_active.push((*cand_idx, next_cursors));
                    }
                }
                if next_active.is_empty() {
                    let mut seen = std::collections::BTreeSet::new();
                    for (cand_idx, cursors) in self.meter.each(&active) {
                        let cand = &candidates[*cand_idx];
                        for (chain, cursor) in self.meter.each(cand.scope_chains.iter().zip(cursors.iter())) {
                            if let Some(pos) = *cursor
                                && pos < chain.len()
                            {
                                let parts: Vec<String> = self.meter.each(&chain[pos..]).map(|s| format!("\"{s}\"")).collect();
                                self.meter.charge(parts.len().saturating_add(1));
                                seen.insert(parts.join(" -> "));
                            }
                        }
                    }
                    let labels: Vec<String> = self.meter.each(seen).collect();
                    self.meter.charge(labels.len().saturating_add(1));
                    let joined = labels.join(", ");
                    let message = if step_idx == 0 {
                        let avail = if labels.is_empty() {
                            format!("`{}` has no enclosing component `id` scopes", id.text)
                        } else {
                            format!("available enclosing scopes for `{}`: {joined}", id.text)
                        };
                        format!("no `{}` sits inside scope `{}`; {avail}", id.text, want.text)
                    } else {
                        let avail = if labels.is_empty() {
                            "no further enclosing component `id` scopes sit inside the preceding `in` scope(s)".to_owned()
                        } else {
                            format!("available nested scopes under the preceding `in` scope(s): {joined}")
                        };
                        format!("no `{}` sits inside scope `{}` under the preceding `in` scope(s); {avail}", id.text, want.text)
                    };
                    let fix = Remedy::written(
                        Written::UnknownScope,
                        "Use one of the enclosing component `id`s above, or add `id=\"...\"` to the enclosing component use.".to_owned(),
                    );
                    self.refuse(file, want.span, ids::TEST_UNKNOWN_SCOPE, message, fix);
                    return None;
                }
                active = next_active;
            }
            let mut keep: Vec<bool> = self.meter.each(0..candidates.len()).map(|_| false).collect();
            for (cand_idx, _) in self.meter.each(&active) {
                keep[*cand_idx] = true;
            }
            let mut matched = Vec::new();
            for (cand, kept) in self.meter.each(candidates.into_iter().zip(keep)) {
                if kept {
                    matched.push(cand);
                }
            }
            matched
        };

        // 3. Key compatibility filter (`key=<lit>[, <lit>...]`).
        let mut compatible: Vec<(Candidate, Vec<RowKeyLiteral>)> = Vec::new();
        let mut mismatches: Vec<KeyMismatch> = Vec::new();
        let any_inside_for = self.meter.each(&scoped).any(|c| !c.for_keys.is_empty());
        let all_outside_for = self.meter.each(&scoped).all(|c| c.for_keys.is_empty());
        for cand in self.meter.each(scoped) {
            match self.match_keys(&cand.for_keys, &target.keys) {
                Ok(keys) => compatible.push((cand, keys)),
                Err(mismatch) => mismatches.push(mismatch),
            }
        }
        if compatible.is_empty() {
            if target.keys.is_empty() && any_inside_for {
                if !refused_in_part {
                    self.step_names_row(file, id, is_take);
                }
                return None;
            }
            if !target.keys.is_empty() && all_outside_for {
                let at = target.keys[0].span;
                let message = format!(
                    "`key=` was written for `{}`, which is not inside a `{}` loop",
                    id.text, words::FOR
                );
                let fix = Remedy::written(
                    Written::KeyOutsideFor,
                    format!("Remove `key=...` from this step, or place `{}` inside a keyed `{}` loop.", id.text, words::FOR),
                );
                self.refuse(file, at, ids::TEST_KEY_OUTSIDE_FOR, message, fix);
                return None;
            }
            // Type / count / enum-member / moment mismatch — build the refusal
            // at a single source site so the place tag appears once.
            let first = self
                .meter
                .each(mismatches)
                .find(|m| !matches!(m, KeyMismatch::MissingKey | KeyMismatch::OutsideFor));
            let mismatch_diag = match first {
                Some(KeyMismatch::WrongCount { expected, got, span }) => Some((
                    span,
                    format!(
                        "`{}` sits inside {expected} nested `{}` loop(s), so `key=` expects {expected} literal(s), found {got}",
                        id.text, words::FOR
                    ),
                    format!("Write {expected} comma-separated literal key(s) matching each enclosing `{}` loop, outermost first.", words::FOR),
                )),
                Some(KeyMismatch::MomentUnsupported { span }) => Some((
                    span,
                    format!(
                        "`{}` is inside a `{}` keyed by `moment`, which cannot be written as a `key=` literal",
                        id.text, words::FOR
                    ),
                    "Key the `for` loop by a `string`, `enum`, `number`, `boolean`, or `duration` field to target a row with `key=`.".to_owned(),
                )),
                Some(KeyMismatch::BadEnumMember { span, key_index, enum_id }) => {
                    let value = match target.keys.get(key_index).map(|k| &k.kind) {
                        Some(syn::PlainKeyKind::Text(s)) => s.as_str(),
                        _ => "",
                    };
                    let members = self.written_members(enum_id);
                    let quoted: Vec<String> = self
                        .meter
                        .each(members)
                        .map(|m| {
                            self.meter.charge(m.len());
                            format!("`\"{m}\"`")
                        })
                        .collect();
                    self.meter.charge(quoted.len().saturating_add(1));
                    let choices = quoted.join(", ");
                    Some((
                        span,
                        format!(
                            "`\"{value}\"` is not a member of the enclosing `{}` key enum (expected one of {choices})",
                            words::FOR
                        ),
                        format!("Use one of the declared enum members: {choices}."),
                    ))
                }
                Some(KeyMismatch::TypeMismatch { span, expected, got }) => Some((
                    span,
                    format!(
                        "`key=` literal has type `{got}`, but the enclosing `{}` loop's `key=` has type `{expected}`",
                        words::FOR
                    ),
                    format!("Write a `{expected}` literal in `key=` to match the `{}` loop.", words::FOR),
                )),
                _ => None,
            };
            if let Some((span, message, fix_text)) = mismatch_diag {
                let fix = Remedy::written(Written::KeyTypeMismatch, fix_text);
                self.refuse(file, span, ids::TEST_KEY_TYPE_MISMATCH, message, fix);
            } else {
                self.step_names_row(file, id, is_take);
            }
            return None;
        }

        // 4. Prefer active candidates per screen among key-compatible matches,
        //    retaining pruned-only matches (e.g. for `expect missing`), then
        //    check per-screen ambiguity.
        let compatible = self.filter_active_compatible_per_screen(compatible);
        let compat_refs: Vec<&Candidate> = self.meter.each(&compatible).map(|(c, _)| c).collect();
        if !self.check_screen_ambiguity_refs(file, id, &compat_refs, false) {
            return None;
        }

        // 5. Lower compatible candidates into `ElementOn` entries.
        let element_keys = compatible.first().map(|(_, k)| k.clone()).unwrap_or_default();
        self.charge_row_keys(&element_keys);
        self.meter.charge(compatible.len());
        let mut on = Vec::with_capacity(compatible.len());
        for (cand, resolved_keys) in self.meter.each(compatible) {
            let mut key_idx = 0usize;
            self.meter.charge(cand.steps.len());
            let mut steps = Vec::with_capacity(cand.steps.len());
            for raw in self.meter.each(cand.steps) {
                match raw {
                    RawStep::UseComponent { span } => steps.push(CheckedStep::UseComponent { span }),
                    RawStep::UseSlot { span, slot, receiver_for_spans, receiver_use_spans } => {
                        let mut receiver_keys = Vec::new();
                        for for_span in self.meter.each(receiver_for_spans) {
                            let key = resolved_keys.get(key_idx).cloned().unwrap_or_else(|| RowKeyLiteral::Text(String::new()));
                            self.charge_row_key(&key);
                            key_idx = key_idx.saturating_add(1);
                            receiver_keys.push((for_span, key));
                        }
                        steps.push(CheckedStep::UseSlot { span, slot, receiver_keys, receiver_uses: receiver_use_spans });
                    }
                    RawStep::ForRow { span, into_slot, slot, receiver_for_spans, receiver_use_spans } => {
                        let key = resolved_keys.get(key_idx).cloned().unwrap_or_else(|| RowKeyLiteral::Text(String::new()));
                        self.charge_row_key(&key);
                        key_idx = key_idx.saturating_add(1);
                        let mut receiver_keys = Vec::new();
                        for for_span in self.meter.each(receiver_for_spans) {
                            let rk = resolved_keys.get(key_idx).cloned().unwrap_or_else(|| RowKeyLiteral::Text(String::new()));
                            self.charge_row_key(&rk);
                            key_idx = key_idx.saturating_add(1);
                            receiver_keys.push((for_span, rk));
                        }
                        steps.push(CheckedStep::ForRow { span, key, into_slot, slot, receiver_keys, receiver_uses: receiver_use_spans });
                    }
                }
            }
            let under = self
                .meter
                .each(cand.under)
                .map(|(depth, comp, u)| (depth, ComponentId(comp), u))
                .collect();
            on.push(ElementOn {
                component: ComponentId(cand.screen),
                steps,
                view: ComponentId(cand.view),
                element: cand.element,
                tag: cand.tag,
                under,
                lines: cand.lines,
                input: cand.input,
                has_swiperight: cand.has_swiperight,
                has_swipeleft: cand.has_swipeleft,
                has_swipeup: cand.has_swipeup,
                has_swipedown: cand.has_swipedown,
                has_drag_timeline: cand.has_drag_timeline,
                pointer_draggable: cand.pointer_draggable,
                scroll_axis: cand.scroll_axis,
                scroll_snap: cand.scroll_snap,
                focusable: cand.focusable,
            });
        }
        self.meter.charge(id.text.len());
        let scopes = self.meter.each(&target.scopes).map(|s| s.text.clone()).collect();
        Some(TestElement { id: id.clone(), scopes, keys: element_keys, on })
    }

    fn note_component_ids(
        &self,
        comp: usize,
        id: &str,
        visited_ids: &mut std::collections::HashSet<usize>,
        tag_hit: &mut Option<String>,
        left_out: &mut bool,
    ) {
        if !visited_ids.insert(comp) {
            return;
        }
        let Some(info) = self.components.get(comp) else { return };
        match info.ids.get(id) {
            Some(IdPlace::Tag { tag, .. } | IdPlace::HostTag { tag, .. }) => {
                if tag_hit.is_none() {
                    *tag_hit = Some(tag.clone());
                }
            }
            Some(_) => {
                *left_out = true;
            }
            None => {}
        }
    }

    fn check_screen_ambiguity_refs(&mut self, file: usize, id: &'a syn::Text, candidates: &[&Candidate], is_take: bool) -> bool {
        let mut by_screen: std::collections::BTreeMap<usize, Vec<&Candidate>> = std::collections::BTreeMap::new();
        for cand in self.meter.each(candidates) {
            by_screen.entry(cand.screen).or_default().push(*cand);
        }
        for (screen, group) in self.meter.each(by_screen) {
            if group.len() > 1 {
                let screen_name = self.components.get(screen).map_or("?", |c| c.syntax.name.text.as_str());
                let distinct_scopes: Vec<String> = {
                    let mut seen = std::collections::BTreeSet::new();
                    for cand in self.meter.each(&group) {
                        // Pick the most specific non-empty scope chain for this candidate.
                        if let Some(best) = self
                            .meter
                            .each(&cand.scope_chains)
                            .filter(|chain| !chain.is_empty())
                            .max_by_key(|chain| chain.len())
                        {
                            let parts: Vec<String> = self.meter.each(best).map(|n| format!("`in \"{n}\"`")).collect();
                            self.meter.charge(parts.len().saturating_add(1));
                            seen.insert(parts.join(" "));
                        }
                    }
                    self.meter.each(seen).collect()
                };
                self.meter.charge(distinct_scopes.len().saturating_add(1));
                let joined_scopes = distinct_scopes.join(", ");
                let (message, fix_text) = if is_take {
                    (
                        format!(
                            "`{}` matches {} elements on `{screen_name}`, and a `take` step requires a unique `id` on each screen",
                            id.text,
                            group.len()
                        ),
                        "Give each element on the screen a distinct `id`, or write the disambiguated assertion in a `test` block.".to_owned(),
                    )
                } else if distinct_scopes.len() >= group.len() {
                    (
                        format!(
                            "`{}` matches {} elements on `{screen_name}` ({joined_scopes})",
                            id.text,
                            group.len(),
                        ),
                        format!("Narrow the step with one of: {joined_scopes}."),
                    )
                } else {
                    (
                        format!(
                            "`{}` matches {} elements on `{screen_name}`",
                            id.text,
                            group.len()
                        ),
                        "Add a distinct `id=\"...\"` to each enclosing component use and disambiguate with `in \"<scope>\"`.".to_owned(),
                    )
                };
                let fix = Remedy::written(Written::AmbiguousId, fix_text);
                self.refuse(file, id.span, ids::TEST_AMBIGUOUS_ID, message, fix);
                return false;
            }
        }
        true
    }

    fn match_keys(&self, for_keys: &[Ty], want_keys: &[syn::PlainKey]) -> Result<Vec<RowKeyLiteral>, KeyMismatch> {
        if for_keys.len() != want_keys.len() {
            if want_keys.is_empty() {
                return Err(KeyMismatch::MissingKey);
            }
            if for_keys.is_empty() {
                return Err(KeyMismatch::OutsideFor);
            }
            return Err(KeyMismatch::WrongCount {
                expected: for_keys.len(),
                got: want_keys.len(),
                span: want_keys[0].span,
            });
        }
        self.meter.charge(want_keys.len());
        let mut out = Vec::with_capacity(want_keys.len());
        for (key_index, (ty, plain)) in self.meter.each(for_keys.iter().zip(want_keys.iter()).enumerate()) {
            match (ty, &plain.kind) {
                (Ty::Moment, _) => {
                    return Err(KeyMismatch::MomentUnsupported { span: plain.span });
                }
                (Ty::Text, syn::PlainKeyKind::Text(s)) => {
                    self.meter.charge(s.len().saturating_add(1));
                    out.push(RowKeyLiteral::Text(s.clone()));
                }
                (Ty::Enum(enum_id), syn::PlainKeyKind::Text(s)) => {
                    if self.member_of(*enum_id, s).is_some() {
                        self.meter.charge(s.len().saturating_add(1));
                        out.push(RowKeyLiteral::Text(s.clone()));
                    } else {
                        return Err(KeyMismatch::BadEnumMember {
                            span: plain.span,
                            key_index,
                            enum_id: *enum_id,
                        });
                    }
                }
                (Ty::Number, syn::PlainKeyKind::Number(n)) => match RowKeyLiteral::number(*n) {
                    Some(lit) => out.push(lit),
                    None => {
                        return Err(KeyMismatch::TypeMismatch {
                            span: plain.span,
                            expected: "number".to_owned(),
                            got: "non-finite number".to_owned(),
                        });
                    }
                },
                (Ty::Boolean, syn::PlainKeyKind::Bool(b)) => {
                    out.push(RowKeyLiteral::Bool(*b));
                }
                (Ty::Duration, syn::PlainKeyKind::Duration { duration, negative }) => {
                    out.push(RowKeyLiteral::from_duration(duration, *negative));
                }
                (expected_ty, got_kind) => {
                    let expected = match expected_ty {
                        Ty::Text => "string".to_owned(),
                        Ty::Enum(_) => "enum".to_owned(),
                        Ty::Number => "number".to_owned(),
                        Ty::Boolean => "boolean".to_owned(),
                        Ty::Duration => "duration".to_owned(),
                        other => format!("{other:?}"),
                    };
                    let got = match got_kind {
                        syn::PlainKeyKind::Text(_) => "string",
                        syn::PlainKeyKind::Number(_) => "number",
                        syn::PlainKeyKind::Bool(_) => "boolean",
                        syn::PlainKeyKind::Duration { .. } => "duration",
                    }
                    .to_owned();
                    return Err(KeyMismatch::TypeMismatch { span: plain.span, expected, got });
                }
            }
        }
        Ok(out)
    }

    /// `tap "id"`: the element, never an `input`, which is typed into
    /// (`test.tap_input`).
    fn tapped(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, is_take: bool) -> Option<TestDoes> {
        let element = self.test_element(file, presented, target, is_take)?;
        let id = &target.id;
        if let Some(on) = self.meter.each(&element.on).find(|on| on.input.is_some()) {
            let message = format!("`{}` is an `{}`, so a tap on it starts typing and runs no action", id.text, words::INPUT);
            self.on_element(file, id, on, ids::TEST_TAP_INPUT, message);
            return None;
        }
        Some(TestDoes::Tap(element))
    }

    /// `tap "id" twice`: the element, never an `input` (`test.tap_input`).
    fn tapped_twice(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, is_take: bool) -> Option<TestDoes> {
        let element = self.test_element(file, presented, target, is_take)?;
        let id = &target.id;
        if let Some(on) = self.meter.each(&element.on).find(|on| on.input.is_some()) {
            let message = format!("`{}` is an `{}`, so tapping it starts typing and runs no action", id.text, words::INPUT);
            self.on_element(file, id, on, ids::TEST_TAP_INPUT, message);
            return None;
        }
        Some(TestDoes::TapTwice(element))
    }

    /// `press "id"`: long press on the element, never an `input`
    /// (`test.tap_input`).
    fn pressed(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, is_take: bool) -> Option<TestDoes> {
        let element = self.test_element(file, presented, target, is_take)?;
        let id = &target.id;
        if let Some(on) = self.meter.each(&element.on).find(|on| on.input.is_some()) {
            let message = format!("`{}` is an `{}`, so pressing it starts typing and runs no action", id.text, words::INPUT);
            self.on_element(file, id, on, ids::TEST_TAP_INPUT, message);
            return None;
        }
        Some(TestDoes::Press(element))
    }

    /// `focus "<id>"` / `blur "<id>"`: resolves the control and checks it is
    /// a built-in focusable control (`input`, `button`, `toggle`, `slider`, `select`).
    fn focused_step(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, focus: bool, is_take: bool) -> Option<TestDoes> {
        let element = self.test_element(file, presented, target, is_take)?;
        let id = &target.id;
        if !self.meter.each(&element.on).any(|on| on.focusable || self.incomplete_component(on.view.0)) {
            if let Some(on) = element.on.first() {
                let verb = if focus { words::FOCUS } else { words::BLUR };
                let message = format!(
                    "`{}` is a `{}`, which cannot be targeted by `{verb}`: only `input`, `button`, `toggle`, `slider`, and `select` are focusable",
                    id.text, on.tag.text
                );
                self.on_element(file, id, on, ids::CONTROL_NOT_FOCUSABLE, message);
            }
            return None;
        }
        Some(if focus { TestDoes::Focus(element) } else { TestDoes::Blur(element) })
    }

    /// `swipe "<id>" up|down|left|right [<share>]`: checks the share is
    /// in `(0, 1]`, resolves the element, and for `left`/`right` checks
    /// that at least one presented element with that `id` has
    /// `swipeleft=`/`swiperight=`.
    fn swiped_element(
        &mut self,
        file: usize,
        presented: &[usize],
        target: &'a syn::ElementTarget,
        direction: SwipeDirection,
        share: Option<(f64, Span)>,
        is_take: bool,
    ) -> Option<TestDoes> {
        let id = &target.id;
        let share_value = match share {
            Some((value, span)) => {
                if !value.is_finite() || value <= 0.0 || value > 1.0 {
                    let message = format!("a `{}` share is above 0 and at most 1, and `{value}` is outside that", words::SWIPE);
                    self.refuse(file, span, ids::STEP_PACING_VALUE, message, ids::STEP_PACING_VALUE.remedy());
                    return None;
                }
                value
            }
            None => take_clock::DEFAULT_SWIPE_SHARE,
        };
        let element = self.test_element(file, presented, target, is_take)?;
        let (attr, side) = match direction {
            SwipeDirection::Right => (words::SWIPERIGHT, "right"),
            SwipeDirection::Left => (words::SWIPELEFT, "left"),
            SwipeDirection::Up => (words::SWIPEUP, "up"),
            SwipeDirection::Down => (words::SWIPEDOWN, "down"),
        };
        let any = self.meter.each(&element.on).any(|on| {
            let handled = match direction {
                SwipeDirection::Right => on.has_swiperight,
                SwipeDirection::Left => on.has_swipeleft,
                SwipeDirection::Up => on.has_swipeup,
                SwipeDirection::Down => on.has_swipedown,
            };
            let snapped_scroll = on.tag.text == words::SCROLL
                && on.scroll_snap != crate::checked::ScrollSnap::None
                && match (on.scroll_axis, direction) {
                    (crate::checked::ScrollAxis::X, SwipeDirection::Left | SwipeDirection::Right)
                    | (crate::checked::ScrollAxis::Y, SwipeDirection::Up | SwipeDirection::Down) => true,
                    _ => false,
                };
            handled || snapped_scroll || self.incomplete_component(on.view.0)
        });
        if !any {
            let message = format!("`{}` has no `{attr}=`, so swiping it {side} runs nothing", id.text);
            let fix = Remedy::written_ways(
                Written::StepSwipeTarget,
                format!("Add `{attr}=<action>` to `{}` or remove this swipe step.", id.text),
                2,
            );
            let mut found = Raised::new(file, id.span, ids::STEP_SWIPE_TARGET, message, fix);
            if let Some(first) = element.on.first() {
                found.also.push(self.written_here(id, first));
            }
            self.raise(found);
            return None;
        }
        Some(TestDoes::SwipeElement { element, direction, share: share_value })
    }

    /// `flick "<id>" up|down|left|right`: resolves the element.
    fn flicked(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, direction: SwipeDirection, is_take: bool) -> Option<TestDoes> {
        let element = self.test_element(file, presented, target, is_take)?;
        Some(TestDoes::Flick { element, direction })
    }

    /// `scroll "<id>" by <x> <y>`: resolves the element and checks it is
    /// a `scroll` (`step.scroll_target`).
    fn scrolled(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, x: f64, y: f64, is_take: bool) -> Option<TestDoes> {
        let element = self.test_element(file, presented, target, is_take)?;
        let id = &target.id;
        let any_scroll = self.meter.each(&element.on).any(|on| on.tag.text == words::SCROLL || self.incomplete_component(on.view.0));
        if !any_scroll {
            if let Some(first) = element.on.first() {
                let message = format!("`{}` is a `{}`, not a `{}`", id.text, first.tag.text, words::SCROLL);
                self.on_element(file, id, first, ids::STEP_SCROLL_TARGET, message);
            }
            return None;
        }
        Some(TestDoes::Scroll { element, x, y })
    }

    /// `scroll "<id>" to <target>`: resolves the element and checks it is
    /// a `scroll` (`step.scroll_target`).
    fn scrolled_to(&mut self, file: usize, presented: &[usize], target_el: &'a syn::ElementTarget, target: f64, is_take: bool) -> Option<TestDoes> {
        let element = self.test_element(file, presented, target_el, is_take)?;
        let id = &target_el.id;
        let any_scroll = self.meter.each(&element.on).any(|on| on.tag.text == words::SCROLL || self.incomplete_component(on.view.0));
        if !any_scroll {
            if let Some(first) = element.on.first() {
                let message = format!("`{}` is a `{}`, not a `{}`", id.text, first.tag.text, words::SCROLL);
                self.on_element(file, id, first, ids::STEP_SCROLL_TARGET, message);
            }
            return None;
        }
        Some(TestDoes::ScrollTo { element, target })
    }

    /// `drag "<id>" by <x> <y>`: resolves the element and checks it either
    /// declares `-primer-drag-timeline=` or handles pointer drags natively
    /// (`scene3d`, `canvas`, or `model3d` with `orbit` enabled)
    /// (`step.drag_target`).
    fn dragged(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, x: f64, y: f64, is_take: bool) -> Option<TestDoes> {
        let element = self.test_element(file, presented, target, is_take)?;
        let id = &target.id;
        let any_drag = self
            .meter
            .each(&element.on)
            .any(|on| on.has_drag_timeline || on.pointer_draggable || self.incomplete_component(on.view.0));
        if !any_drag {
            if let Some(first) = element.on.first() {
                let message = if first.tag.text == crate::library::MODEL3D {
                    format!(
                        "`{}` is a `{}` without `{}=\"drag\"` (or `{}=true`), so dragging it runs nothing",
                        id.text,
                        crate::library::MODEL3D,
                        words::MODEL3D_ORBIT,
                        words::MODEL3D_ORBIT,
                    )
                } else {
                    format!(
                        "`{}` is a `{}` with no `{}=`, so it cannot be dragged",
                        id.text,
                        first.tag.text,
                        words::DRAG_TIMELINE,
                    )
                };
                self.on_element(file, id, first, ids::STEP_DRAG_TARGET, message);
            }
            return None;
        }
        Some(TestDoes::Drag { element, x, y })
    }

    /// `type "id" "text"`, `type "id" key "Enter"`: an `input`
    /// (`test.type_target`), with text no longer than its `maxlength`
    /// on every component that has it (`test.typed_length`), or Return, the
    /// one key (`test.key`), into an `input` with a `submit=`
    /// (`test.no_submit`).
    fn typed_step(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, typed: &'a syn::Typed, is_take: bool) -> Option<TestDoes> {
        let id = &target.id;
        if let syn::Typed::Key(key) = typed {
            self.meter.charge(key.text.len());
            if key.text != words::ENTER {
                let message = format!("a `{}` step presses `{} \"{}\"` alone, and this presses `{}`", words::TYPE, words::KEY, words::ENTER, key.text);
                self.refuse(file, key.span, ids::TEST_KEY, message, ids::TEST_KEY.remedy());
                return None;
            }
        }
        let element = self.test_element(file, presented, target, is_take)?;
        if let Some(on) = self.meter.each(&element.on).find(|on| on.input.is_none()) {
            let message = format!("`{}` is a `{}`, and only an `{}` takes typed text", id.text, on.tag.text, words::INPUT);
            self.on_element(file, id, on, ids::TEST_TYPE_TARGET, message);
            return None;
        }
        let typed = match typed {
            syn::Typed::Text(text) => {
                self.meter.charge(text.text.len());
                // Counted as the field keeps it, one line, in UTF-16 code units.
                let count = primer_plan::field::one_line(&text.text).encode_utf16().count(); // unmetered: charged above
                if let Some((on, most)) = self.meter.each(&element.on).find_map(|on| on.input.filter(|(most, _)| usize::try_from(*most).is_ok_and(|most| count > most)).map(|(most, _)| (on, most))) {
                    let message = format!("this types {count} UTF-16 code units into `{}`, which takes at most {most}; most emoji count 2", id.text);
                    let on = on.clone();
                    let mut found = Raised::new(file, text.span, ids::TEST_TYPED_LENGTH, message, ids::TEST_TYPED_LENGTH.remedy());
                    found.also.push(self.written_here(id, &on));
                    self.raise(found);
                    return None;
                }
                Typed::Text(text.text.clone())
            }
            syn::Typed::Key(_) => {
                if let Some(on) = self.meter.each(&element.on).find(|on| on.input.is_some_and(|(_, submit)| !submit)) {
                    let message = format!("`{}` has no `{}=`, so Return in it runs nothing", id.text, primer_plan::property::words::SUBMIT);
                    self.on_element(file, id, on, ids::TEST_NO_SUBMIT, message);
                    return None;
                }
                Typed::Enter
            }
        };
        Some(TestDoes::Type(element, typed))
    }

    /// `slide "vol" 75`: sets a `slider` to `value`.
    fn slide_step(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, value: (f64, Span), is_take: bool) -> Option<TestDoes> {
        let element = self.test_element(file, presented, target, is_take)?;
        let id = &target.id;
        if let Some(on) = self.meter.each(&element.on).find(|on| on.tag.text != words::SLIDER) {
            let message = format!("`{}` is a `{}`, and only a `{}` takes `{}`", id.text, on.tag.text, words::SLIDER, words::SLIDE);
            self.on_element(file, id, on, ids::TEST_TYPE_TARGET, message);
            return None;
        }
        Some(TestDoes::Slide(element, value.0))
    }

    /// `select "plan" "pro"`: chooses an option on a `select`.
    fn select_step(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, value: &'a syn::Text, is_take: bool) -> Option<TestDoes> {
        let element = self.test_element(file, presented, target, is_take)?;
        let id = &target.id;
        if let Some(on) = self.meter.each(&element.on).find(|on| on.tag.text != words::SELECT) {
            let message = format!("`{}` is a `{}`, and only a `{}` takes `{}`", id.text, on.tag.text, words::SELECT, words::SELECT);
            self.on_element(file, id, on, ids::TEST_TYPE_TARGET, message);
            return None;
        }
        self.meter.charge(value.text.len());
        Some(TestDoes::Select(element, value.text.clone()))
    }

    /// Refuses a step at its `id`, as `kind`, pointing also at where the
    /// element it names is written.
    fn on_element(&mut self, file: usize, id: &'a syn::Text, on: &ElementOn, kind: crate::refusals::Kind, message: String) {
        let seen = self.written_here(id, on);
        let mut found = Raised::new(file, id.span, kind, message, kind.remedy());
        found.also.push(seen);
        self.raise(found);
    }

    /// Where the element a step names is written.
    fn written_here(&self, id: &syn::Text, on: &ElementOn) -> Seen {
        let file = self.components.get(on.view.0).map_or(0, |info| info.file);
        Seen { file, at: on.tag.span, note: format!("`{}` is written here", id.text) }
    }

    /// Evaluates a compile-time constant boolean expression (`true`, `false`,
    /// `not`, `and`, `or`, `if`, and literal comparisons), returning `None`
    /// when the outcome genuinely depends on runtime state.
    fn eval_const_bool(&self, expr: &Expr, depth: usize) -> Option<bool> {
        const MAX_DEPTH: usize = 16;
        if depth >= MAX_DEPTH || self.meter.out() {
            return None;
        }
        self.meter.charge(1);
        let next = depth.saturating_add(1);
        match &expr.kind {
            ExprKind::Boolean(flag) => Some(*flag),
            ExprKind::As(inner) => self.eval_const_bool(inner, next),
            ExprKind::Not(inner) => self.eval_const_bool(inner, next).map(|b| !b),
            ExprKind::Binary { operator: syn::Operator::And, left, right } => {
                match (self.eval_const_bool(left, next), self.eval_const_bool(right, next)) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (Some(true), Some(true)) => Some(true),
                    _ => None,
                }
            }
            ExprKind::Binary { operator: syn::Operator::Or, left, right } => {
                match (self.eval_const_bool(left, next), self.eval_const_bool(right, next)) {
                    (Some(true), _) | (_, Some(true)) => Some(true),
                    (Some(false), Some(false)) => Some(false),
                    _ => None,
                }
            }
            ExprKind::Binary { operator, left, right } => {
                self.eval_const_cmp(*operator, left, right, next)
            }
            ExprKind::If { condition, then, otherwise } => match self.eval_const_bool(condition, next) {
                Some(true) => self.eval_const_bool(then, next),
                Some(false) => self.eval_const_bool(otherwise, next),
                None => match (self.eval_const_bool(then, next), self.eval_const_bool(otherwise, next)) {
                    (Some(a), Some(b)) if a == b => Some(a),
                    _ => None,
                },
            },
            _ => None,
        }
    }

    fn eval_const_cmp(&self, op: syn::Operator, left: &Expr, right: &Expr, depth: usize) -> Option<bool> {
        let num = |e: &Expr| -> Option<f64> {
            match &e.kind {
                ExprKind::Number(n) if n.is_finite() => Some(*n),
                ExprKind::Negative(inner) => match &inner.kind {
                    ExprKind::Number(n) if n.is_finite() => Some(-*n),
                    _ => None,
                },
                _ => None,
            }
        };
        if let (Some(a), Some(b)) = (num(left), num(right)) {
            return match op {
                syn::Operator::Equal => Some(a == b),
                syn::Operator::NotEqual => Some(a != b),
                syn::Operator::Less => Some(a < b),
                syn::Operator::AtMost => Some(a <= b),
                syn::Operator::Greater => Some(a > b),
                syn::Operator::AtLeast => Some(a >= b),
                _ => None,
            };
        }
        if let (Some(a), Some(b)) = (self.eval_const_bool(left, depth), self.eval_const_bool(right, depth)) {
            return match op {
                syn::Operator::Equal => Some(a == b),
                syn::Operator::NotEqual => Some(a != b),
                _ => None,
            };
        }
        if let (ExprKind::Text(a), ExprKind::Text(b)) = (&left.kind, &right.kind) {
            return match op {
                syn::Operator::Equal => Some(a == b),
                syn::Operator::NotEqual => Some(a != b),
                _ => None,
            };
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn make_candidate(
        &self,
        screen: usize,
        view: usize,
        element: &ElementDecl,
        filled_slots: &std::collections::BTreeSet<Option<String>>,
        pruned: bool,
        steps: Vec<RawStep>,
        scopes: Vec<String>,
        under: Vec<(usize, usize, Under)>,
        for_keys: Vec<Ty>,
    ) -> Candidate {
        let lines = self.text_lines(element, filled_slots);
        let input = (element.tag.text == words::INPUT)
            .then(|| element.input.as_ref().map_or((words::MAXLENGTH_MOST, true), |input| (input.maxlength, input.submit.is_some())));
        let focusable = matches!(
            element.tag.text.as_str(),
            words::INPUT | words::BUTTON | words::TOGGLE | words::SLIDER | words::SELECT
        );
        let pointer_draggable = matches!(
            element.tag.text.as_str(),
            crate::library::SCENE3D | crate::library::CANVAS
        ) || (element.tag.text == crate::library::MODEL3D
            && element.model3d.as_ref().is_none_or(|model| match model.orbit.as_ref() {
                None => false,
                Some(crate::checked::Shown::Fixed(expr) | crate::checked::Shown::Bound(expr)) => {
                    self.eval_const_bool(expr, 0).unwrap_or(true)
                }
                Some(_) => true,
            }));
        Candidate {
            screen,
            view,
            element: element.span,
            tag: element.tag.clone(),
            lines,
            input,
            has_swiperight: element.swiperight.is_some(),
            has_swipeleft: element.swipeleft.is_some(),
            has_swipeup: element.swipeup.is_some(),
            has_swipedown: element.swipedown.is_some(),
            has_drag_timeline: element.drag_timeline.is_some(),
            pointer_draggable,
            scroll_axis: element.scroll_axis,
            scroll_snap: element.scroll.as_ref().map_or(crate::checked::ScrollSnap::None, |s| s.snap),
            focusable,
            steps,
            scope_chains: vec![scopes],
            under,
            for_keys,
            pruned,
        }
    }

    fn active_candidates_per_screen<'b>(&self, candidates: &'b [Candidate]) -> Vec<&'b Candidate> {
        let mut has_active: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
        for cand in self.meter.each(candidates) {
            if !cand.pruned {
                has_active.insert(cand.screen);
            }
        }
        self.meter
            .each(candidates)
            .filter(|cand| !cand.pruned || !has_active.contains(&cand.screen))
            .collect()
    }

    fn filter_active_compatible_per_screen(
        &self,
        compatible: Vec<(Candidate, Vec<RowKeyLiteral>)>,
    ) -> Vec<(Candidate, Vec<RowKeyLiteral>)> {
        let mut has_active: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
        for (cand, _) in self.meter.each(&compatible) {
            if !cand.pruned {
                has_active.insert(cand.screen);
            }
        }
        self.meter
            .each(compatible)
            .filter(|(cand, _)| !cand.pruned || !has_active.contains(&cand.screen))
            .collect()
    }

    /// Resolves the filled-slot set for the target element at the end of a
    /// `leads` root-use chain (`used` followed by `inner_hops` leading `Use`s).
    fn lead_filled_slots(
        &self,
        used: &crate::checked::UseDecl,
        caller_filled: &std::collections::BTreeSet<Option<String>>,
        inner_hops: usize,
    ) -> std::collections::BTreeSet<Option<String>> {
        let mut cur_comp = used.component.0;
        let mut cur_filled = self.filled_slots_for_use(used, caller_filled);
        for _ in self.meter.each(0..inner_hops) {
            let Some(ViewNode::Use(inner)) = self.components.get(cur_comp).and_then(|c| c.view.first()) else {
                break;
            };
            cur_filled = self.filled_slots_for_use(inner, &cur_filled);
            cur_comp = inner.component.0;
        }
        cur_filled
    }

    fn test_nodes_survive_filled(
        &self,
        nodes: &[ViewNode],
        filled_slots: &std::collections::BTreeSet<Option<String>>,
        depth: usize,
    ) -> bool {
        if depth > 16 || self.meter.out() {
            return true;
        }
        let lookup = |slot: &Option<String>| Some(filled_slots.contains(slot));
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Children { slot, fallback, .. } => {
                    let key = slot.as_ref().map(|n| n.text.clone());
                    if filled_slots.contains(&key)
                        || self.test_nodes_survive_filled(fallback, filled_slots, depth.saturating_add(1))
                    {
                        return true;
                    }
                }
                ViewNode::If { condition, then, otherwise, .. } => {
                    let alive = match crate::checked::eval_slot_bool(condition, &lookup, Some(self.meter), depth.saturating_add(1)) {
                        Some(true) => self.test_nodes_survive_filled(core::slice::from_ref(then.as_ref()), filled_slots, depth.saturating_add(1)),
                        Some(false) => otherwise
                            .as_deref()
                            .is_some_and(|o| self.test_nodes_survive_filled(core::slice::from_ref(o), filled_slots, depth.saturating_add(1))),
                        None => {
                            self.test_nodes_survive_filled(core::slice::from_ref(then.as_ref()), filled_slots, depth.saturating_add(1))
                                || otherwise
                                    .as_deref()
                                    .is_some_and(|o| self.test_nodes_survive_filled(core::slice::from_ref(o), filled_slots, depth.saturating_add(1)))
                        }
                    };
                    if alive {
                        return true;
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let reachable = crate::checked::reachable_slot_arms(arm, cases.len(), &lookup, Some(self.meter), depth.saturating_add(1));
                    let alive = self
                        .meter
                        .each(cases.iter().enumerate())
                        .any(|(i, c)| reachable.contains(i) && self.test_nodes_survive_filled(core::slice::from_ref(&c.shows), filled_slots, depth.saturating_add(1)));
                    if alive {
                        return true;
                    }
                }
                ViewNode::Element(_) | ViewNode::Use(_) | ViewNode::For(_) => return true,
            }
        }
        false
    }

    fn filled_slots_for_use(
        &self,
        used: &crate::checked::UseDecl,
        caller_filled: &std::collections::BTreeSet<Option<String>>,
    ) -> std::collections::BTreeSet<Option<String>> {
        let mut out = std::collections::BTreeSet::new();
        if !used.children.is_empty() && self.test_nodes_survive_filled(&used.children, caller_filled, 0) {
            out.insert(None);
        }
        for sf in self.meter.each(&used.named_slots) {
            if !sf.nodes.is_empty() && self.test_nodes_survive_filled(&sf.nodes, caller_filled, 0) {
                out.insert(Some(sf.name.text.clone()));
            }
        }
        out
    }

    /// Inserts `cand` into `out` in O(1) via `cand_index`, merging `scope_chains`
    /// when the exact same physical element placement is reached through another
    /// scope chain (e.g. a component use `Card id="buy"` whose root is `button id="buy"`).
    fn record_candidate(
        &self,
        out: &mut Vec<Candidate>,
        cand_index: &mut HashMap<CandidateKey, usize>,
        cand: Candidate,
    ) {
        let key: CandidateKey = (cand.screen, cand.view, cand.element, cand.steps.clone());
        if let Some(&existing_idx) = cand_index.get(&key) {
            let existing = &mut out[existing_idx];
            existing.pruned &= cand.pruned;
            for chain in self.meter.each(cand.scope_chains) {
                if !self.meter.each(&existing.scope_chains).any(|c| c == &chain) {
                    self.meter.charge(chain.len().saturating_add(1));
                    existing.scope_chains.push(chain);
                }
            }
        } else {
            let idx = out.len();
            cand_index.insert(key, idx);
            out.push(cand);
        }
    }

    fn component_may_contain_id(&self, comp: usize, id: &str) -> bool {
        self.test_id_index.as_ref().is_none_or(|index| index.may_contain(comp, id))
    }

    /// Ensures every component reachable from `presented` has been scanned once
    /// into `self.test_id_index` and that reverse-BFS reachability for `id` is
    /// cached in `query_cache`.
    fn prepare_test_id_query(&mut self, presented: &[usize], id: &str) {
        let count = self.components.len();
        let mut index = self.test_id_index.take().unwrap_or_else(|| ComponentIdIndex {
            scanned: self.meter.each(0..count).map(|_| false).collect(),
            intern: HashMap::new(),
            owners: Vec::new(),
            parents: self.meter.each(0..count).map(|_| Vec::new()).collect(),
            reachable_incomplete: self.meter.each(0..count).map(|_| false).collect(),
            query_cache: HashMap::new(),
        });

        // Discover and scan any not-yet-scanned component reachable from `presented`.
        let mut work: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
        for &comp in self.meter.each(presented) {
            if comp < index.scanned.len() && !index.scanned[comp] {
                index.scanned[comp] = true;
                work.push_back(comp);
            }
        }
        let mut newly_scanned = false;
        let mut inc_queue: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
        while let Some(comp_idx) = work.pop_front() {
            if !self.meter.charge(1) {
                break;
            }
            newly_scanned = true;
            let Some(info) = self.components.get(comp_idx) else { continue };
            if self.incomplete_component(comp_idx) {
                index.reachable_incomplete[comp_idx] = true;
                inc_queue.push_back(comp_idx);
            }
            let mut own = std::collections::BTreeSet::new();
            if let Some(view_syntax) = info.view_syntax {
                self.ids_in(view_syntax, &mut |name, _| {
                    own.insert(self.intern_test_id(&mut index.intern, &mut index.owners, name));
                });
            }
            for tag in self.meter.each(&info.host_tags) {
                if let Some(tag_id) = &tag.id {
                    own.insert(self.intern_test_id(&mut index.intern, &mut index.owners, &tag_id.text));
                }
            }
            let mut seen_children = std::collections::BTreeSet::new();
            let mut direct_children = Vec::new();
            self.scan_component_ids_and_children(
                &info.view,
                &mut index.intern,
                &mut index.owners,
                &mut own,
                &mut seen_children,
                &mut direct_children,
            );
            for sym in self.meter.each(own) {
                if let Some(list) = index.owners.get_mut(sym as usize) {
                    list.push(comp_idx);
                }
            }
            for child in self.meter.each(direct_children) {
                if let Some(p) = index.parents.get_mut(child) {
                    p.push(comp_idx);
                }
                if child < index.scanned.len() && !index.scanned[child] {
                    index.scanned[child] = true;
                    work.push_back(child);
                }
            }
        }

        if newly_scanned {
            index.query_cache = HashMap::new();
            // Propagate the 1-bit `reachable_incomplete` flag upward once (O(V + E)).
            while let Some(c) = inc_queue.pop_front() {
                if !self.meter.charge(1) {
                    break;
                }
                for parent in self.meter.each(index.parents[c].iter().copied()) {
                    if !index.reachable_incomplete[parent] {
                        index.reachable_incomplete[parent] = true;
                        inc_queue.push_back(parent);
                    }
                }
            }
        }

        // Resolve and cache reverse-BFS reachability for this queried `id` alone.
        if let Some(&sym) = index.intern.get(id)
            && !index.query_cache.contains_key(&sym)
        {
            let mut reachable = std::collections::HashSet::new();
            let mut bfs: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
            if let Some(owner_list) = index.owners.get(sym as usize) {
                for &owner in self.meter.each(owner_list) {
                    if reachable.insert(owner) {
                        bfs.push_back(owner);
                    }
                }
            }
            while let Some(c) = bfs.pop_front() {
                if !self.meter.charge(1) {
                    break;
                }
                for parent in self.meter.each(index.parents[c].iter().copied()) {
                    if reachable.insert(parent) {
                        bfs.push_back(parent);
                    }
                }
            }
            index.query_cache.insert(sym, reachable);
        }

        self.test_id_index = Some(index);
    }

    fn intern_test_id(&self, intern: &mut HashMap<String, u32>, owners: &mut Vec<Vec<usize>>, name: &str) -> u32 {
        if let Some(&sym) = intern.get(name) {
            return sym;
        }
        let next = u32::try_from(owners.len()).unwrap_or(u32::MAX);
        self.meter.charge(name.len().saturating_add(1));
        intern.insert(name.to_owned(), next);
        owners.push(Vec::new());
        next
    }

    fn scan_component_ids_and_children(
        &self,
        nodes: &[ViewNode],
        intern: &mut HashMap<String, u32>,
        owners: &mut Vec<Vec<usize>>,
        own: &mut std::collections::BTreeSet<u32>,
        seen_children: &mut std::collections::BTreeSet<usize>,
        direct_children: &mut Vec<usize>,
    ) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(el) => {
                    if let Some(named) = &el.id {
                        own.insert(self.intern_test_id(intern, owners, &named.text));
                    }
                    self.scan_component_ids_and_children(&el.children, intern, owners, own, seen_children, direct_children);
                }
                ViewNode::Use(used) => {
                    if let Some(named) = &used.id {
                        own.insert(self.intern_test_id(intern, owners, &named.text));
                    }
                    if seen_children.insert(used.component.0) {
                        direct_children.push(used.component.0);
                    }
                    self.scan_component_ids_and_children(&used.children, intern, owners, own, seen_children, direct_children);
                    for sf in self.meter.each(&used.named_slots) {
                        self.scan_component_ids_and_children(&sf.nodes, intern, owners, own, seen_children, direct_children);
                    }
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.scan_component_ids_and_children(&row.body, intern, owners, own, seen_children, direct_children);
                    } else {
                        if let Some(named) = &row.row.id {
                            own.insert(self.intern_test_id(intern, owners, &named.text));
                        }
                        if seen_children.insert(row.row.component.0) {
                            direct_children.push(row.row.component.0);
                        }
                        self.scan_component_ids_and_children(&row.row.children, intern, owners, own, seen_children, direct_children);
                        for sf in self.meter.each(&row.row.named_slots) {
                            self.scan_component_ids_and_children(&sf.nodes, intern, owners, own, seen_children, direct_children);
                        }
                    }
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.scan_component_ids_and_children(core::slice::from_ref(then.as_ref()), intern, owners, own, seen_children, direct_children);
                    if let Some(otherwise) = otherwise {
                        self.scan_component_ids_and_children(core::slice::from_ref(otherwise.as_ref()), intern, owners, own, seen_children, direct_children);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.scan_component_ids_and_children(core::slice::from_ref(&case.shows), intern, owners, own, seen_children, direct_children);
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    self.scan_component_ids_and_children(fallback, intern, owners, own, seen_children, direct_children);
                }
            }
        }
    }

    fn charge_row_key(&self, key: &RowKeyLiteral) {
        if let RowKeyLiteral::Text(s) = key {
            self.meter.charge(s.len().saturating_add(1));
        } else {
            self.meter.charge(1);
        }
    }

    fn charge_row_keys(&self, keys: &[RowKeyLiteral]) {
        for key in self.meter.each(keys) {
            self.charge_row_key(key);
        }
    }

    /// Distinct `children` placement paths inside receiver component `comp`
    /// (recursively across forwarding `Use` and `For` nodes), preserving each
    /// enclosing `for` loop's span & key type and every enclosing `id`-bearing
    /// component use's span & scope name. Returns one empty placement when
    /// `comp` declares `slot` without rendering `children`.
    fn receiver_slot_placements(
        &self,
        comp: usize,
        target_slot: Option<&str>,
        filled_slots: &std::collections::BTreeSet<Option<String>>,
    ) -> (Vec<ReceiverSlotPlacement>, bool) {
        let mut out: Vec<ReceiverSlotPlacement> = Vec::new();
        let mut seen: std::collections::HashSet<(Vec<(FileId, Span)>, Vec<(FileId, Span)>, Vec<String>)> = std::collections::HashSet::new();
        let mut cur_for_loops: Vec<((FileId, Span), Ty)> = Vec::new();
        let mut cur_uses: Vec<(FileId, Span)> = Vec::new();
        let mut cur_scopes: Vec<String> = Vec::new();
        let mut visited: Vec<usize> = Vec::new();
        self.collect_receiver_slot_placements(
            comp,
            target_slot,
            filled_slots,
            &mut cur_for_loops,
            &mut cur_uses,
            &mut cur_scopes,
            &mut visited,
            &mut seen,
            &mut out,
        );
        let placed = !out.is_empty();
        if !placed {
            out.push(ReceiverSlotPlacement {
                for_loops: Vec::new(),
                pinned_uses: Vec::new(),
                scopes: Vec::new(),
            });
        }
        (out, placed)
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_receiver_slot_placements(
        &self,
        comp: usize,
        target_slot: Option<&str>,
        filled_slots: &std::collections::BTreeSet<Option<String>>,
        cur_for_loops: &mut Vec<((FileId, Span), Ty)>,
        cur_uses: &mut Vec<(FileId, Span)>,
        cur_scopes: &mut Vec<String>,
        visited: &mut Vec<usize>,
        seen: &mut std::collections::HashSet<(Vec<(FileId, Span)>, Vec<(FileId, Span)>, Vec<String>)>,
        out: &mut Vec<ReceiverSlotPlacement>,
    ) {
        self.meter.charge(visited.len().saturating_add(1));
        if self.meter.out() || visited.contains(&comp) || visited.len() >= crate::limits::MAX_LEVELS {
            return;
        }
        let Some(info) = self.components.get(comp) else { return };
        let file = FileId(info.file);
        visited.push(comp);
        self.scan_receiver_slot_placements(file, target_slot, filled_slots, &info.view, cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
        visited.pop();
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_receiver_slot_placements(
        &self,
        file: FileId,
        target_slot: Option<&str>,
        filled_slots: &std::collections::BTreeSet<Option<String>>,
        nodes: &[ViewNode],
        cur_for_loops: &mut Vec<((FileId, Span), Ty)>,
        cur_uses: &mut Vec<(FileId, Span)>,
        cur_scopes: &mut Vec<String>,
        visited: &mut Vec<usize>,
        seen: &mut std::collections::HashSet<(Vec<(FileId, Span)>, Vec<(FileId, Span)>, Vec<String>)>,
        out: &mut Vec<ReceiverSlotPlacement>,
    ) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Children { slot, fallback, .. } => {
                    let key = slot.as_ref().map(|n| n.text.clone());
                    if key.as_deref() == target_slot {
                        let for_spans: Vec<(FileId, Span)> = self.meter.each(cur_for_loops.iter()).map(|(site, _)| *site).collect();
                        let scope_bytes: usize = self.meter.each(cur_scopes.iter()).map(String::len).sum();
                        self.meter.charge(for_spans.len().saturating_add(cur_uses.len()).saturating_add(scope_bytes).saturating_add(1));
                        let dedup_key = (for_spans, cur_uses.clone(), cur_scopes.clone());
                        if seen.insert(dedup_key) {
                            out.push(ReceiverSlotPlacement {
                                for_loops: cur_for_loops.clone(),
                                pinned_uses: cur_uses.clone(),
                                scopes: cur_scopes.clone(),
                            });
                        }
                    } else if !filled_slots.contains(&key) && !fallback.is_empty() {
                        self.scan_receiver_slot_placements(file, target_slot, filled_slots, fallback, cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                    }
                }
                ViewNode::Element(el) => {
                    self.scan_receiver_slot_placements(file, target_slot, filled_slots, &el.children, cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                }
                ViewNode::If { condition, then, otherwise, .. } => {
                    let lookup = |slot: &Option<String>| Some(filled_slots.contains(slot));
                    match crate::checked::eval_slot_bool(condition, &lookup, Some(self.meter), 0) {
                        Some(true) => {
                            self.scan_receiver_slot_placements(file, target_slot, filled_slots, core::slice::from_ref(then.as_ref()), cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                        }
                        Some(false) => {
                            if let Some(otherwise) = otherwise {
                                self.scan_receiver_slot_placements(file, target_slot, filled_slots, core::slice::from_ref(otherwise.as_ref()), cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                            }
                        }
                        None => {
                            self.scan_receiver_slot_placements(file, target_slot, filled_slots, core::slice::from_ref(then.as_ref()), cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                            if let Some(otherwise) = otherwise {
                                self.scan_receiver_slot_placements(file, target_slot, filled_slots, core::slice::from_ref(otherwise.as_ref()), cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                            }
                        }
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let lookup = |slot: &Option<String>| Some(filled_slots.contains(slot));
                    let reachable = crate::checked::reachable_slot_arms(arm, cases.len(), &lookup, Some(self.meter), 0);
                    for (idx, case) in self.meter.each(cases.iter().enumerate()) {
                        if reachable.contains(idx) {
                            self.scan_receiver_slot_placements(file, target_slot, filled_slots, core::slice::from_ref(&case.shows), cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                        }
                    }
                }
                ViewNode::Use(used) => {
                    let pushed_id = if let Some(named) = &used.id {
                        self.meter.charge(named.text.len().saturating_add(1));
                        cur_uses.push((file, used.span));
                        cur_scopes.push(named.text.clone());
                        true
                    } else {
                        false
                    };
                    let inner_filled = self.filled_slots_for_use(used, filled_slots);
                    if self.nodes_contain_slot(&used.children, target_slot) {
                        let mut outer_placements = Vec::new();
                        let mut outer_seen = std::collections::HashSet::new();
                        let mut outer_fors = Vec::new();
                        let mut outer_uses = Vec::new();
                        let mut outer_scopes = Vec::new();
                        self.collect_receiver_slot_placements(
                            used.component.0,
                            None,
                            &inner_filled,
                            &mut outer_fors,
                            &mut outer_uses,
                            &mut outer_scopes,
                            visited,
                            &mut outer_seen,
                            &mut outer_placements,
                        );
                        for outer in self.meter.each(outer_placements) {
                            let saved_fors = cur_for_loops.len();
                            let saved_uses = cur_uses.len();
                            let saved_scopes = cur_scopes.len();
                            self.meter.charge(outer.for_loops.len().saturating_add(outer.pinned_uses.len()).saturating_add(outer.scopes.len()).saturating_add(1));
                            cur_for_loops.extend(outer.for_loops);
                            cur_uses.extend(outer.pinned_uses); // unmetered: charged above
                            cur_scopes.extend(outer.scopes); // unmetered: charged above
                            self.scan_receiver_slot_placements(file, target_slot, filled_slots, &used.children, cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                            cur_for_loops.truncate(saved_fors);
                            cur_uses.truncate(saved_uses);
                            cur_scopes.truncate(saved_scopes);
                        }
                    }
                    for slot_fill in self.meter.each(&used.named_slots) {
                        if self.nodes_contain_slot(&slot_fill.nodes, target_slot) {
                            let mut outer_placements = Vec::new();
                            let mut outer_seen = std::collections::HashSet::new();
                            let mut outer_fors = Vec::new();
                            let mut outer_uses = Vec::new();
                            let mut outer_scopes = Vec::new();
                            self.collect_receiver_slot_placements(
                                used.component.0,
                                Some(slot_fill.name.text.as_str()),
                                &inner_filled,
                                &mut outer_fors,
                                &mut outer_uses,
                                &mut outer_scopes,
                                visited,
                                &mut outer_seen,
                                &mut outer_placements,
                            );
                            for outer in self.meter.each(outer_placements) {
                                let saved_fors = cur_for_loops.len();
                                let saved_uses = cur_uses.len();
                                let saved_scopes = cur_scopes.len();
                                self.meter.charge(outer.for_loops.len().saturating_add(outer.pinned_uses.len()).saturating_add(outer.scopes.len()).saturating_add(1));
                                cur_for_loops.extend(outer.for_loops);
                                cur_uses.extend(outer.pinned_uses); // unmetered: charged above
                                cur_scopes.extend(outer.scopes); // unmetered: charged above
                                self.scan_receiver_slot_placements(file, target_slot, filled_slots, &slot_fill.nodes, cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                                cur_for_loops.truncate(saved_fors);
                                cur_uses.truncate(saved_uses);
                                cur_scopes.truncate(saved_scopes);
                            }
                        }
                    }
                    if pushed_id {
                        cur_uses.pop();
                        cur_scopes.pop();
                    }
                }
                ViewNode::For(row) => {
                    cur_for_loops.push(((file, row.span), row.key.ty.clone()));
                    if row.inline {
                        self.scan_receiver_slot_placements(file, target_slot, filled_slots, &row.body, cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                    } else {
                        let pushed_scope = if let Some(named) = &row.row.id {
                            self.meter.charge(named.text.len().saturating_add(1));
                            cur_scopes.push(named.text.clone());
                            true
                        } else {
                            false
                        };
                        let inner_filled = self.filled_slots_for_use(&row.row, filled_slots);
                        if self.nodes_contain_slot(&row.row.children, target_slot) {
                            let mut outer_placements = Vec::new();
                            let mut outer_seen = std::collections::HashSet::new();
                            let mut outer_fors = Vec::new();
                            let mut outer_uses = Vec::new();
                            let mut outer_scopes = Vec::new();
                            self.collect_receiver_slot_placements(
                                row.row.component.0,
                                None,
                                &inner_filled,
                                &mut outer_fors,
                                &mut outer_uses,
                                &mut outer_scopes,
                                visited,
                                &mut outer_seen,
                                &mut outer_placements,
                            );
                            for outer in self.meter.each(outer_placements) {
                                let saved_fors = cur_for_loops.len();
                                let saved_uses = cur_uses.len();
                                let saved_scopes = cur_scopes.len();
                                self.meter.charge(outer.for_loops.len().saturating_add(outer.pinned_uses.len()).saturating_add(outer.scopes.len()).saturating_add(1));
                                cur_for_loops.extend(outer.for_loops);
                                cur_uses.extend(outer.pinned_uses); // unmetered: charged above
                                cur_scopes.extend(outer.scopes); // unmetered: charged above
                                self.scan_receiver_slot_placements(file, target_slot, filled_slots, &row.row.children, cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                                cur_for_loops.truncate(saved_fors);
                                cur_uses.truncate(saved_uses);
                                cur_scopes.truncate(saved_scopes);
                            }
                        }
                        for slot_fill in self.meter.each(&row.row.named_slots) {
                            if self.nodes_contain_slot(&slot_fill.nodes, target_slot) {
                                let mut outer_placements = Vec::new();
                                let mut outer_seen = std::collections::HashSet::new();
                                let mut outer_fors = Vec::new();
                                let mut outer_uses = Vec::new();
                                let mut outer_scopes = Vec::new();
                                self.collect_receiver_slot_placements(
                                    row.row.component.0,
                                    Some(slot_fill.name.text.as_str()),
                                    &inner_filled,
                                    &mut outer_fors,
                                    &mut outer_uses,
                                    &mut outer_scopes,
                                    visited,
                                    &mut outer_seen,
                                    &mut outer_placements,
                                );
                                for outer in self.meter.each(outer_placements) {
                                    let saved_fors = cur_for_loops.len();
                                    let saved_uses = cur_uses.len();
                                    let saved_scopes = cur_scopes.len();
                                    self.meter.charge(outer.for_loops.len().saturating_add(outer.pinned_uses.len()).saturating_add(outer.scopes.len()).saturating_add(1));
                                    cur_for_loops.extend(outer.for_loops);
                                    cur_uses.extend(outer.pinned_uses); // unmetered: charged above
                                    cur_scopes.extend(outer.scopes); // unmetered: charged above
                                    self.scan_receiver_slot_placements(file, target_slot, filled_slots, &slot_fill.nodes, cur_for_loops, cur_uses, cur_scopes, visited, seen, out);
                                    cur_for_loops.truncate(saved_fors);
                                    cur_uses.truncate(saved_uses);
                                    cur_scopes.truncate(saved_scopes);
                                }
                            }
                        }
                        if pushed_scope {
                            cur_scopes.pop();
                        }
                    }
                    cur_for_loops.pop();
                }
            }
        }
    }

    fn nodes_contain_slot(&self, nodes: &[ViewNode], target_slot: Option<&str>) -> bool {
        for node in self.meter.each(nodes) {
            let found = match node {
                ViewNode::Children { slot, fallback, .. } => {
                    slot.as_ref().map(|n| n.text.as_str()) == target_slot
                        || self.nodes_contain_slot(fallback, target_slot)
                }
                ViewNode::Element(el) => self.nodes_contain_slot(&el.children, target_slot),
                ViewNode::If { then, otherwise, .. } => {
                    self.nodes_contain_slot(core::slice::from_ref(then.as_ref()), target_slot)
                        || otherwise.as_ref().is_some_and(|o| self.nodes_contain_slot(core::slice::from_ref(o.as_ref()), target_slot))
                }
                ViewNode::Match { cases, .. } => {
                    self.meter.each(cases).any(|case| self.nodes_contain_slot(core::slice::from_ref(&case.shows), target_slot))
                }
                ViewNode::Use(used) => {
                    self.nodes_contain_slot(&used.children, target_slot)
                        || self.meter.each(&used.named_slots).any(|s| self.nodes_contain_slot(&s.nodes, target_slot))
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.nodes_contain_slot(&row.body, target_slot)
                    } else {
                        self.nodes_contain_slot(&row.row.children, target_slot)
                            || self.meter.each(&row.row.named_slots).any(|s| self.nodes_contain_slot(&s.nodes, target_slot))
                    }
                }
            };
            if found {
                return true;
            }
        }
        false
    }

    /// Recursively collects every candidate matching `id` across `nodes`,
    /// descending into `ViewNode::Use` (target lead element, slot children,
    /// and used component's `view`), `ViewNode::For` (both `!inline` component
    /// rows and `inline` bodies), `ViewNode::If`, and `ViewNode::Match`.
    #[allow(clippy::too_many_arguments)]
    fn collect_candidates(
        &self,
        screen: usize,
        comp: usize,
        nodes: &[ViewNode],
        id: &str,
        filled_slots: &std::collections::BTreeSet<Option<String>>,
        pruned: bool,
        active_comps: &mut Vec<usize>,
        steps: &mut Vec<RawStep>,
        scopes: &mut Vec<String>,
        under: &mut Vec<(usize, usize, Under)>,
        for_keys: &mut Vec<Ty>,
        out: &mut Vec<Candidate>,
        cand_index: &mut HashMap<CandidateKey, usize>,
        refused_in_part: &mut bool,
        left_out: &mut bool,
        tag_hit: &mut Option<String>,
        visited_ids: &mut std::collections::HashSet<usize>,
    ) {
        for node in self.meter.each(nodes) {
            self.collect_candidate_node(
                screen,
                comp,
                node,
                id,
                filled_slots,
                pruned,
                active_comps,
                steps,
                scopes,
                under,
                for_keys,
                out,
                cand_index,
                refused_in_part,
                left_out,
                tag_hit,
                visited_ids,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_candidate_node(
        &self,
        screen: usize,
        comp: usize,
        node: &ViewNode,
        id: &str,
        filled_slots: &std::collections::BTreeSet<Option<String>>,
        pruned: bool,
        active_comps: &mut Vec<usize>,
        steps: &mut Vec<RawStep>,
        scopes: &mut Vec<String>,
        under: &mut Vec<(usize, usize, Under)>,
        for_keys: &mut Vec<Ty>,
        out: &mut Vec<Candidate>,
        cand_index: &mut HashMap<CandidateKey, usize>,
        refused_in_part: &mut bool,
        left_out: &mut bool,
        tag_hit: &mut Option<String>,
        visited_ids: &mut std::collections::HashSet<usize>,
    ) {
        match node {
            ViewNode::Element(element) => {
                if element.id.as_ref().is_some_and(|named| named.text == id) {
                    self.meter.charge(steps.len().saturating_add(under.len()).saturating_add(scopes.len()).saturating_add(1));
                    let cand = self.make_candidate(
                        screen,
                        comp,
                        element,
                        filled_slots,
                        pruned,
                        steps.clone(),
                        scopes.clone(),
                        under.clone(),
                        for_keys.clone(),
                    );
                    self.record_candidate(out, cand_index, cand);
                }
                self.collect_candidates(
                    screen,
                    comp,
                    &element.children,
                    id,
                    filled_slots,
                    pruned,
                    active_comps,
                    steps,
                    scopes,
                    under,
                    for_keys,
                    out,
                    cand_index,
                    refused_in_part,
                    left_out,
                    tag_hit,
                    visited_ids,
                );
            }
            ViewNode::Use(used) => {
                let child_filled = self.filled_slots_for_use(used, filled_slots);
                if used.id.as_ref().is_some_and(|named| named.text == id) {
                    let part_refused = core::cell::Cell::new(false);
                    let lead = crate::checked::leads(
                        self.meter,
                        |at| {
                            if self.incomplete_component(at) {
                                part_refused.set(true);
                            }
                            self.components.get(at).map(|info| info.view.as_slice())
                        },
                        used,
                    );
                    if part_refused.get() {
                        *refused_in_part = true;
                    } else {
                        match lead {
                            Leads::Element(element, view, lead_uses) => {
                                let inner_hops = lead_uses.len().saturating_sub(1);
                                let mut cand_steps = steps.clone();
                                for span in self.meter.each(lead_uses) {
                                    cand_steps.push(RawStep::UseComponent { span });
                                }
                                self.meter.charge(cand_steps.len().saturating_add(under.len()).saturating_add(scopes.len()).saturating_add(1));
                                let lead_filled = self.lead_filled_slots(used, filled_slots, inner_hops);
                                let cand = self.make_candidate(
                                    screen,
                                    view,
                                    element,
                                    &lead_filled,
                                    pruned,
                                    cand_steps,
                                    scopes.clone(),
                                    under.clone(),
                                    for_keys.clone(),
                                );
                                self.record_candidate(out, cand_index, cand);
                            }
                            Leads::NoElement | Leads::Cycle | Leads::Spent => {
                                *refused_in_part = true;
                            }
                        }
                    }
                }
                let pushed_scope = if let Some(named) = &used.id {
                    scopes.push(named.text.clone());
                    true
                } else {
                    false
                };
                if !used.children.is_empty() {
                    let (placements, placed) = self.receiver_slot_placements(used.component.0, None, &child_filled);
                    for placement in self.meter.each(placements) {
                        let saved_keys = for_keys.len();
                        let saved_scopes = scopes.len();
                        let mut receiver_for_spans = Vec::new();
                        for (for_span, key_ty) in self.meter.each(placement.for_loops) {
                            receiver_for_spans.push(for_span);
                            for_keys.push(key_ty);
                        }
                        self.meter.charge(placement.scopes.len());
                        scopes.extend(placement.scopes);
                        steps.push(RawStep::UseSlot {
                            span: used.span,
                            slot: None,
                            receiver_for_spans,
                            receiver_use_spans: placement.pinned_uses,
                        });
                        self.collect_candidates(
                            screen,
                            comp,
                            &used.children,
                            id,
                            filled_slots,
                            pruned || !placed,
                            active_comps,
                            steps,
                            scopes,
                            under,
                            for_keys,
                            out,
                            cand_index,
                            refused_in_part,
                            left_out,
                            tag_hit,
                            visited_ids,
                        );
                        steps.pop();
                        scopes.truncate(saved_scopes);
                        for_keys.truncate(saved_keys);
                    }
                }
                for slot_fill in self.meter.each(&used.named_slots) {
                    if slot_fill.nodes.is_empty() {
                        continue;
                    }
                    let (placements, placed) = self.receiver_slot_placements(used.component.0, Some(slot_fill.name.text.as_str()), &child_filled);
                    for placement in self.meter.each(placements) {
                        let saved_keys = for_keys.len();
                        let saved_scopes = scopes.len();
                        let mut receiver_for_spans = Vec::new();
                        for (for_span, key_ty) in self.meter.each(placement.for_loops) {
                            receiver_for_spans.push(for_span);
                            for_keys.push(key_ty);
                        }
                        self.meter.charge(placement.scopes.len());
                        scopes.extend(placement.scopes);
                        steps.push(RawStep::UseSlot {
                            span: used.span,
                            slot: Some(slot_fill.name.text.clone()),
                            receiver_for_spans,
                            receiver_use_spans: placement.pinned_uses,
                        });
                        self.collect_candidates(
                            screen,
                            comp,
                            &slot_fill.nodes,
                            id,
                            filled_slots,
                            pruned || !placed,
                            active_comps,
                            steps,
                            scopes,
                            under,
                            for_keys,
                            out,
                            cand_index,
                            refused_in_part,
                            left_out,
                            tag_hit,
                            visited_ids,
                        );
                        steps.pop();
                        scopes.truncate(saved_scopes);
                        for_keys.truncate(saved_keys);
                    }
                }
                let target_comp = used.component.0;
                if !active_comps.contains(&target_comp)
                    && active_comps.len() < crate::limits::MAX_LEVELS
                    && self.component_may_contain_id(target_comp, id)
                    && let Some(child_info) = self.components.get(target_comp)
                {
                    if self.incomplete_component(target_comp) {
                        *refused_in_part = true;
                    }
                    self.note_component_ids(target_comp, id, visited_ids, tag_hit, left_out);
                    active_comps.push(target_comp);
                    steps.push(RawStep::UseComponent { span: used.span });
                    self.collect_candidates(
                        screen,
                        target_comp,
                        &child_info.view,
                        id,
                        &child_filled,
                        pruned,
                        active_comps,
                        steps,
                        scopes,
                        under,
                        for_keys,
                        out,
                        cand_index,
                        refused_in_part,
                        left_out,
                        tag_hit,
                        visited_ids,
                    );
                    steps.pop();
                    active_comps.pop();
                }
                if pushed_scope {
                    scopes.pop();
                }
            }
            ViewNode::For(row) => {
                for_keys.push(row.key.ty.clone());
                if row.inline {
                    steps.push(RawStep::ForRow {
                        span: row.span,
                        into_slot: false,
                        slot: None,
                        receiver_for_spans: Vec::new(),
                        receiver_use_spans: Vec::new(),
                    });
                    self.collect_candidates(
                        screen,
                        comp,
                        &row.body,
                        id,
                        filled_slots,
                        pruned,
                        active_comps,
                        steps,
                        scopes,
                        under,
                        for_keys,
                        out,
                        cand_index,
                        refused_in_part,
                        left_out,
                        tag_hit,
                        visited_ids,
                    );
                    steps.pop();
                } else {
                    let row_filled = self.filled_slots_for_use(&row.row, filled_slots);
                    if row.row.id.as_ref().is_some_and(|named| named.text == id) {
                        let part_refused = core::cell::Cell::new(false);
                        let lead = crate::checked::leads(
                            self.meter,
                            |at| {
                                if self.incomplete_component(at) {
                                    part_refused.set(true);
                                }
                                self.components.get(at).map(|info| info.view.as_slice())
                            },
                            &row.row,
                        );
                        if part_refused.get() {
                            *refused_in_part = true;
                        } else {
                            match lead {
                                Leads::Element(element, view, lead_uses) => {
                                    let inner_hops = lead_uses.len().saturating_sub(1);
                                    let mut cand_steps = steps.clone();
                                    // First step enters the `for` region by row key, followed
                                    // by any inner component wrapper uses from `leads`.
                                    cand_steps.push(RawStep::ForRow {
                                        span: row.span,
                                        into_slot: false,
                                        slot: None,
                                        receiver_for_spans: Vec::new(),
                                        receiver_use_spans: Vec::new(),
                                    });
                                    for span in self.meter.each(lead_uses.into_iter().skip(1)) {
                                        cand_steps.push(RawStep::UseComponent { span });
                                    }
                                    self.meter.charge(cand_steps.len().saturating_add(under.len()).saturating_add(scopes.len()).saturating_add(1));
                                    let lead_filled = self.lead_filled_slots(&row.row, filled_slots, inner_hops);
                                    let cand = self.make_candidate(
                                        screen,
                                        view,
                                        element,
                                        &lead_filled,
                                        pruned,
                                        cand_steps,
                                        scopes.clone(),
                                        under.clone(),
                                        for_keys.clone(),
                                    );
                                    self.record_candidate(out, cand_index, cand);
                                }
                                Leads::NoElement | Leads::Cycle | Leads::Spent => {
                                    *refused_in_part = true;
                                }
                            }
                        }
                    }
                    let pushed_scope = if let Some(named) = &row.row.id {
                        scopes.push(named.text.clone());
                        true
                    } else {
                        false
                    };
                    if !row.row.children.is_empty() {
                        let (placements, placed) = self.receiver_slot_placements(row.row.component.0, None, &row_filled);
                        for placement in self.meter.each(placements) {
                            let saved_keys = for_keys.len();
                            let saved_scopes = scopes.len();
                            let mut receiver_for_spans = Vec::new();
                            for (for_span, key_ty) in self.meter.each(placement.for_loops) {
                                receiver_for_spans.push(for_span);
                                for_keys.push(key_ty);
                            }
                            self.meter.charge(placement.scopes.len());
                            scopes.extend(placement.scopes);
                            steps.push(RawStep::ForRow {
                                span: row.span,
                                into_slot: true,
                                slot: None,
                                receiver_for_spans,
                                receiver_use_spans: placement.pinned_uses,
                            });
                            self.collect_candidates(
                                screen,
                                comp,
                                &row.row.children,
                                id,
                                filled_slots,
                                pruned || !placed,
                                active_comps,
                                steps,
                                scopes,
                                under,
                                for_keys,
                                out,
                                cand_index,
                                refused_in_part,
                                left_out,
                                tag_hit,
                                visited_ids,
                            );
                            steps.pop();
                            scopes.truncate(saved_scopes);
                            for_keys.truncate(saved_keys);
                        }
                    }
                    for slot_fill in self.meter.each(&row.row.named_slots) {
                        if slot_fill.nodes.is_empty() {
                            continue;
                        }
                        let (placements, placed) = self.receiver_slot_placements(row.row.component.0, Some(slot_fill.name.text.as_str()), &row_filled);
                        for placement in self.meter.each(placements) {
                            let saved_keys = for_keys.len();
                            let saved_scopes = scopes.len();
                            let mut receiver_for_spans = Vec::new();
                            for (for_span, key_ty) in self.meter.each(placement.for_loops) {
                                receiver_for_spans.push(for_span);
                                for_keys.push(key_ty);
                            }
                            self.meter.charge(placement.scopes.len());
                            scopes.extend(placement.scopes);
                            steps.push(RawStep::ForRow {
                                span: row.span,
                                into_slot: true,
                                slot: Some(slot_fill.name.text.clone()),
                                receiver_for_spans,
                                receiver_use_spans: placement.pinned_uses,
                            });
                            self.collect_candidates(
                                screen,
                                comp,
                                &slot_fill.nodes,
                                id,
                                filled_slots,
                                pruned || !placed,
                                active_comps,
                                steps,
                                scopes,
                                under,
                                for_keys,
                                out,
                                cand_index,
                                refused_in_part,
                                left_out,
                                tag_hit,
                                visited_ids,
                            );
                            steps.pop();
                            scopes.truncate(saved_scopes);
                            for_keys.truncate(saved_keys);
                        }
                    }
                    let row_comp = row.row.component.0;
                    if !active_comps.contains(&row_comp)
                        && active_comps.len() < crate::limits::MAX_LEVELS
                        && self.component_may_contain_id(row_comp, id)
                        && let Some(row_info) = self.components.get(row_comp)
                    {
                        if self.incomplete_component(row_comp) {
                            *refused_in_part = true;
                        }
                        self.note_component_ids(row_comp, id, visited_ids, tag_hit, left_out);
                        active_comps.push(row_comp);
                        steps.push(RawStep::ForRow {
                            span: row.span,
                            into_slot: false,
                            slot: None,
                            receiver_for_spans: Vec::new(),
                            receiver_use_spans: Vec::new(),
                        });
                        self.collect_candidates(
                            screen,
                            row_comp,
                            &row_info.view,
                            id,
                            &row_filled,
                            pruned,
                            active_comps,
                            steps,
                            scopes,
                            under,
                            for_keys,
                            out,
                            cand_index,
                            refused_in_part,
                            left_out,
                            tag_hit,
                            visited_ids,
                        );
                        steps.pop();
                        active_comps.pop();
                    }
                    if pushed_scope {
                        scopes.pop();
                    }
                }
                for_keys.pop();
            }
            ViewNode::Children { slot, fallback, .. } => {
                if !fallback.is_empty() {
                    let key = slot.as_ref().map(|n| n.text.clone());
                    let overridden = filled_slots.contains(&key);
                    self.collect_candidates(
                        screen,
                        comp,
                        fallback,
                        id,
                        filled_slots,
                        pruned || overridden,
                        active_comps,
                        steps,
                        scopes,
                        under,
                        for_keys,
                        out,
                        cand_index,
                        refused_in_part,
                        left_out,
                        tag_hit,
                        visited_ids,
                    );
                }
            }
            ViewNode::If { span, condition, written, then, otherwise, .. } => {
                let lookup = |slot: &Option<String>| Some(filled_slots.contains(slot));
                let const_cond = crate::checked::eval_slot_bool(condition, &lookup, Some(self.meter), 0);
                let depth = steps.len();
                under.push((depth, comp, Under { span: *span, arm: 0, condition: written.clone(), case: None, chain: Vec::new() }));
                self.collect_candidate_node(
                    screen,
                    comp,
                    then,
                    id,
                    filled_slots,
                    pruned || const_cond == Some(false),
                    active_comps,
                    steps,
                    scopes,
                    under,
                    for_keys,
                    out,
                    cand_index,
                    refused_in_part,
                    left_out,
                    tag_hit,
                    visited_ids,
                );
                under.pop();
                if let Some(otherwise) = otherwise {
                    under.push((depth, comp, Under { span: *span, arm: 1, condition: written.clone(), case: None, chain: Vec::new() }));
                    self.collect_candidate_node(
                        screen,
                        comp,
                        otherwise,
                        id,
                        filled_slots,
                        pruned || const_cond == Some(true),
                        active_comps,
                        steps,
                        scopes,
                        under,
                        for_keys,
                        out,
                        cand_index,
                        refused_in_part,
                        left_out,
                        tag_hit,
                        visited_ids,
                    );
                    under.pop();
                }
            }
            ViewNode::Match { span, arm, chosen, cases } => {
                let lookup = |slot: &Option<String>| Some(filled_slots.contains(slot));
                let reachable = crate::checked::reachable_slot_arms(arm, cases.len(), &lookup, Some(self.meter), 0);
                let depth = steps.len();
                for (arm_idx, case) in self.meter.each(cases.iter().enumerate()) {
                    under.push((depth, comp, self.under_case(*span, chosen, cases, arm_idx, case)));
                    self.collect_candidate_node(
                        screen,
                        comp,
                        &case.shows,
                        id,
                        filled_slots,
                        pruned || !reachable.contains(arm_idx),
                        active_comps,
                        steps,
                        scopes,
                        under,
                        for_keys,
                        out,
                        cand_index,
                        refused_in_part,
                        left_out,
                        tag_hit,
                        visited_ids,
                    );
                    under.pop();
                }
            }
        }
    }

    /// The side `case`, at `arm` among `cases`, of the view's `match` or
    /// `if` with `else if` lines written at `span`, as a test names it: a
    /// case of a `match` with the value matched and its pattern, and a
    /// side of such an `if` with its condition, empty for the `else`, and
    /// every condition of the chain with the line it is on.
    fn under_case(&self, span: Span, chosen: &Chosen, cases: &[ShownCase], arm: usize, case: &ShownCase) -> Under {
        let arm = u32::try_from(arm).unwrap_or(u32::MAX);
        match chosen {
            Chosen::Value(written) => Under { span, arm, condition: written.clone(), case: Some(case.written.clone()), chain: Vec::new() },
            Chosen::Conditions { otherwise } => {
                let conditions = cases.len().saturating_sub(usize::from(*otherwise));
                let chain: Vec<(String, u32)> =
                    self.meter.each(cases.iter().take(conditions)).map(|side| (side.written.clone(), side.span.start.line)).collect();
                self.meter.charge(chain.iter().map(|(written, _)| written.len()).sum()); // unmetered: the chain just charged
                Under { span, arm, condition: case.written.clone(), case: None, chain }
            }
        }
    }

    /// Refuses a step that names a tag a library brings in by its `id`
    /// (`test.not_built`): it draws nothing, so no step acts on it.
    fn step_names_tag(&mut self, file: usize, id: &'a syn::Text, tag: &str) {
        let message = format!("`{}` names a `{tag}`, which draws nothing, and a step acts on an element", id.text);
        let fix = Remedy::written(Written::TagStep, format!("Name an element of the view by its `{}`, such as the `{}` the tag moves.", words::ID, words::TEXT));
        self.refuse(file, id.span, ids::TEST_NOT_BUILT, message, fix);
    }

    /// Refuses a step that names each row of a `for` without `key=...`
    /// (`test.not_built`): a step acts on one row, picked by `key=...` in a
    /// `test`, or targets a unique non-row element in a `take`.
    fn step_names_row(&mut self, file: usize, id: &'a syn::Text, is_take: bool) {
        let (message, fix_text) = if is_take {
            (
                format!("`{}` sits inside a `{}` loop, which a `take` step cannot target by row key", id.text, words::FOR),
                format!("Target a unique element outside the `{}` loop, or move this step into a `test` block with `key=<row-key>`.", words::FOR),
            )
        } else {
            (
                format!("`{}` sits inside a `{}` loop, so a test step needs `key=...` to pick one row", id.text, words::FOR),
                format!("Add `key=<row-key>` after `\"{}\"` to target one row of the `{}` loop.", id.text, words::FOR),
            )
        };
        let fix = Remedy::written(Written::RowStep, fix_text);
        self.refuse(file, id.span, ids::TEST_NOT_BUILT, message, fix);
    }

    /// Refuses an `id` no component presented (nor any nested component it uses)
    /// has, naming those spelled near it.
    fn unknown_id(&mut self, file: usize, presented: &[usize], id: &'a syn::Text) {
        // Each `id` of each component presented and every nested component it uses.
        let mut reachable = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for component in self.meter.each(presented.iter().copied()) {
            self.collect_reachable_components(component, &mut seen, &mut reachable);
        }
        let pick = self.pick(&id.text, |visit| {
            for component in self.meter.each(reachable.iter().copied()) {
                if let Some(nodes) = self.components.get(component).and_then(|info| info.view_syntax) {
                    self.ids_in(nodes, visit);
                }
            }
        });
        let said = format!("no component a route of the root presents has an element with `{}=\"{}\"`", words::ID, id.text);
        let message = match pick {
            Pick::Nothing => said,
            Pick::One(name, _) => format!("{said}; `{name}` is spelled near it"),
            Pick::Many(one, two, 2) => format!("{said}; `{one}` and `{two}` are each spelled near it"),
            Pick::Many(one, two, count) => format!("{said}; `{one}`, `{two}` and {} more are each spelled near it", count.saturating_sub(2)),
        };
        let ways = [
            "name an `id` an element of a component the root presents has".to_string(),
            format!("give the element meant `{}=\"{}\"`", words::ID, id.text),
        ];
        let fix = Remedy::one_of(Written::UnknownId, "", &ways, ".");
        self.refuse(file, id.span, ids::TEST_UNKNOWN_ID, message, fix);
    }

    fn collect_reachable_components(&self, comp: usize, seen: &mut std::collections::HashSet<usize>, out: &mut Vec<usize>) {
        if !seen.insert(comp) {
            return;
        }
        out.push(comp);
        let Some(info) = self.components.get(comp) else { return };
        self.collect_child_components(&info.view, seen, out);
    }

    fn collect_child_components(&self, nodes: &[ViewNode], seen: &mut std::collections::HashSet<usize>, out: &mut Vec<usize>) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(el) => self.collect_child_components(&el.children, seen, out),
                ViewNode::Use(used) => {
                    self.collect_child_components(&used.children, seen, out);
                    self.collect_reachable_components(used.component.0, seen, out);
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.collect_child_components(&row.body, seen, out);
                    } else {
                        self.collect_child_components(&row.row.children, seen, out);
                        self.collect_reachable_components(row.row.component.0, seen, out);
                    }
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.collect_child_components(core::slice::from_ref(then.as_ref()), seen, out);
                    if let Some(otherwise) = otherwise {
                        self.collect_child_components(core::slice::from_ref(otherwise.as_ref()), seen, out);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.collect_child_components(core::slice::from_ref(&case.shows), seen, out);
                    }
                }
                ViewNode::Children { .. } => {}
            }
        }
    }

    /// Each `id` written in `nodes` and below, as written, in order.
    pub(super) fn ids_in(&self, nodes: &'a [syn::Node], visit: &mut dyn FnMut(&'a str, What)) {
        for node in self.meter.each(nodes) {
            match node {
                syn::Node::Element(element) => {
                    for attribute in self.meter.each(&element.attributes) {
                        if let (true, syn::ExprKind::Text(text)) = (attribute.name.text == words::ID, &attribute.value.kind) {
                            visit(text.as_str(), What::Word("an `id` of an element"));
                        }
                    }
                    self.ids_in(&element.children, visit);
                }
                syn::Node::If { then, otherwise, .. } | syn::Node::IfCase { then, otherwise, .. } => {
                    self.ids_in(then, visit);
                    if let Some(otherwise) = otherwise {
                        self.ids_in(&otherwise.nodes, visit);
                    }
                }
                syn::Node::For { body, .. } => self.ids_in(body, visit),
                syn::Node::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.ids_in(&case.nodes, visit);
                    }
                }
            }
        }
    }

    /// The `text` lines an element's text is read from: its own content,
    /// when it is a `text` and has one, else each `text` line inside it,
    /// in the order written, with each view `if` between the two. Content
    /// is a `string`, so each such content is a line; an element that
    /// holds no text line has none.
    fn text_lines(&self, element: &ElementDecl, filled_slots: &std::collections::BTreeSet<Option<String>>) -> Vec<TextLine> {
        if let Some(input) = &element.input {
            return vec![text_line(element.span, &input.value, Vec::new(), primer_plan::property::words::VALUE)];
        }
        let shows_words = element.tag.text == words::TEXT;
        if let Some(content) = element.content.as_ref().filter(|_| shows_words) {
            return vec![text_line(element.span, content, Vec::new(), words::CONTENT_KEY)];
        }
        let mut lines = Vec::new();
        if element.paragraph() {
            self.runs_of(element, &[], &mut lines);
            return lines;
        }
        self.lines_inside(&element.children, filled_slots, &mut Vec::new(), &mut lines);
        lines
    }

    /// Each run of `paragraph`, in order, as one line of its paragraph:
    /// their words joined with nothing between them.
    fn runs_of(&self, paragraph: &ElementDecl, under: &[Under], lines: &mut Vec<TextLine>) {
        let at = Some(paragraph.span.start.line);
        for run in self.meter.each(&paragraph.children) {
            let ViewNode::Element(run) = run else { continue };
            if let Some(content) = &run.content {
                self.meter.charge(under.len());
                let mut line = text_line(run.span, content, under.to_vec(), words::CONTENT_KEY);
                line.paragraph = at;
                lines.push(line);
            }
        }
    }

    /// Each `text` line of `nodes` and below, in order, with the view `if`s
    /// between the element read and it (`under`).
    fn lines_inside(
        &self,
        nodes: &[ViewNode],
        filled_slots: &std::collections::BTreeSet<Option<String>>,
        under: &mut Vec<Under>,
        lines: &mut Vec<TextLine>,
    ) {
        for node in self.meter.each(nodes) {
            self.lines_of(node, filled_slots, under, lines);
        }
    }

    /// The lines of one node: an element's, each side of an `if`'s, active
    /// `children` fallbacks spliced into this container, and none of a use or
    /// of a `for`'s rows, whose words are their own view's.
    fn lines_of(
        &self,
        node: &ViewNode,
        filled_slots: &std::collections::BTreeSet<Option<String>>,
        under: &mut Vec<Under>,
        lines: &mut Vec<TextLine>,
    ) {
        match node {
            ViewNode::Element(element) => self.line_of(element, filled_slots, under, lines),
            ViewNode::Use(_) | ViewNode::For(_) => {}
            ViewNode::Children { slot, fallback, .. } => {
                let key = slot.as_ref().map(|n| n.text.clone());
                if !filled_slots.contains(&key) && !fallback.is_empty() {
                    self.lines_inside(fallback, filled_slots, under, lines);
                }
            }
            ViewNode::If { span, condition, written, then, otherwise, .. } => {
                let lookup = |slot: &Option<String>| Some(filled_slots.contains(slot));
                match crate::checked::eval_slot_bool(condition, &lookup, Some(self.meter), 0) {
                    Some(true) => {
                        self.lines_of(then, filled_slots, under, lines);
                    }
                    Some(false) => {
                        if let Some(otherwise) = otherwise {
                            self.lines_of(otherwise, filled_slots, under, lines);
                        }
                    }
                    None => {
                        under.push(Under { span: *span, arm: 0, condition: written.clone(), case: None, chain: Vec::new() });
                        self.lines_of(then, filled_slots, under, lines);
                        under.pop();
                        if let Some(otherwise) = otherwise {
                            under.push(Under { span: *span, arm: 1, condition: written.clone(), case: None, chain: Vec::new() });
                            self.lines_of(otherwise, filled_slots, under, lines);
                            under.pop();
                        }
                    }
                }
            }
            ViewNode::Match { span, arm, chosen, cases } => {
                let lookup = |slot: &Option<String>| Some(filled_slots.contains(slot));
                let reachable = crate::checked::reachable_slot_arms(arm, cases.len(), &lookup, Some(self.meter), 0);
                if let Some(only) = reachable.unconditional_single() {
                    if let Some(case) = cases.get(only) {
                        self.lines_of(&case.shows, filled_slots, under, lines);
                    }
                } else {
                    for (arm_idx, case) in self.meter.each(cases.iter().enumerate()) {
                        if reachable.contains(arm_idx) {
                            under.push(self.under_case(*span, chosen, cases, arm_idx, case));
                            self.lines_of(&case.shows, filled_slots, under, lines);
                            under.pop();
                        }
                    }
                }
            }
        }
    }

    /// `element`'s own line when it is a `text` that shows text, and the
    /// lines inside it.
    fn line_of(
        &self,
        element: &ElementDecl,
        filled_slots: &std::collections::BTreeSet<Option<String>>,
        under: &mut Vec<Under>,
        lines: &mut Vec<TextLine>,
    ) {
        if element.paragraph() {
            self.runs_of(element, under, lines);
            return;
        }
        if element.tag.text == words::TEXT {
            if let Some(line) = element.content.as_ref().map(|content| text_line(element.span, content, under.clone(), words::CONTENT_KEY)) {
                self.meter.charge(under.len());
                lines.push(line);
            }
        }
        self.lines_inside(&element.children, filled_slots, under, lines);
    }

    /// `expect text "id" == "words"`: the element, and the words written
    /// out after `==`, as text in quotes. An element whose text is no line
    /// at all, on every component that has it, is refused (`test.no_text`).
    fn expected_text(&mut self, file: usize, presented: &[usize], target: &'a syn::ElementTarget, value: &'a syn::Expr, is_take: bool) -> Option<TestDoes> {
        let element = self.test_element(file, presented, target, is_take)?;
        let id = &target.id;
        let words = match &value.kind {
            syn::ExprKind::Text(text) => Some(text.clone()),
            syn::ExprKind::Template(parts) => self.meter.each(parts.iter()).try_fold(String::new(), |mut words, part| match part {
                syn::TemplatePart::Text(text) => {
                    words.push_str(text);
                    Some(words)
                }
                syn::TemplatePart::Value(_) => None,
            }),
            _ => None,
        };
        let Some(words) = words else {
            let message = format!(
                "`{} {}` compares the words an element shows with text written out, in quotes, and this is not",
                words::EXPECT,
                words::TEXT
            );
            let fix = Remedy::written(
                Written::ExpectTextValue,
                format!("Write after `==` the words `{}` should show, in quotes, so the test says what they are rather than working them out as the program does.", id.text),
            );
            self.refuse(file, value.span, ids::TEST_VALUE_NOT_FIXED, message, fix);
            return None;
        };
        self.meter.charge(words.len());
        // An `id` on more than one component is read on the one on top; it
        // is refused when none of them shows text, and no component a route
        // names is unknown or was refused in part, which may be where it
        // does, nor the root's block.
        let complete = !(self.root_incomplete() || self.screens_incomplete());
        if let Some(on) = element.on.first().filter(|_| complete && self.meter.each(&element.on).all(|on| on.lines.is_empty() && on.input.is_none())) {
            let component_file = self.components.get(on.component.0).map_or(file, |info| info.file);
            let message =
                format!("`{}` shows no text: it is not a `{}` that shows text, and no `{}` line inside it does", id.text, words::TEXT, words::TEXT);
            let ways = [
                "name an element that shows text".to_string(),
                format!("put a `{} \"…\"` line inside `{}`", words::TEXT, id.text),
                format!("check that it is there with `{} {}` instead", words::EXPECT, words::HAS),
            ];
            let fix = Remedy::one_of(Written::NoText, "", &ways, ".");
            let mut found = Raised::new(file, id.span, ids::TEST_NO_TEXT, message, fix);
            found.also.push(Seen { file: component_file, at: on.tag.span, note: format!("`{}` is written here", id.text) });
            self.raise(found);
            return None;
        }
        Some(TestDoes::ExpectText { element, words })
    }

    /// Whether a line the reader refused may have held a member of the
    /// root: one in its block, or an indented line after it that lies in
    /// no declaration of its file, since a member read out of the block
    /// ends it there and leaves the lines beneath it outside every
    /// declaration. A test is written in another file, and says nothing of
    /// a root the reader may have cut short. Walks the file's refused
    /// lines, and its declarations for each, only on a path that would
    /// refuse.
    pub(super) fn root_incomplete(&self) -> bool {
        if self.incomplete_component(self.root) {
            return true;
        }
        let Some(root) = self.components.get(self.root) else { return false };
        let Some(info) = self.files.get(root.file) else { return false };
        let start = root.syntax.span.start;
        let indented = |line: &Span| {
            let at = info.lines.get((line.start.line as usize).saturating_sub(1)).copied();
            at.and_then(|at| info.text.get(at..)).is_some_and(|rest| rest.starts_with(' '))
        };
        self.meter.each(info.refused.iter()).filter(|line| line.start > start && indented(line)).any(|line| {
            !self.meter.each(&info.syntax.declarations).any(|declaration| {
                let span = declaration.span();
                span.start <= line.start && line.start <= span.end
            })
        })
    }

    /// The one hold of a test's steps on the root: whether a line the
    /// reader refused may have held what a step names of it, a member of
    /// its block ([`Self::root_incomplete`]: an action, a state, an `on`
    /// line) or a line of its file that may be a row of its
    /// routes ([`Self::table_unsure`]). A test is written in another file,
    /// and says nothing of what such a line may have held: each step that
    /// would refuse a name of the root as missing asks this first, and
    /// one that looks further, as an element does in the components the
    /// routes present, asks it among the rest ([`Self::may_hold_id`]).
    pub(super) fn root_unsure(&self) -> bool {
        self.root_incomplete() || self.table_unsure()
    }

    /// Whether a line the reader refused may be where an element a test
    /// taps is: in the root or its routes ([`Self::root_unsure`]), whose
    /// routes say which components are presented, or in one of those
    /// ([`Self::screens_incomplete`]).
    pub(super) fn may_hold_id(&self) -> bool {
        self.root_unsure() || self.screens_incomplete()
    }

    /// Whether a route of the root names a component the reader refused,
    /// or one it refused a line of. Walks the routes once.
    fn screens_incomplete(&self) -> bool {
        let routes = self.components.get(self.root).map(|info| info.route_components.as_slice()).unwrap_or_default();
        self.meter.each(routes.iter().copied()).any(|component| component.is_none_or(|component| self.incomplete_component(component)))
    }

    /// The send with an answer type a step answers or fails, found as a
    /// line of the root finds one. `answers` and `reach` are as
    /// [`Self::answered_verdict`] takes them.
    fn answered_send(&mut self, cx: &Cx<'a>, send: &'a syn::Name, answers: Option<Option<&'a syn::Expr>>, reach: Reach<'_>) -> Option<usize> {
        let file = cx.file();
        let found = self.find(cx, &send.text, Space::Value);
        if matches!(found, Found::Nothing) && self.word(cx, &send.text).is_none() {
            // A step answers a send with an answer type, or a source's
            // ask: another file's of either is brought in by a `use`.
            let reads = [Reads::Name(Takes::Extern), Reads::Name(Takes::Source)];
            let answer = |checker: &mut Self| Unknown::Near(format!("nothing in reach is named `{}`", send.text), checker.unknown_remedy(cx, Takes::Extern, &send.text));
            let verdict = |checker: &Self, near: &'a str, found: Found| checker.answered_verdict(file, send.span, near, found, answers, reach);
            self.unknown_name(cx, send.span, &send.text, &reads, answer, verdict, |_| None);
            return None;
        }
        let verdict = self.answered_verdict(file, send.span, &send.text, found, answers, reach);
        if self.refuse_verdict(cx, send.span, &send.text, found, verdict) {
            return None;
        }
        match found {
            Found::Item(Item::Extern(declared)) => Some(declared),
            _ => None,
        }
    }

    /// What a step that answers or fails a send gives `name`, written in
    /// `file` at `at`, where the resolver finds `found` ([`Verdict`]).
    /// `answers` holds the value an answer writes, and is `None` for a
    /// failure; `reach` is what the steps a test that starts with `call`
    /// reach. A send with an answer type is answered or failed; a count is
    /// never asked, so no answer waits for it ([`Self::count_answered`]);
    /// one the steps called never reach is `test.place`; a name of
    /// another kind is refused for what it is ([`Self::answered_role`]).
    fn answered_verdict(&self, file: usize, at: Span, name: &str, found: Found, answers: Option<Option<&'a syn::Expr>>, reach: Reach<'_>) -> Verdict {
        match (found, answers) {
            (Found::Item(Item::Extern(declared)), Some(value)) if self.is_count(declared) => Verdict::Refused(self.count_answered(file, at, name, value)),
            (Found::Item(Item::Extern(declared)), _) if !self.reaches(reach.map(|(externs, _)| externs), declared) => Verdict::Refused(unreached_said(at, name)),
            _ => Verdict::of(self.answered_role(name, found)),
        }
    }

    /// Whether the steps a test that starts with `call` calls reach the
    /// declaration `declared`, among `reached`, the ones of its kind they
    /// reach; true in a test that plays a person, which has none. A line
    /// the reader refused may be the step that reaches it.
    fn reaches(&self, reached: Option<&[usize]>, declared: usize) -> bool {
        reached.is_none_or(|reached| self.read_refused || self.meter.each(reached.iter()).any(|at| *at == declared))
    }

    /// What a step that answers or fails a send says of `name`, where the
    /// resolver finds `found`, a name of a kind it does not answer
    /// ([`Role`]).
    fn answered_role(&self, name: &str, found: Found) -> Option<Role> {
        match found {
            Found::Item(Item::Extern(_) | Item::Broken) => None,
            _ => Some(Role {
                kind: ids::NAME_WRONG_ROLE,
                does: format!(", and this step answers a send with an answer type: `purchase {} status=\"completed\"`", words::ANSWERS),
                fix: Remedy::written(Written::StepNotExtern, format!(
                    "Start this step with a send the program sends into a mutation, then `{}` or `{}`: `purchase {} status=\"completed\"`; `{name}` is not one.",
                    words::ANSWERS,
                    words::FAILS,
                    words::ANSWERS,
                )),
            }),
        }
    }

    /// What a test's answer to `declared` is checked against: the one
    /// place this is decided. A source or send that declares its answer
    /// type is answered a value of it, checked strictly. A source that does
    /// not is answered as each of its reads and `let`s in the program
    /// states its type: [`AnswerAgainst::Stated`]. `None` where a read of
    /// it was refused.
    fn answer_against(&self, declared: usize) -> Option<AnswerAgainst> {
        if let Some(answer) = self.externs.get(declared)?.answer.clone() {
            return Some(AnswerAgainst::Declared(answer));
        }
        let root = self.components.get(self.root)?;
        let reads = self.meter.each(root.read_sources.iter().zip(&root.read_types)).filter(|(source, _)| **source == Some(declared)).map(|(_, ty)| ty);
        let lets = self
            .meter
            .each(self.bodies.iter().filter_map(|body| body.checked.as_ref()))
            .flat_map(|steps| self.meter.each(steps.awaited.iter()).filter(|awaited| awaited.ext.0 == declared).map(|awaited| &awaited.ty));
        let mut stated: Vec<Ty> = Vec::new();
        for ty in reads.chain(lets) { // unmetered: each charged by the `each` it comes from
            if is_poison(ty) {
                return None;
            }
            // Each type compared with the few stated before it.
            if !self.meter.each(stated.iter()).any(|seen| seen == ty) {
                stated.push(ty.clone());
            }
        }
        Some(AnswerAgainst::Stated(stated))
    }

    /// A value an agent could write after `answers` for a read of type
    /// `ty`, in the program's own names: an enum's first case, a shape
    /// written out with its first field.
    fn answer_example(&self, ty: &Ty) -> String {
        match bare(ty) {
            Ty::Enum(of) => self.written_members(*of).first().and_then(|first| words::quoted(first)).unwrap_or_else(|| "value".to_string()),
            Ty::Shape(shape) => match self.shapes.get(shape.0) {
                Some(info) => {
                    let name = &info.syntax.name.text;
                    match info.fields.first() {
                        Some(field) => format!("{name}({}=…)", field.name.text),
                        None => format!("{name}()"),
                    }
                }
                None => "value".to_string(),
            },
            Ty::Boolean => "true".to_string(),
            Ty::Number => "1".to_string(),
            Ty::Text => "\"text\"".to_string(),
            Ty::List(_) => "[]".to_string(),
            _ => "value".to_string(),
        }
    }

    /// What `count answers 3` is refused, written in `file` at `at`, `name`
    /// being `nuxie/person`'s `count`: nothing asks a count, so no answer
    /// waits for it. The fix gives the number the test starts from, to the
    /// root's first read of a count.
    fn count_answered(&self, file: usize, at: Span, name: &str, value: Option<&'a syn::Expr>) -> Said {
        let root = self.root;
        let mut read = "counted".to_string();
        if let Some(info) = self.components.get(root) {
            for (index, asked) in self.meter.each(info.read_syntax.iter().enumerate()) {
                if self.is_count_read(root, index) {
                    read = asked.name.text.clone();
                    break;
                }
            }
        }
        let written = value.and_then(|value| self.written_at(file, value.span)).unwrap_or(words::REST);
        self.meter.charge(read.len().saturating_add(written.len()).saturating_add(name.len()));
        let message = format!("`{name}` is never asked, so no answer is waiting for it");
        let fix = Remedy::written(Written::CountAnswered, format!("Say the number the test starts from: `{} {read} = {written}`.", words::GIVEN));
        Said { at, kind: ids::TEST_NOT_ANSWERED, message, fix }
    }

    /// `<send> answers field=value`: a value for each field of an answer
    /// that is a shape; `<source> answers value`: the one value of an
    /// answer of any other type. A source that does not say what it
    /// answers is answered one value written out, carried as written: the
    /// test's host takes it as the asking read's type when it answers, and
    /// one not of that type fails the read with the code `shape`. It is
    /// answered field by field only when every read and `let` of it states
    /// one shape.
    fn answers(&mut self, site: Site, file: usize, send: &'a syn::Name, value: Option<&'a syn::Expr>, fields: &'a [syn::Attribute], reach: Reach<'_>) -> Option<TestDoes> {
        let mut cx = self.written_in(site, file);
        let declared = self.answered_send(&cx, send, Some(value), reach)?;
        self.record_ref_in_scope(
            file,
            cx.names(),
            send.span,
            crate::refs::SymbolId::Extern(ExternId(declared)),
            crate::refs::RefKind::StoryRef,
            Some(&send.text),
        );
        let against = self.answer_against(declared)?;
        // One value and fields beside it, to an answer that is not a shape:
        // the fields would be dropped. A shape's answer given a value is
        // refused below.
        if let (Some(value), [_, ..]) = (value, fields) {
            match &against {
                AnswerAgainst::Declared(answer) if is_poison(answer) => return None,
                AnswerAgainst::Declared(Ty::Shape(_)) => {}
                _ => {
                    self.answer_value_and_fields(file, send, value, fields);
                    return None;
                }
            }
        }
        let answer_ty = match (against, value) {
            (AnswerAgainst::Declared(answer), _) if is_poison(&answer) => return None,
            (AnswerAgainst::Stated(stated), Some(value)) => return self.answered_written(&mut cx, file, declared, &stated, value),
            (AnswerAgainst::Stated(stated), None) => match stated.as_slice() {
                [ty @ Ty::Shape(_)] => ty.clone(),
                // A line of the root the reader refused may be the read
                // that states the answer's shape: nothing more is said of
                // the step.
                [] if self.root_incomplete() => return None,
                _ => {
                    self.answer_fields_unknown(file, send, fields, &stated);
                    return None;
                }
            },
            (AnswerAgainst::Declared(answer), _) => answer,
        };
        let shape = match (&answer_ty, value) {
            (Ty::Shape(shape), None) => *shape,
            (Ty::Shape(_), Some(value)) => {
                let shown = self.show(&answer_ty);
                let message = format!("`{}` answers the shape `{shown}`: give each of its fields by name, `{} {} field=value`", send.text, send.text, words::ANSWERS);
                self.refuse(file, value.span, ids::TEST_ANSWER_FIELDS, message, ids::TEST_ANSWER_FIELDS.remedy());
                return None;
            }
            (_, None) => {
                let shown = self.show(&answer_ty);
                let at = fields.first().map_or(send.span, |field| field.name.span);
                let message = format!("`{}` answers {} `{shown}`, which has no fields: give the value, `{} {} value`", send.text, super::article(&shown), send.text, words::ANSWERS);
                self.refuse(file, at, ids::TEST_ANSWER_FIELDS, message, ids::TEST_ANSWER_FIELDS.remedy());
                return None;
            }
            (_, Some(value)) => return self.answered_value(&mut cx, file, declared, send, &answer_ty, value),
        };
        let meter = self.meter;
        let carried: Vec<(String, Ty)> = match self.shapes.get(shape.0) {
            Some(info) => meter
                .each(info.fields.iter())
                .map(|field| {
                    // Each name copied once for the step.
                    meter.charge(field.name.text.len());
                    (field.name.text.clone(), field.ty.clone())
                })
                .collect(),
            None => return None,
        };
        let answer = self.show(&Ty::Shape(shape));
        let before = self.refusals.len();
        let mut given: Vec<Option<Expr>> = self.meter.each(carried.iter()).map(|_| None).collect();
        let mut strays: Vec<Stray<'a>> = Vec::new();
        // The fields a word near one was meant to be: the one mistake is
        // the one refusal, so they are not said to be left out too.
        let mut meant: Vec<usize> = Vec::new();
        for attribute in self.meter.each(fields) {
            // An answer carries few fields; each is compared once for each
            // field written.
            let at = self.meter.each(carried.iter()).position(|(name, _)| *name == attribute.name.text);
            let Some(at) = at else {
                // A shape the reader refused a line of may hold the field.
                if self.incomplete_shape(shape.0) {
                    continue;
                }
                let said = format!("the answer `{answer}` carries no field `{}`", attribute.name.text);
                let pick = self.pick(&attribute.name.text, |visit| self.fields_of(shape.0, visit));
                if let Pick::One(_, What::Field(_, field)) = pick {
                    meant.push(field);
                }
                let fix = ids::TEST_ANSWER_FIELDS.remedy();
                let listing = self.fields_listed(shape.0);
                strays.push(Stray { at: attribute.name.span, word: &attribute.name.text, kind: ids::TEST_ANSWER_FIELDS, said, pick, fix, listing });
                continue;
            };
            self.record_ref(
                file,
                attribute.name.span,
                crate::refs::SymbolId::ShapeField { shape, index: at },
                crate::refs::RefKind::StoryRef,
                None,
            );
            let want = carried.get(at).map_or_else(super::types::poison, |(_, ty)| ty.clone());
            let expected = self.answer_why(declared, shape.0, at);
            let value = self.expr(&mut cx, &attribute.value, Some(Want::new(&want, expected)));
            let fits = self.fit(&cx, &want, &value, Some(&attribute.value), &expected);
            let value = if fits { super::expr::turned(&want, value) } else { value };
            if let Some(unfixed) = self.not_written_out(&value) {
                let message = "a test gives a value written out: a literal, an enum value, or a list or shape of them".to_string();
                self.refuse(file, unfixed, ids::TEST_VALUE_NOT_FIXED, message, ids::TEST_VALUE_NOT_FIXED.remedy());
            }
            match given.get_mut(at) {
                Some(slot @ None) => *slot = Some(value),
                _ => {
                    let message = format!("`{}` is given twice", attribute.name.text);
                    self.refuse(file, attribute.name.span, ids::TEST_ANSWER_FIELDS, message, ids::TEST_ANSWER_FIELDS.remedy());
                }
            }
        }
        // What a shape the reader refused a line of carries is not known
        // whole: nothing more is said of the step.
        if self.incomplete_shape(shape.0) {
            return None;
        }
        let mut values = Vec::new();
        let mut needs = Needs::nothing();
        for (index, ((name, _), value)) in self.meter.each(carried.iter().zip(given).enumerate()) {
            match value {
                Some(value) => values.push(value),
                None if meant.contains(&index) => {} // unmetered: at most one per field written
                None => needs.names.push(name.clone()),
            }
        }
        if !strays.is_empty() || !needs.names.is_empty() {
            needs.owner = format!("`{answer}`");
            needs.declared = self.shapes.get(shape.0).map(|info| Seen { file: info.file, at: info.syntax.name.span, note: format!("`{answer}` is declared here") });
        }
        if let Some(first) = needs.names.first() {
            let names = listed(needs.names.iter().map(String::as_str), needs.names.len()); // unmetered: at most MAX_LISTED taken
            let message = if needs.names.len() == 1 {
                format!("the answer `{answer}` carries {names}: give it, `{first}=value`")
            } else {
                format!("the answer `{answer}` carries {names}: give them, `{}`", given_each(&needs.names))
            };
            needs.missing = Some(Missing { at: send.span, kind: ids::TEST_ANSWER_FIELDS, message, fix: ids::TEST_ANSWER_FIELDS.remedy(), also: Vec::new() });
        }
        self.given_by_name(file, strays, needs);
        (self.refusals.len() == before).then_some(TestDoes::Answers { ext: ExternId(declared), ty: answer_ty, parts: values })
    }

    /// `<send> answers value`, for a send or source that declares an
    /// answer that is not a shape: a value of it.
    fn answered_value(&mut self, cx: &mut Cx<'a>, file: usize, declared: usize, send: &'a syn::Name, answer: &Ty, written: &'a syn::Expr) -> Option<TestDoes> {
        let before = self.refusals.len();
        let expected = Expected::declared(Set::Answer { send: &send.text }, file, send);
        let value = self.expr(cx, written, Some(Want::new(answer, expected)));
        let fits = self.fit(cx, answer, &value, Some(written), &expected);
        let value = if fits { super::expr::turned(answer, value) } else { value };
        if let Some(unfixed) = self.not_written_out(&value) {
            let message = "a test gives a value written out: a literal, an enum value, or a list or shape of them".to_string();
            self.refuse(file, unfixed, ids::TEST_VALUE_NOT_FIXED, message, ids::TEST_VALUE_NOT_FIXED.remedy());
        }
        (self.refusals.len() == before).then_some(TestDoes::Answers { ext: ExternId(declared), ty: answer.clone(), parts: vec![value] })
    }

    /// `<source> answers value`, for a source that does not declare its
    /// answer: one value written out, given no read's type here. Which read
    /// or `let` it answers is known only when the test runs, so it is
    /// carried as written ([`AsWritten`]) and the test's host takes it as
    /// the asking read's type when it answers, as a real host's reply is
    /// taken. What is checked here is what needs no read's type: that it is
    /// written out, and that each word in it names something.
    fn answered_written(&mut self, cx: &mut Cx<'a>, file: usize, declared: usize, stated: &[Ty], written: &'a syn::Expr) -> Option<TestDoes> {
        let before = self.refusals.len();
        let value = self.answer_as_written(cx, file, stated, written);
        (self.refusals.len() == before).then_some(TestDoes::AnswersWritten { ext: ExternId(declared), value: value? })
    }

    /// A value written after `answers`, as written ([`AsWritten`]). Quoted
    /// text is carried as text, which the asking read takes as its type
    /// when the test runs (`Tables::taken_as`): as text for a `string`
    /// read, and as the value of that spelling for an enum read. A bare
    /// name that is a value of an enum the source's reads and `let`s state
    /// (inside an optional or a list too) is refused as unquoted
    /// (`value.unquoted`), with the edit that quotes it; any other bare
    /// name is read as a name in reach, and refused as one. `none` and a
    /// list are taken apart here; every other value is checked by itself,
    /// and a shape written out carries its own shape's fields by name.
    fn answer_as_written(&mut self, cx: &mut Cx<'a>, file: usize, stated: &[Ty], written: &'a syn::Expr) -> Option<AsWritten> {
        if let syn::ExprKind::Name(name) = &written.kind
            && let Some(of) = self.stated_enum(stated, name)
        {
            self.value_unquoted(cx, written.span, name, of, false);
            return None;
        }
        match &written.kind {
            syn::ExprKind::None => Some(AsWritten::None),
            syn::ExprKind::List(items) => {
                let mut out = Vec::new();
                for item in self.meter.each(items) {
                    out.push(self.answer_as_written(cx, file, stated, item));
                }
                out.into_iter().collect::<Option<Vec<_>>>().map(AsWritten::List) // unmetered: charged by the loop above
            }
            _ => {
                let value = self.expr(cx, written, None);
                if let Some(unfixed) = self.not_written_out(&value) {
                    let message = "a test gives a value written out: a literal, an enum value, or a list or shape of them".to_string();
                    self.refuse(file, unfixed, ids::TEST_VALUE_NOT_FIXED, message, ids::TEST_VALUE_NOT_FIXED.remedy());
                    return None;
                }
                if is_poison(&value.ty) {
                    return None;
                }
                self.written_of(value)
            }
        }
    }

    /// A checked value written out, as written ([`AsWritten`]): an enum's
    /// value by its case's name, a shape by its fields' names.
    fn written_of(&self, value: Expr) -> Option<AsWritten> {
        if !self.meter.charge(1) {
            return None;
        }
        Some(match value.kind {
            ExprKind::None => AsWritten::None,
            ExprKind::As(inner) if matches!(value.ty, Ty::Optional(_)) => return self.written_of(*inner),
            ExprKind::Read(Read::Value { of, value }) => {
                let case = self.member_at(of, value)?;
                self.meter.charge(case.len());
                AsWritten::Case(case.clone())
            }
            ExprKind::List(items) => AsWritten::List(self.meter.each(items).map(|item| self.written_of(item)).collect::<Option<Vec<_>>>()?),
            ExprKind::Call(Call::Shape { shape, spread, fields }) => {
                let info = self.shapes.get(shape.0)?;
                let base_fields = match spread {
                    Some(base) => match self.written_of(*base)? {
                        AsWritten::Fields(base_fields) => Some(base_fields),
                        _ => return None,
                    },
                    None => None,
                };
                let mut out = Vec::new();
                for (field, value) in self.meter.each(info.fields.iter().zip(fields)) {
                    // Each name copied once for the step.
                    self.meter.charge(field.name.text.len());
                    let written = match value {
                        crate::checked::ShapeField::Explicit(expr) => self.written_of(expr)?,
                        crate::checked::ShapeField::Copied { src_index, .. } => {
                            let (_, copied) = base_fields.as_ref()?.get(src_index)?;
                            copied.clone()
                        }
                    };
                    out.push((field.name.text.clone(), written));
                }
                AsWritten::Fields(out)
            }
            kind => AsWritten::Fixed(Expr { kind, ..value }),
        })
    }

    /// The first enum a source's reads and `let`s state, bare, inside an
    /// optional or inside a list, with a case named `name`.
    fn stated_enum(&self, stated: &[Ty], name: &str) -> Option<EnumId> {
        self.meter.each(stated.iter()).find_map(|ty| {
            let mut ty = ty;
            // Each layer of a stated type looked through once.
            while self.meter.charge(1) {
                match ty {
                    Ty::Optional(inner) | Ty::List(inner) => ty = inner,
                    Ty::Enum(of) => return self.member_of(*of, name).is_some().then_some(*of),
                    _ => return None,
                }
            }
            None
        })
    }

    /// `test.answer_fields`: a source that does not declare its answer,
    /// answered field by field, where its reads and `let`s do not state one
    /// shape. The answer is given whole.
    fn answer_fields_unknown(&mut self, file: usize, send: &'a syn::Name, fields: &'a [syn::Attribute], stated: &[Ty]) {
        let at = fields.first().map_or(send.span, |field| field.name.span);
        let source = &send.text;
        let example = stated.first().map_or_else(|| "value".to_string(), |ty| self.answer_example(ty));
        let whole = format!("{source} {} {example}", words::ANSWERS);
        let message = match stated {
            [] => format!("`{source}` does not say what it answers, and nothing reads it with a type, so it has no fields to give: give the answer as one value, `{whole}`"),
            [ty] => {
                let shown = self.show(ty);
                format!("`{source}` is read as {} `{shown}`, which has no fields: give the answer as one value, `{whole}`", super::article(&shown))
            }
            [first, rest @ ..] => {
                let mut read_as = format!("`{}`", self.show(first));
                for ty in self.meter.each(rest) {
                    read_as.push_str(&format!(" and as `{}`", self.show(ty)));
                }
                format!("`{source}` is read as {read_as}: give the answer as one value, `{whole}`")
            }
        };
        self.refuse(file, at, ids::TEST_ANSWER_FIELDS, message, ids::TEST_ANSWER_FIELDS.remedy());
    }

    /// `test.answer_fields`: an answer written as one value with fields
    /// beside it. The edit takes the fields off.
    fn answer_value_and_fields(&mut self, file: usize, send: &'a syn::Name, value: &'a syn::Expr, fields: &'a [syn::Attribute]) {
        let (Some(first), Some(last)) = (fields.first(), fields.last()) else { return };
        let source = &send.text;
        let given = self.written_at(file, value.span).unwrap_or("value");
        let whole = format!("{source} {} {given}", words::ANSWERS);
        let message = format!("`{whole} {}=…`: an answer is one value or its fields, not both. Write `{whole}`.", first.name.text);
        let write = Some(ids::Edit { at: Span::new(value.span.end, last.span.end), text: String::new() });
        self.raise(Raised { write, ..Raised::new(file, first.name.span, ids::TEST_ANSWER_FIELDS, message, ids::TEST_ANSWER_FIELDS.remedy()) });
    }

    /// `<send> fails [code] reason="…" message="…"`: the code by its
    /// position among the failure codes, `error` when none is written, and
    /// the reason and the message, each written out in quotes.
    fn fails(&mut self, site: Site, file: usize, send: &'a syn::Name, code: Option<&'a syn::FailsCode>, fields: &'a [syn::Attribute], reach: Reach<'_>) -> Option<TestDoes> {
        let cx = self.written_in(site, file);
        let declared = self.answered_send(&cx, send, None, reach)?;
        self.record_ref_in_scope(
            file,
            cx.names(),
            send.span,
            crate::refs::SymbolId::Extern(ExternId(declared)),
            crate::refs::RefKind::StoryRef,
            Some(&send.text),
        );
        let before = self.refusals.len();
        let codes = words::FAILURE_CODES;
        let code = match code {
            None => codes.len().saturating_sub(1),
            Some(written) => {
                let (code, quoted) = (&written.name, written.quoted);
                let fails = words::FAILS;
                let send_name = send.text.as_str();
                self.meter.charge(code.text.len().saturating_add(send_name.len()));
                match codes.iter().position(|known| *known == code.text) { // unmetered: a fixed list of words
                    Some(index) if quoted => index,
                    // A code written bare: the fix and the edit quote it.
                    Some(_) => {
                        let text = words::quoted(&code.text).unwrap_or_default();
                        let message = format!("a failure's code is quoted text, and `{}` is written bare", code.text);
                        let fix = Remedy::written(Written::FailsUnquoted, format!("Write `{send_name} {fails} {text}`."));
                        let write = Some(Edit { at: code.span, text });
                        self.raise(Raised { write, ..Raised::new(file, code.span, ids::VALUE_UNQUOTED, message, fix) });
                        return None;
                    }
                    None => {
                        let listed: Vec<String> = codes.iter().filter_map(|known| words::quoted(known)).collect(); // unmetered: a fixed list of words
                        let list = match listed.split_last() {
                            Some((last, before)) if !before.is_empty() => format!("{} and {last}", before.join(", ")), // unmetered: a fixed list of words
                            _ => listed.join(""), // unmetered: a fixed list of words
                        };
                        let message = if quoted {
                            format!("a failure's code is one of {list}, and `{}` is not one of them", words::quoted(&code.text).unwrap_or_default())
                        } else {
                            format!("a failure's code is one of {list}, each quoted, and `{}` is none of them", code.text)
                        };
                        let first = words::quoted(words::OFFLINE).unwrap_or_default();
                        let fix = Remedy::written(Written::FailsNotMember, format!("Write one of them, such as `{send_name} {fails} {first}`."));
                        self.refuse(file, code.span, ids::ENUM_NOT_MEMBER, message, fix);
                        return None;
                    }
                }
            }
        };
        let [_, reason_name, message_name] = words::FAILURE_FIELDS;
        let (mut reason, mut message): (Option<String>, Option<String>) = (None, None);
        for attribute in self.meter.each(fields) {
            let name = attribute.name.text.as_str();
            let slot = if name == reason_name {
                &mut reason
            } else if name == message_name {
                &mut message
            } else {
                let said = format!("a failure carries `{reason_name}` and `{message_name}`, and no `{name}`");
                self.refuse(file, attribute.name.span, ids::TEST_ANSWER_FIELDS, said, ids::TEST_ANSWER_FIELDS.remedy());
                continue;
            };
            let syn::ExprKind::Text(text) = &attribute.value.kind else {
                let said = format!("`{name}` of a failure is text written out, in quotes: `{name}=\"busy\"`");
                self.refuse(file, attribute.value.span, ids::TEST_VALUE_NOT_FIXED, said, ids::TEST_VALUE_NOT_FIXED.remedy());
                continue;
            };
            if slot.is_some() {
                let said = format!("`{name}` is given twice");
                self.refuse(file, attribute.name.span, ids::TEST_ANSWER_FIELDS, said, ids::TEST_ANSWER_FIELDS.remedy());
                continue;
            }
            self.meter.charge(text.len());
            *slot = Some(text.clone());
        }
        (self.refusals.len() == before).then_some(TestDoes::Fails {
            ext: ExternId(declared),
            code,
            reason: reason.unwrap_or_default(),
            message: message.unwrap_or_default(),
        })
    }

    /// Phase 8b: the tests that start with `call`, each calling one send's
    /// steps: each test of a test file beside the root's file that starts
    /// with `call`, the files in the order [`Self::test_file_holds`] keeps
    /// them. Its name is its own among every test; its first step is
    /// `call` of a send with steps; each step after it answers or fails a
    /// send those steps reach, or expects a send they make, found where
    /// [`Self::test_site`] says, by the same checks as a person's test's
    /// steps of the same words.
    ///
    /// A test at the top of a file that is not a test file is refused
    /// there, once for each (`test.file`), and not checked.
    pub(super) fn call_tests(&mut self) {
        let files: Vec<(usize, &'a syn::File, &'a str)> = self
            .meter
            .each(self.files.iter().enumerate())
            .filter(|(_, info)| !info.is_library() && !info.test_file)
            .map(|(file, info)| (file, info.syntax, info.path))
            .collect();
        let root_file = self.components.get(self.root).map(|info| info.file);
        let root_path = root_file.and_then(|file| self.files.get(file)).map_or("main", |info| info.path);
        for (file, syntax, path) in self.meter.each(files) {
            for test in self.meter.each(&syntax.tests) {
                let message = format!("a test is written in a test file, and `{path}{}` is not one", words::SOURCE_EXTENSION);
                self.refuse(file, Span::new(test.span.start, test.name.span.end), ids::TEST_FILE, message, ids::TEST_FILE.remedy());
            }
            // A line that sets what a test file's tests start with, at the
            // top of a file that holds no tests. A file with none spends
            // nothing on them.
            if syntax.settings.is_empty() {
                continue;
            }
            for step in self.meter.each(&syntax.settings) {
                let word = setting_word(&step.does);
                let at = syn::along(step.span.start, syn::count(word));
                let message = format!("`{word}` sets what the tests of a test file start with, and `{path}{}` is not one", words::SOURCE_EXTENSION);
                self.meter.charge(path.len().saturating_add(root_path.len()));
                let fix = Remedy::written(Written::SettingNotTestFile, format!("Move the line to the top of `{root_path}{}`, above its tests.", words::TEST_FILE_EXTENSION));
                self.refuse(file, at, ids::TEST_FILE, message, fix);
            }
        }
        let mut written: Vec<(usize, &'a syn::Test)> = Vec::new();
        for file in self.test_files.clone() { // unmetered: each test file was walked once in `declare`
            let Some(syntax) = self.files.get(file).map(|info| info.syntax) else { continue };
            written.extend(self.meter.each(&syntax.tests).filter(|test| starts_with_call(test)).map(|test| (file, test)));
        }
        self.in_test_ref_kind = Some(crate::refs::RefKind::StoryRef);
        for (file, test) in written { // unmetered: each test was charged as it was gathered
            if !self.test_named(file, test) {
                continue;
            }
            if let Some(checked) = self.call_test(file, test) {
                self.call_tests.push(checked);
            }
        }
        self.in_test_ref_kind = None;
    }

    /// Where a line of a test that starts with `call`, written in the test
    /// file `file`, finds its names: the send after `call` (`of` is
    /// `None`), or a name in one of its other steps (`of` is that send).
    /// The one place this rule is kept: the send is found as a line of the
    /// root's file finds one, and the names in the other steps as a line of
    /// the file that declares the send finds them.
    fn test_site(&self, file: usize, of: Option<crate::checked::StepsOf>) -> Site {
        let root_file = self.components.get(self.root).map_or(file, |info| info.file);
        let declared = match of {
            None => None,
            Some(crate::checked::StepsOf::Extern(ext)) => self.externs.get(ext.0).map(|info| info.file),
            Some(crate::checked::StepsOf::Send(send)) => self.sends.get(send.0).map(|info| info.file),
        };
        Site::File(declared.unwrap_or(root_file))
    }

    /// One test that starts with `call`, written in the test file `file`.
    fn call_test(&mut self, file: usize, test: &'a syn::Test) -> Option<crate::checked::CallTestDecl> {
        let before = self.refusals.len();
        let (first, rest) = test.steps.split_first()?;
        // Only a test whose first step is `call` comes here.
        let syn::Does::Call { send, fields } = &first.does else { return None };
        let mut cx = self.written_in(self.test_site(file, None), file);
        let of = match self.find(&cx, &send.text, Space::Value) {
            Found::Item(Item::Extern(declared)) if !self.is_source(declared) => {
                self.record_ref_in_scope(
                    file,
                    cx.names(),
                    send.span,
                    crate::refs::SymbolId::Extern(ExternId(declared)),
                    crate::refs::RefKind::StoryRef,
                    Some(&send.text),
                );
                crate::checked::StepsOf::Extern(ExternId(declared))
            }
            Found::Item(Item::Send(declared)) => {
                self.record_ref_in_scope(
                    file,
                    cx.names(),
                    send.span,
                    crate::refs::SymbolId::Send(SendId(declared)),
                    crate::refs::RefKind::StoryRef,
                    Some(&send.text),
                );
                crate::checked::StepsOf::Send(SendId(declared))
            }
            Found::Item(Item::Broken) => return None,
            found => {
                let message = format!("`{}` is {}, and `{}` starts the steps beneath a `{}` with `{} {}`", send.text, self.named(&cx, &send.text, found), words::CALL, words::SEND, words::NEEDS, words::SERVER);
                self.refuse(file, send.span, ids::TEST_PLACE, message, ids::TEST_PLACE.remedy());
                return None;
            }
        };
        let site = self.test_site(file, Some(of));
        let Some(call) = self.steps_of(of) else {
            let declared = match of {
                crate::checked::StepsOf::Extern(ext) => self.externs.get(ext.0).map(|info| info.syntax),
                crate::checked::StepsOf::Send(send) => self.sends.get(send.0).map(|info| info.syntax),
            };
            // Steps refused where they are written say so there.
            if declared.is_some_and(|declared| declared.body.is_none()) {
                let message = format!(
                    "`{}` has no steps beneath it, and `{}` starts a send's steps; a test that plays a person answers it whole, `{} {} …`",
                    send.text,
                    words::CALL,
                    send.text,
                    words::ANSWERS
                );
                self.refuse(file, send.span, ids::TEST_PLACE, message, ids::TEST_PLACE.remedy());
            }
            return None;
        };
        let (first_keep, first_extra) = self.peel_step_pacing(self.root, site, file, first);
        if !first_extra.is_empty() || !first.pacing.is_empty() {
            let mut now = 0i64;
            let _ = self.check_step_pacing(file, false, first, &first_extra, &mut now);
        }
        let first_fields = match first_keep {
            Some(keep) => fields.get(..keep).unwrap_or(fields),
            None => fields,
        };
        let fields = self.call_fields(&mut cx, file, of, send, first_fields);
        let (externs, sends) = self.reached(call);
        let reach = Some((externs.as_slice(), sends.as_slice()));
        let mut steps = Vec::new();
        for step in self.meter.each(rest) {
            let (keep, extra) = self.peel_step_pacing(self.root, site, file, step);
            if matches!(step.does, syn::Does::Wait(_)) || !extra.is_empty() || !step.pacing.is_empty() {
                let mut now = 0i64;
                let _ = self.check_step_pacing(file, false, step, &extra, &mut now);
                if matches!(step.does, syn::Does::Wait(_)) {
                    continue;
                }
            }
            let kept_fields = |fields: &'a [syn::Attribute]| match keep {
                Some(keep) => fields.get(..keep).unwrap_or(fields),
                None => fields,
            };
            let kept_paths = |paths: &'a [Vec<syn::Name>]| match keep {
                Some(keep) => paths.get(..keep).unwrap_or(paths),
                None => paths,
            };
            let checked = match &step.does {
                syn::Does::Answers { send, value, fields } => self.answers(site, file, send, value.as_ref(), kept_fields(fields), reach),
                syn::Does::Fails { send, code, fields } => self.fails(site, file, send, code.as_ref(), kept_fields(fields), reach),
                syn::Does::ExpectSent { send, fields, paths } => {
                    self.expected_sent(site, file, send, kept_fields(fields), kept_paths(paths), reach).map(|(sent, fields)| TestDoes::ExpectSent { send: sent, fields })
                }
                syn::Does::ExpectNotSent(send) => self.expected_sent(site, file, send, &[], &[], reach).map(|(sent, _)| TestDoes::ExpectNotSent(sent)),
                syn::Does::Call { .. } => {
                    let message = format!("a test makes one `{}`, its first step", words::CALL);
                    self.refuse(file, step.span, ids::TEST_PLACE, message, ids::TEST_PLACE.remedy());
                    None
                }
                _ => {
                    let message = format!(
                        "this step plays a person: a test that starts with `call` answers the calls a send's steps make, with `{}` and `{}`, and checks what they send, with `{} {}` and `{} {} {}`",
                        words::ANSWERS,
                        words::FAILS,
                        words::EXPECT,
                        words::SENT,
                        words::EXPECT,
                        words::NOT,
                        words::SENT
                    );
                    self.refuse(file, step.span, ids::TEST_PLACE, message, ids::TEST_PLACE.remedy());
                    None
                }
            };
            if let Some(does) = checked {
                steps.push(TestStepDecl { span: step.span, does, timing: None });
            }
        }
        if self.refusals.len() > before {
            return None;
        }
        self.meter.charge(test.name.text.len());
        Some(crate::checked::CallTestDecl { file: crate::checked::FileId(file), span: test.span, name: test.name.clone(), call, called: first.span, fields: fields?, steps })
    }

    /// The value of each parameter `call` gives, by position: each written
    /// one compared as `expect sent` and `expect called` compare one, and
    /// each optional one not written `none`.
    fn call_fields(&mut self, cx: &mut Cx<'a>, file: usize, of: crate::checked::StepsOf, send: &'a syn::Name, fields: &'a [syn::Attribute]) -> Option<Vec<Expr>> {
        let callee = match of {
            crate::checked::StepsOf::Extern(ext) => Callee::Extern(ext.0),
            crate::checked::StepsOf::Send(sent) => Callee::Send(sent.0),
        };
        let before = self.refusals.len();
        let compared = self.compared(cx, self.root, file, callee, Comparing::Call, send, fields, &[]);
        let declared: Vec<(String, Ty)> = match self.declared_signature(callee) {
            Some((_, signature, _)) => self.meter.each(signature.parameters.iter()).map(|field| (field.name.text.clone(), field.ty.clone())).collect(),
            None => return None,
        };
        let mut values: Vec<Option<Expr>> = self.meter.each(declared.iter()).map(|_| None).collect();
        for (at, _, value) in self.meter.each(compared) {
            match value {
                Compared::Written(value) => {
                    if let Some(slot) = values.get_mut(at) {
                        *slot = Some(value);
                    }
                }
                // `call` takes no key of what a host answers, and hands
                // only a declaration whose parameters have types.
                Compared::Answer(_) | Compared::Stated { .. } => {}
            }
        }
        let mut out = Vec::new();
        let mut missing = Vec::new();
        for ((name, ty), value) in self.meter.each(declared.into_iter().zip(values)) {
            match value {
                Some(value) => out.push(value),
                None if matches!(ty, Ty::Optional(_)) => out.push(Expr { span: send.span, ty, kind: ExprKind::None }),
                None => missing.push(name),
            }
        }
        if let Some(first) = missing.first() {
            let names = listed(missing.iter().map(String::as_str), missing.len()); // unmetered: at most MAX_LISTED taken
            let message = format!("`{} {}` gives every parameter `{}` takes that is not optional, and not {names}", words::CALL, send.text, send.text);
            let fix = Remedy::written(Written::CallParamMissing, format!("Give `{first}` and each other parameter missing, by its name: `{first}=value`."));
            self.refuse(file, send.span, ids::TEST_CALL, message, fix);
        }
        (self.refusals.len() == before).then_some(out)
    }

    /// The sends with an answer type and the told sends that the steps
    /// `call` reach, through the steps of every send with steps they call.
    fn reached(&self, call: usize) -> (Vec<usize>, Vec<usize>) {
        let (mut externs, mut sends) = (Vec::new(), Vec::new());
        let mut seen = vec![false; self.bodies.len()]; // unmetered: one for each send with steps
        let mut next = vec![call];
        while let Some(body) = next.pop() {
            self.meter.charge(1);
            if seen.get(body).copied().unwrap_or(true) {
                continue;
            }
            if let Some(mark) = seen.get_mut(body) {
                *mark = true;
            }
            let Some(checked) = self.bodies.get(body).and_then(|body| body.checked.as_ref()) else { continue };
            let mut walk: Vec<&[crate::checked::Step]> = vec![&checked.steps];
            while let Some(steps) = walk.pop() {
                self.meter.charge(1);
                for step in self.meter.each(steps) {
                    let of = match step {
                        crate::checked::Step::SendInto { mutation, ext, .. } => {
                            if checked.awaited.get(*mutation).is_some_and(|waits| waits.media_asset.is_some()) {
                                continue;
                            }
                            externs.push(ext.0);
                            crate::checked::StepsOf::Extern(*ext)
                        }
                        crate::checked::Step::Send { send, .. } => {
                            sends.push(send.0);
                            crate::checked::StepsOf::Send(*send)
                        }
                        crate::checked::Step::If { then, otherwise, .. } => {
                            walk.push(then);
                            if let Some(otherwise) = otherwise {
                                walk.push(otherwise);
                            }
                            continue;
                        }
                        crate::checked::Step::Match { cases, .. } => {
                            walk.extend(self.meter.each(cases.iter().map(|case| case.steps.as_slice())));
                            continue;
                        }
                        _ => continue,
                    };
                    if let Some(inner) = self.steps_of(of) {
                        next.push(inner);
                    }
                }
            }
        }
        (externs, sends)
    }

    /// Why a field of an answer a test gives is of its type: the field's
    /// declaration in the answer's shape (`shape` and `field` by position),
    /// for the send `ext`.
    fn answer_why(&self, ext: usize, shape: usize, field: usize) -> Expected<'a> {
        let send = self.externs.get(ext).map(|info| &info.syntax.name);
        let found = self.shapes.get(shape).and_then(|info| Some((info.file, &info.syntax.fields.get(field)?.name)));
        match (send, found) {
            (Some(send), Some((file, field))) => Expected::declared(Set::Answer { send: &send.text }, file, field),
            _ => Expected::by(Plain::Refused),
        }
    }

    /// The resource a read of a test's `given` reads from, and the file
    /// that declares it.
    fn resource_read(&self, read: &Expr) -> Option<(usize, &'a syn::Name)> {
        match &read.kind {
            ExprKind::Read(Read::Resource(resource)) => self.resources.get(resource.0).map(|info| (info.file, &info.syntax.name)),
            ExprKind::Field { of, .. } | ExprKind::Index { of, .. } => self.resource_read(of),
            _ => None,
        }
    }

    /// `expect owed name`: a root action.
    fn expected_owed(&mut self, file: usize, site: Site, action: &'a syn::Name) -> Option<usize> {
        let cx = self.written_in(site, file);
        match self.find(&cx, &action.text, Space::Value) {
            Found::Member(Member::Action(act)) => {
                self.record_ref_in_scope(
                    file,
                    cx.names(),
                    action.span,
                    crate::refs::SymbolId::Action { component: ComponentId(self.root), index: act },
                    crate::refs::RefKind::StoryRef,
                    Some(&action.text),
                );
                Some(act)
            }
            Found::Item(Item::Broken) => None,
            Found::Nothing if self.word(&cx, &action.text).is_none() => {
                // A line of the root the reader refused may be the action.
                if self.root_unsure() {
                    return None;
                }
                let answer = |checker: &mut Self| Unknown::Near(format!("nothing in reach is named `{}`", action.text), checker.unknown_remedy(&cx, Takes::Action, &action.text));
                let verdict = |checker: &Self, _: &'a str, found: Found| Verdict::of(checker.owed_role(found));
                self.unknown_name(&cx, action.span, &action.text, &[Reads::Name(Takes::Action)], answer, verdict, |_| None);
                None
            }
            found => {
                self.refuse_verdict(&cx, action.span, &action.text, found, Verdict::of(self.owed_role(found)));
                None
            }
        }
    }

    /// What `expect owed` says of a name the resolver finds as `found`, a
    /// name of a kind it does not name ([`Role`]).
    fn owed_role(&self, found: Found) -> Option<Role> {
        match found {
            Found::Member(Member::Action(_)) | Found::Item(Item::Broken) => None,
            _ => Some(Role {
                kind: ids::NAME_WRONG_ROLE,
                does: format!(", and `{} {}` names an action of the root", words::EXPECT, words::OWED),
                fix: Remedy::written(Written::ExpectOwedRole, format!("Name an action of the root after `{} {}`.", words::EXPECT, words::OWED)),
            }),
        }
    }

    /// `expect sent send field=value` and `expect not sent send` (no
    /// fields): a send in reach of the root, found by the one resolver as
    /// a line of the root finds one, and each field written a parameter
    /// the send declares, once, or a field within one, `props.plan="annual"`,
    /// beside it in `paths` ([`Self::compared`]).
    fn expected_sent(&mut self, site: Site, file: usize, send: &'a syn::Name, fields: &'a [syn::Attribute], paths: &'a [Vec<syn::Name>], reach: Reach<'_>) -> Option<(SendId, Vec<SentField>)> {
        let before = self.refusals.len();
        let mut cx = self.written_in(site, file);
        let found = self.find(&cx, &send.text, Space::Value);
        if matches!(found, Found::Nothing) && self.word(&cx, &send.text).is_none() {
            let answer = |checker: &mut Self| Unknown::Near(format!("nothing in reach is named `{}`", send.text), checker.unknown_remedy(&cx, Takes::Sent, &send.text));
            let verdict = |checker: &Self, near: &'a str, found: Found| checker.sent_verdict(send.span, near, found, site, reach);
            let listed = |checker: &Self| Some(checker.sends_listed(&cx));
            self.unknown_name(&cx, send.span, &send.text, &[Reads::Name(Takes::Sent)], answer, verdict, listed);
            return None;
        }
        let declared = match (self.sent_verdict(send.span, &send.text, found, site, reach), found) {
            (Verdict::Takes, Found::Item(Item::Send(declared))) => {
                self.record_ref_in_scope(
                    file,
                    cx.names(),
                    send.span,
                    crate::refs::SymbolId::Send(SendId(declared)),
                    crate::refs::RefKind::StoryRef,
                    Some(&send.text),
                );
                declared
            }
            (Verdict::Role(role), _) => {
                let mut message = self.role_said(&cx, &send.text, found, &role);
                // A name of no kind of send: the sends that are, in full.
                if !matches!(found, Found::Item(Item::Extern(_))) {
                    message = format!("{message}; {}", self.sends_listed(&cx).clause);
                }
                self.refuse(file, send.span, role.kind, message, role.fix);
                return None;
            }
            (verdict, _) => {
                self.refuse_verdict(&cx, send.span, &send.text, found, verdict);
                return None;
            }
        };
        let compared = self.compared(&mut cx, self.root, file, Callee::Send(declared), Comparing::Sent, send, fields, paths);
        let mut kept = Vec::new();
        for (parameter, path, value) in self.meter.each(compared) {
            match value {
                value @ (Compared::Written(_) | Compared::Stated { .. }) => kept.push(SentField { parameter, path, value }),
                // A send's fields are compared with values written out only.
                Compared::Answer(_) => return None,
            }
        }
        (self.refusals.len() == before).then_some((SendId(declared), kept))
    }

    /// What `expect sent` and `expect not sent`, in a test whose steps are
    /// at `site`, give `name`, written at `at`, where the resolver finds
    /// `found` ([`Verdict`]), `reach` being what the steps a test that
    /// starts with `call` reach: a send with no answer type is expected; one
    /// the steps called never reach is `test.place`; a name of another
    /// kind is refused for what it is ([`Self::sent_role`]).
    fn sent_verdict(&self, at: Span, name: &str, found: Found, site: Site, reach: Reach<'_>) -> Verdict {
        match found {
            Found::Item(Item::Send(declared)) if !self.reaches(reach.map(|(_, sends)| sends), declared) => Verdict::Refused(unreached_said(at, name)),
            _ => Verdict::of(self.sent_role(name, found, site)),
        }
    }

    /// What `expect sent` and `expect not sent`, in a test whose steps are
    /// at `site`, say of `name`, where the resolver finds `found`, a name
    /// of a kind they do not name ([`Role`]).
    fn sent_role(&self, name: &str, found: Found, site: Site) -> Option<Role> {
        let (expect, sent) = (words::EXPECT, words::SENT);
        let role = |does: String, fix: Remedy| Some(Role { kind: ids::NAME_WRONG_ROLE, does, fix });
        match found {
            Found::Item(Item::Send(_) | Item::Broken) => None,
            // In a test that starts with `call`, a call the steps wait for
            // is answered or failed by the test, which fails when the steps
            // never made it.
            Found::Item(Item::Extern(_)) if matches!(site, Site::File(_)) => {
                let (answers, fails) = (words::ANSWERS, words::FAILS);
                let ways = [format!("answer the call in its place, `{name} {answers} …`"), format!("fail it there, `{name} {fails}`")];
                role(
                    format!(", and `{expect} {sent}` names a send with none: the steps wait for `{name}`, and the test answers it, `{name} {answers} …`, or fails it, `{name} {fails}`, which fails when the steps did not call it"),
                    Remedy::one_of(Written::ExpectSentAnswered, "", &ways, "."),
                )
            }
            Found::Item(Item::Extern(_)) => {
                let called = words::CALLED;
                let ways = [format!("name a `{}` after `{expect} {sent}`", words::SEND), format!("to check a call of `{name}`, write `{expect} {called} {name}` and any of its parameters")];
                role(format!(", and `{expect} {sent}` names a send with none: a send into a mutation is checked with `{expect} {called}`"), Remedy::one_of(Written::ExpectSentCall, "", &ways, "."))
            }
            _ => role(
                format!(", and `{expect} {sent}` names a send"),
                Remedy::written(Written::ExpectSentRole, format!("Name a `{}` after `{expect} {sent}`: one declared with `{} server name(…)` and no answer type.", words::SEND, words::SEND)),
            ),
        }
    }

    /// `expect called ext param=value` and `expect not called ext` (no
    /// parameters): a send with an answer type in reach of the root, found
    /// by the one resolver as a line of the root finds one, and each
    /// parameter written one the send declares, once ([`Self::compared`]). That a line of
    /// the program calls it is known only once the plan is written
    /// (`emit::test`).
    fn expected_called(&mut self, root: usize, file: usize, site: Site, ext: &'a syn::Name, fields: &'a [syn::Attribute], paths: &'a [Vec<syn::Name>]) -> Option<(ExternId, Vec<CalledField>)> {
        let before = self.refusals.len();
        let mut cx = self.written_in(site, file);
        let declared = match self.find(&cx, &ext.text, Space::Value) {
            Found::Item(Item::Extern(declared)) => {
                self.record_ref_in_scope(
                    file,
                    cx.names(),
                    ext.span,
                    crate::refs::SymbolId::Extern(ExternId(declared)),
                    crate::refs::RefKind::StoryRef,
                    Some(&ext.text),
                );
                declared
            }
            Found::Item(Item::Broken) => return None,
            Found::Nothing if self.word(&cx, &ext.text).is_none() => {
                let answer = |checker: &mut Self| Unknown::Near(format!("nothing in reach is named `{}`", ext.text), checker.unknown_remedy(&cx, Takes::Extern, &ext.text));
                let verdict = |checker: &Self, near: &'a str, found: Found| Verdict::of(checker.called_role(near, found));
                let listed = |checker: &Self| Some(checker.externs_listed(&cx));
                self.unknown_name(&cx, ext.span, &ext.text, &[Reads::Name(Takes::Extern)], answer, verdict, listed);
                return None;
            }
            found => {
                if let Some(role) = self.called_role(&ext.text, found) {
                    let mut message = self.role_said(&cx, &ext.text, found, &role);
                    // A name of no kind of send: the sends that are, in full.
                    if !matches!(found, Found::Item(Item::Send(_))) {
                        message = format!("{message}; {}", self.externs_listed(&cx).clause);
                    }
                    self.refuse(file, ext.span, role.kind, message, role.fix);
                }
                return None;
            }
        };
        let compared = self.compared(&mut cx, root, file, Callee::Extern(declared), Comparing::Called, ext, fields, paths);
        let kept = self.meter.each(compared).map(|(parameter, path, value)| CalledField { parameter, path, value }).collect();
        (self.refusals.len() == before).then_some((ExternId(declared), kept))
    }

    /// What `expect called` and `expect not called` say of `name`, where
    /// the resolver finds `found`, a name of a kind they do not name
    /// ([`Role`]).
    fn called_role(&self, name: &str, found: Found) -> Option<Role> {
        let (expect, called) = (words::EXPECT, words::CALLED);
        match found {
            Found::Item(Item::Extern(_) | Item::Broken) => None,
            Found::Item(Item::Send(_)) => Some(Role {
                kind: ids::NAME_WRONG_ROLE,
                does: format!(", and `{expect} {called}` names a send with one, which the program sends into a mutation"),
                fix: Remedy::written(
                    Written::ExpectCalledSend,
                    format!("Write `{expect} {} {name}` to check the send, with any of its fields; `{expect} {called}` names a send with an answer type.", words::SENT),
                ),
            }),
            _ => Some(Role {
                kind: ids::NAME_WRONG_ROLE,
                does: format!(", and `{expect} {called}` names a send with an answer type"),
                fix: Remedy::written(Written::ExpectCalledRole, format!("Name a send after `{expect} {called}`: one declared with `{} client name(…): Answer`.", words::SEND)),
            }),
        }
    }

    /// What `expect state` says of `name`, where the resolver finds
    /// `found` in the root `root`, a name of a kind it does not read
    /// ([`Role`]).
    fn held_role(&self, name: &str, found: Found, root: usize) -> Option<Role> {
        match found {
            Found::Member(Member::State(_) | Member::Derive(_) | Member::Mutation(_)) | Found::Item(Item::Broken) => None,
            Found::Member(Member::Read(index)) if !self.is_count_read(root, index) => None,
            _ => Some(Role {
                kind: ids::NAME_WRONG_ROLE,
                does: format!(", and `{} {}` reads a `{}` or a `{}` of the root", words::EXPECT, words::STATE, words::STATE, words::DERIVE),
                fix: Remedy::written(
                    Written::ExpectStateRole,
                    format!("Name a `{}` or a `{}` of the root after `{} {}`; `{name}` is not one.", words::STATE, words::DERIVE, words::EXPECT, words::STATE),
                ),
            }),
        }
    }

    /// What a line of `expect sent` or `expect called` compares: each
    /// parameter written one `callee` declares, by its name and once, by
    /// its position, and the value it is compared with, typed against the
    /// parameter. A told send's is written out; an answered one's is written out or
    /// one key of what a host answers ([`Self::host_key`]), read when the
    /// step runs.
    #[allow(clippy::too_many_arguments)]
    fn compared(
        &mut self,
        cx: &mut Cx<'a>,
        root: usize,
        file: usize,
        callee: Callee,
        comparing: Comparing,
        named: &'a syn::Name,
        fields: &'a [syn::Attribute],
        paths: &'a [Vec<syn::Name>],
    ) -> Vec<(usize, Vec<String>, Compared)> {
        let (kind, unknown, twice, verb) = match comparing {
            Comparing::Called => (ids::TEST_CALLED, Written::CalledParamUnknown, Written::CalledParamTwice, "compare"),
            Comparing::Sent => (ids::TEST_SENT, Written::SentFieldUnknown, Written::SentFieldTwice, "compare"),
            Comparing::Call => (ids::TEST_CALL, Written::CallParamUnknown, Written::CallParamTwice, "give"),
            Comparing::Event => (ids::TEST_UNKNOWN_EVENT, Written::EventValueUnknown, Written::EventValueTwice, "give"),
        };
        let owner_file = self.declared_signature(callee).map_or(file, |(at, ..)| at);
        let mut compared: Vec<(usize, Vec<String>, Compared)> = Vec::new();
        let mut seen: Vec<(usize, &'a [syn::Name])> = Vec::new();
        let mut strays: Vec<Stray<'a>> = Vec::new();
        for (index, attribute) in self.meter.each(fields.iter().enumerate()) {
            let name = attribute.name.text.as_str();
            // The fields within the parameter this one names, `props.plan`:
            // none for a whole parameter.
            let path: &'a [syn::Name] = paths.get(index).map_or(&[], Vec::as_slice);
            let found = self.declared_signature(callee).and_then(|(_, signature, _)| {
                let at = signature.by_name.get(name).copied()?;
                Some((at, signature.parameters.get(at)?.ty.clone(), *signature.written.get(at)?))
            });
            let Some((at, want, written)) = found else {
                let said = format!("`{}` has no parameter `{name}`", named.text);
                // A line compares parameters only: it is offered and told
                // the callee's parameters.
                let pick = self.pick(name, |visit| self.parameters_of(callee, visit));
                let fix = Remedy::written(unknown, format!("{} only the parameters `{}` declares, by their names.", capitalized(verb), named.text));
                let listing = self.parameters_listed(callee);
                strays.push(Stray { at: attribute.name.span, word: name, kind, said, pick, fix, listing });
                continue;
            };
            // A send declares few parameters; each written is
            // looked for once among those written before it.
            let same = |before: &&(usize, &[syn::Name])| before.0 == at && before.1.len() == path.len() && before.1.iter().zip(path).all(|(one, other)| one.text == other.text); // unmetered: a path of a few names, charged as it was read
            if self.meter.each(seen.iter()).any(|before| same(&before)) {
                let message = format!("`{name}` is {verb}{} twice", if verb == "give" { "n" } else { "d" });
                let fix = Remedy::written(twice, format!("{} `{name}` once.", capitalized(verb)));
                self.refuse(file, attribute.name.span, kind, message, fix);
                continue;
            }
            seen.push((at, path));
            let handed: Vec<ShapeId> = self.handed(callee).map(|handed| handed.of(at).collect()).unwrap_or_default();
            let Some(Within { want, owner_file, written, reached, stated }) = self.within_sent(file, named, want, owner_file, written, name, path, &handed) else { continue };
            let expected = match callee {
                Callee::Extern(_) => Expected::declared(Set::Called { ext: &named.text }, owner_file, written),
                Callee::Send(_) | Callee::Function(_) | Callee::Event(_) => Expected::declared(Set::Sent { send: &named.text }, owner_file, written),
            };
            // Within a parameter with no type, or as the whole of one, the
            // value is carried as written: its type is what each send
            // carried there, read when the step runs.
            let (value, keyed) = if want.stated() {
                match self.stated_written(cx, &stated, &attribute.value) {
                    StatedWritten::Written(value, shape) => {
                        // A whole parameter compared with a shape: one no
                        // call hands it is never sent.
                        let shape = shape.filter(|_| path.is_empty());
                        if let Some(shape) = shape
                            && !self.meter.each(handed.iter()).any(|known| *known == shape)
                        {
                            self.handed_unknown(file, named, &reached, &handed, Unhanded::Shape { at: attribute.value.span, shape });
                            continue;
                        }
                        let path: Vec<String> = self.meter.each(path).map(|within| within.text.clone()).collect();
                        compared.push((at, path, Compared::Stated { value, shape }));
                        continue;
                    }
                    StatedWritten::Broken => continue,
                    StatedWritten::Unfixed { value, whole } => (value, whole),
                }
            } else {
                (self.value(cx, &attribute.value, &want, expected), true)
            };
            if is_poison(&value.ty) {
                continue;
            }
            let path: Vec<String> = self.meter.each(path).map(|within| within.text.clone()).collect();
            let Some(unfixed) = self.not_written_out(&value) else {
                compared.push((at, path, Compared::Written(value)));
                continue;
            };
            match comparing {
                Comparing::Event => {
                    let message = format!(
                        "`{}` gives each of the event's values written out: a literal, an enum value, `{}`, or a list or shape of them",
                        words::EVENT,
                        words::NONE
                    );
                    let fix = Remedy::written(
                        Written::EventValue,
                        format!("Write the `{}` that `{name}` carries, as a literal, an enum value, `{}`, or a list or shape of them.", self.show(&want), words::NONE),
                    );
                    self.refuse(file, unfixed, ids::TEST_VALUE_NOT_FIXED, message, fix);
                }
                Comparing::Call => {
                    let message = format!(
                        "`{}` gives each parameter a value written out: a literal, an enum value, `{}`, or a list or shape of them",
                        words::CALL,
                        words::NONE
                    );
                    let fix = Remedy::written(
                        Written::CallValue,
                        format!("Write the `{}` that `{name}` is handed, as a literal, an enum value, `{}`, or a list or shape of them.", self.show(&want), words::NONE),
                    );
                    self.refuse(file, unfixed, ids::TEST_VALUE_NOT_FIXED, message, fix);
                }
                Comparing::Called => match if keyed { self.host_key(file, root, &value, attribute.value.span, true) } else { HostKeyRead::Other } {
                    HostKeyRead::Keyed(key) => compared.push((at, path, Compared::Answer(key))),
                    HostKeyRead::Refused => {}
                    HostKeyRead::Other => {
                        let message = format!(
                            "`{} {}` compares each parameter with a value written out (a literal, an enum value, `{}`, or a list or shape of them) or with one key of what a host answers, `prices[\"annual\"]`, read when the step runs",
                            words::EXPECT,
                            words::CALLED,
                            words::NONE
                        );
                        let fix = Remedy::written(
                            Written::ExpectCalledValue,
                            format!(
                                "Write the `{}` that `{name}` should be handed, as a literal, an enum value, `{}`, or a list or shape of them, or name one key of what a host answers: a `{}`, or a `{}` of the root that is exactly a read of one, then the key in `[ ]`.",
                                self.show(&want),
                                words::NONE,
                                words::RESOURCE,
                                words::DERIVE
                            ),
                        );
                        self.refuse(file, unfixed, ids::TEST_VALUE_NOT_FIXED, message, fix);
                    }
                },
                Comparing::Sent => {
                    let message = format!(
                        "`{} {}` compares each field with a value written out: a literal, an enum value, `{}`, or a list or shape of them",
                        words::EXPECT,
                        words::SENT,
                        words::NONE
                    );
                    let fix = Remedy::written(
                        Written::ExpectSentValue,
                        format!("Write the `{}` that `{reached}` should carry, as a literal, an enum value, `{}`, or a list or shape of them.", self.show(&want), words::NONE),
                    );
                    self.refuse(file, unfixed, ids::TEST_VALUE_NOT_FIXED, message, fix);
                }
            }
        }
        if !strays.is_empty() {
            let mut needs = Needs::nothing();
            needs.owner = format!("`{}`", named.text);
            needs.declared = self.declared_signature(callee).map(|(at, _, name)| Seen { file: at, at: name.span, note: format!("`{}` is declared here", named.text) });
            self.given_by_name(file, strays, needs);
        }
        compared
    }

    /// The type a line of `expect sent` compares a field with, where it is
    /// declared and how it is spelled: the parameter `name` itself, of the
    /// type `want`, or the field within it that `path` names field by
    /// field, `props.plan`, each in the shape the one before holds. Within
    /// a parameter with no type, which the program's calls hand the shapes
    /// `handed`, the rest of the path names a field one of them has
    /// ([`Self::within_handed`]); which shape a send carried, and so the
    /// value's type, is read from each send when the step runs, and the
    /// types the field has in those shapes are kept to find an enum's case
    /// written bare. A present optional on the way is read through, as the
    /// harness reads what a send carried (`source_tests::within`). `None`
    /// once a field is refused.
    #[allow(clippy::too_many_arguments)]
    fn within_sent(
        &mut self,
        file: usize,
        named: &'a syn::Name,
        want: Ty,
        owner_file: usize,
        written: &'a syn::Name,
        name: &str,
        path: &'a [syn::Name],
        handed: &[ShapeId],
    ) -> Option<Within<'a>> {
        let (mut want, mut owner_file, mut written, mut reached) = (want, owner_file, written, name.to_owned());
        for (index, within) in self.meter.each(path.iter().enumerate()) {
            if want.stated() {
                let rest = path.get(index..).unwrap_or_default();
                let stated = self.within_handed(file, named, &reached, handed, rest)?;
                return Some(Within { want, owner_file, written, reached, stated });
            }
            let held = match bare(&want) {
                Ty::Shape(shape) => self.shapes.get(shape.0).and_then(|info| {
                    let syntax: &'a syn::Shape = info.syntax;
                    let index = info.by_name.get(within.text.as_str()).copied()?;
                    Some((info.fields.get(index)?.ty.clone(), info.file, &syntax.fields.get(index)?.name, *shape, index))
                }),
                _ => None,
            };
            let Some((ty, file_of, name_of, shape_id, field_index)) = held else {
                let shown = self.show(&want);
                let message = match bare(&want) {
                    Ty::Shape(_) => format!("`{reached}` is a `{shown}`, which has no field `{}`", within.text),
                    _ => format!("`{reached}` is {} `{shown}`, which has no fields to compare one at a time", super::article(&shown)),
                };
                let fix = Remedy::written(Written::SentWithinUnknown, format!("Compare only the fields of a shape `{}` declares or is handed, by their names.", named.text));
                self.refuse(file, within.span, ids::TEST_SENT, message, fix);
                return None;
            };
            self.record_ref(
                file,
                within.span,
                crate::refs::SymbolId::ShapeField { shape: shape_id, index: field_index },
                crate::refs::RefKind::StoryRef,
                None,
            );
            reached = format!("{reached}{}{}", words::DOT, within.text);
            (want, owner_file, written) = (ty, file_of, name_of);
        }
        Some(Within { want, owner_file, written, reached, stated: Vec::new() })
    }

    /// Whether `path`, the fields a line of `expect sent` names within
    /// `parameter`, a parameter of `named` with no type, is in a shape the
    /// program's calls hand it, `handed` ([`crate::checked::Handed`]):
    /// each field one of the shapes the path has reached so far has.
    /// Which of them a send carried is read when the step runs. The first
    /// field none of them has is refused (`test.sent`) where it is
    /// written: with the edit to the one field near it when there is one,
    /// and otherwise with the shapes handed and their fields. Each type the
    /// last field has in a shape that has it, or `None` once refused.
    fn within_handed(&mut self, file: usize, named: &'a syn::Name, parameter: &str, handed: &[ShapeId], path: &'a [syn::Name]) -> Option<Vec<Ty>> {
        let mut reached: Vec<ShapeId> = handed.to_vec(); // unmetered: the shapes the calls hand, each charged as a call was checked
        let mut spelled = parameter.to_owned();
        let mut types: Vec<Ty> = Vec::new();
        for within in self.meter.each(path) {
            let mut next: Vec<ShapeId> = Vec::new();
            let mut matched_fields: Vec<(ShapeId, usize)> = Vec::new();
            types.clear();
            for shape in self.meter.each(reached.iter()) {
                let Some(info) = self.shapes.get(shape.0) else { continue };
                let Some(&index) = info.by_name.get(within.text.as_str()) else { continue };
                let Some(field) = info.fields.get(index) else { continue };
                if self.collect_refs {
                    matched_fields.push((*shape, index));
                }
                types.push(field.ty.clone());
                if let Ty::Shape(inner) = bare(&field.ty)
                    && !next.contains(inner)
                {
                    next.push(*inner);
                }
            }
            if types.is_empty() {
                self.handed_unknown(file, named, &spelled, &reached, Unhanded::Field(within));
                return None;
            }
            for (shape, index) in matched_fields { // unmetered: at most one per handed shape charged above
                self.record_ref(
                    file,
                    within.span,
                    crate::refs::SymbolId::ShapeField { shape, index },
                    crate::refs::RefKind::StoryRef,
                    None,
                );
            }
            spelled = format!("{spelled}{}{}", words::DOT, within.text);
            reached = next;
        }
        Some(types)
    }

    /// A value a line of `expect sent` or `expect called` compares within
    /// a parameter with no type, or as the whole of one, as written
    /// ([`AsWritten`]), with the shape it is when it is a shape written
    /// out. No type is given it here: each call states the parameter's
    /// shape, so the harness takes it as the type of what a send carried
    /// there (`Tables::taken_as`), as a written answer is taken as the
    /// asking read's ([`Self::answer_as_written`]). Quoted text is carried
    /// as text, which an enum's field takes as the value of that spelling.
    /// A bare name that names nothing in reach and is a value of an enum of
    /// `stated`, the types the field has in the shapes the calls hand, is
    /// refused as unquoted (`value.unquoted`), with the edit that quotes
    /// it; a name in reach is read as that name. `none` and a list are
    /// taken apart here; every other value is checked by itself. One that is not
    /// written out is handed back to be refused, or for `expect called`,
    /// when it is the whole value (`whole`), read as one key of what a host
    /// answers.
    fn stated_written(&mut self, cx: &mut Cx<'a>, stated: &[Ty], written: &'a syn::Expr) -> StatedWritten {
        // A value of an enum `stated` holds, written bare, that names
        // nothing in reach: quoted text unquoted. A name in reach keeps its
        // reading, as one key of what a host answers may be.
        if let syn::ExprKind::Name(name) = &written.kind
            && let Some(of) = self.stated_enum(stated, name)
            && matches!(self.find(cx, name, Space::Value), Found::Nothing)
        {
            self.value_unquoted(cx, written.span, name, of, false);
            return StatedWritten::Broken;
        }
        match &written.kind {
            syn::ExprKind::None => StatedWritten::Written(AsWritten::None, None),
            syn::ExprKind::List(items) => {
                let mut out = Vec::new();
                for item in self.meter.each(items) {
                    match self.stated_written(cx, stated, item) {
                        StatedWritten::Written(item, _) => out.push(item),
                        StatedWritten::Unfixed { value, .. } => return StatedWritten::Unfixed { value, whole: false },
                        StatedWritten::Broken => return StatedWritten::Broken,
                    }
                }
                StatedWritten::Written(AsWritten::List(out), None)
            }
            _ => {
                let value = self.expr(cx, written, None);
                if is_poison(&value.ty) {
                    return StatedWritten::Broken;
                }
                if self.not_written_out(&value).is_some() {
                    return StatedWritten::Unfixed { value, whole: true };
                }
                let shape = match &value.kind {
                    ExprKind::Call(Call::Shape { shape, .. }) => Some(*shape),
                    _ => None,
                };
                match self.written_of(value) {
                    Some(value) => StatedWritten::Written(value, shape),
                    None => StatedWritten::Broken,
                }
            }
        }
    }

    /// `test.sent` for what no shape `spelled` is handed or holds,
    /// `reached`, within a parameter of `named` with no type, or the
    /// parameter itself, can be: a field no shape in `reached` has, or a
    /// whole parameter compared with a shape no call hands it. For a
    /// field, one field of them near it is offered as the edit; otherwise
    /// each shape is listed with its fields, and the fix lists the paths
    /// to write.
    fn handed_unknown(&mut self, file: usize, named: &'a syn::Name, spelled: &str, reached: &[ShapeId], unhanded: Unhanded<'a>) {
        let (at, message, fix, write) = match unhanded {
            Unhanded::Field(within) => {
                let (message, fix, write) = self.field_unhanded(named, spelled, reached, within);
                (within.span, message, fix, write)
            }
            Unhanded::Shape { at, shape } => {
                let (message, fix) = self.shape_unhanded(named, spelled, reached, shape);
                (at, message, fix, None)
            }
        };
        let fix = Remedy::written(Written::SentHandedUnknown, fix);
        self.raise(Raised { write, ..Raised::new(file, at, ids::TEST_SENT, message, fix) });
    }

    /// What [`Self::handed_unknown`] says of a whole parameter compared
    /// with `shape`, a shape no call hands it: the shapes it is handed,
    /// `reached`.
    fn shape_unhanded(&self, named: &'a syn::Name, spelled: &str, reached: &[ShapeId], shape: ShapeId) -> (String, String) {
        let callee = &named.text;
        let written = self.shapes.get(shape.0).map_or("", |info| info.syntax.name.text.as_str());
        let named_shapes: Vec<String> = self.meter.each(reached.iter()).filter_map(|shape| self.shapes.get(shape.0)).map(|info| format!("`{}`", info.syntax.name.text)).collect();
        match named_shapes.split_last() {
            None => (
                format!("no call of `{callee}` hands `{spelled}` a shape, so it is never a `{written}`"),
                format!("Hand `{spelled}` a `{written}` in a call of `{callee}`, and compare it with that."),
            ),
            Some((last, before)) => {
                let handed = if before.is_empty() { format!("a {last}") } else { format!("a {} or a {last}", before.join(", a ")) }; // unmetered: the shapes, charged above
                (
                    format!("`{spelled}` is handed {handed} by the calls of `{callee}`, never a `{written}`, so no send of it holds this"),
                    format!("Compare `{spelled}` with a shape a call of `{callee}` hands it: {handed}."),
                )
            }
        }
    }

    /// What [`Self::handed_unknown`] says of `within`, a field no shape in
    /// `reached` has, with the edit to the one field near it when there is
    /// one.
    fn field_unhanded(&mut self, named: &'a syn::Name, spelled: &str, reached: &[ShapeId], within: &'a syn::Name) -> (String, String, Option<Edit>) {
        let callee = &named.text;
        let word = &within.text;
        let (message, fix, write) = if reached.is_empty() {
            let message = format!("no call of `{callee}` hands `{spelled}` a shape, so it has no field `{word}` to compare");
            (message, format!("Hand `{spelled}` a shape in a call of `{callee}`, and compare that shape's fields by their names."), None)
        } else {
            let shapes: Vec<(&'a str, Vec<&'a str>)> = self
                .meter
                .each(reached.iter())
                .filter_map(|shape| self.shapes.get(shape.0))
                .map(|info| {
                    let syntax: &'a syn::Shape = info.syntax;
                    (syntax.name.text.as_str(), syntax.fields.iter().map(|field| field.name.text.as_str()).collect()) // unmetered: one shape's fields, charged by the walk below
                })
                .collect();
            let named_shapes: Vec<String> = self.meter.each(shapes.iter()).map(|(shape, _)| format!("`{shape}`")).collect();
            let handed = match named_shapes.split_last() {
                Some((last, [])) => format!("a {last}"),
                Some((last, before)) => format!("a {} or a {last}", before.join(", a ")), // unmetered: the shapes, charged above
                None => String::new(),
            };
            let none = if shapes.len() == 1 { "it has" } else { "none of them has" };
            let pick = self.pick(word, |visit| {
                for shape in reached { // unmetered: the shapes reached, each charged by the walk above
                    self.fields_of(shape.0, visit);
                }
            });
            if let Pick::One(near, _) = pick {
                let message = format!("`{spelled}` is handed {handed} by the calls of `{callee}`, and {none} a field `{word}`; `{near}` is one");
                let fix = format!("Write `{spelled}{}{near}`, a field a shape `{callee}` is handed has.", words::DOT);
                (message, fix, Some(Edit { at: within.span, text: near.to_string() }))
            } else {
                let each: Vec<String> = self
                    .meter
                    .each(shapes.iter())
                    .map(|(shape, fields)| format!("`{shape}` has {}", listed(fields.iter().copied(), fields.len()))) // unmetered: one shape's fields, charged as they were gathered
                    .collect();
                let mut paths: Vec<String> = Vec::new();
                for (_, fields) in self.meter.each(shapes.iter()) {
                    for field in self.meter.each(fields.iter()) {
                        let path = format!("{spelled}{}{field}", words::DOT);
                        if !paths.contains(&path) {
                            paths.push(path);
                        }
                    }
                }
                let message = format!("`{spelled}` is handed {handed} by the calls of `{callee}`, and {none} a field `{word}`: {}", each.join("; ")); // unmetered: the shapes, charged above
                let fix = format!("Compare a field a shape `{callee}` is handed has, by its name: {}.", listed(paths.iter().map(String::as_str), paths.len()));
                (message, fix, None)
            }
        };
        (message, fix, write)
    }

    /// Where `callee` is declared, its signature, and its name as written.
    fn declared_signature(&self, callee: Callee) -> Option<(usize, &super::Signature<'a>, &'a syn::Name)> {
        match callee {
            Callee::Extern(at) => self.externs.get(at).map(|info| (info.file, &info.signature, &info.syntax.name)),
            Callee::Send(at) => self.sends.get(at).map(|info| (info.file, &info.signature, &info.syntax.name)),
            Callee::Function(at) => self.functions.get(at).map(|info| (info.file, &info.signature, &info.syntax.name)),
            Callee::Event(at) => self.events.get(at).map(|info| (info.file, &info.signature, &info.syntax.name)),
        }
    }

    /// One key of what a host answers, read in `read`, a value of the
    /// root as the checker typed it (`written` as the author wrote it): a
    /// resource that holds a map keyed by an enum, read whole or through
    /// the root's `derive` that is exactly that read, then one key of the
    /// map, written as a value of its enum, then any fields of a shape.
    /// The one reading of that form, for `given` and for `expect called`.
    /// A read of a `derive` that is not exactly such a read, or of one
    /// with no key, or with a key not written out, is refused here; a
    /// resource read with no key, or a key not written out, is read as a
    /// `given` has always read it, and a read of anything else is not
    /// this form ([`HostKeyRead::Other`]). With `raise` false, nothing is refused
    /// and a read that would be is [`HostKeyRead::Refused`]: whether a
    /// `given` takes a read the program makes ([`Self::given_takes`]).
    /// `written` is the read as written. Walks the read once.
    fn host_key(&mut self, file: usize, root: usize, read: &Expr, written: Span, raise: bool) -> HostKeyRead {
        let mut fields: Vec<(usize, String)> = Vec::new();
        let mut at = read;
        while let ExprKind::Field { of, field: Field::Shape { shape, index } } = &at.kind {
            self.meter.charge(1);
            let name = self.shapes.get(shape.0).and_then(|info| info.fields.get(*index)).map_or_else(String::new, |field| field.name.text.clone());
            self.meter.charge(name.len());
            fields.push((*index, name));
            at = of;
        }
        fields.reverse();
        let (key, base) = match &at.kind {
            ExprKind::Index { of, index } => (Some(&**index), &**of),
            _ => (None, at),
        };
        // Only a map keyed by an enum is read by one key; anything else is
        // read as a `given` has always read it.
        let Ty::Map { key: Key::Enum(enumeration), .. } = &base.ty else {
            return HostKeyRead::Other;
        };
        let first = self.written_members(*enumeration).first().and_then(|first| words::quoted(first)).unwrap_or_else(|| words::REST.to_string());
        let info = self.components.get(root);
        let ExprKind::Read(base_read) = &base.kind else {
            return HostKeyRead::Other;
        };
        let (call, spelled) = match base_read {
            Read::Derive(derive) => {
                let name = info.and_then(|info| info.derive_syntax.get(*derive)).map_or_else(String::new, |syntax| syntax.name.text.clone());
                match info.and_then(|info| info.derive_values.get(*derive)).cloned().flatten() {
                    Some(resource @ Expr { kind: ExprKind::Read(Read::Resource(_)), .. }) => (resource, name),
                    // A derive the checker refused is refused already.
                    None => return HostKeyRead::Refused,
                    Some(_) => {
                        let key = key.and_then(|key| key_name(self, key)).and_then(|key| words::quoted(&key)).unwrap_or_else(|| first.clone());
                        let message = format!(
                            "`{name}` is worked out from other values, and a test names what a host answers: a `{}`, or a `{}` of the root that is exactly a read of one, then one key",
                            words::RESOURCE,
                            words::DERIVE
                        );
                        let fix = Remedy::written(
                            Written::HostKeyDerive,
                            format!("Name the resource `{name}` reads, written whole or as a `{}` that is exactly that read, then the key: `<resource>[{key}]`.", words::DERIVE),
                        );
                        if raise {
                            self.refuse(file, base.span, ids::TEST_NOT_ANSWERED, message, fix);
                        }
                        return HostKeyRead::Refused;
                    }
                }
            }
            Read::Resource(resource) => {
                // A key not written out is refused as a `given` of the
                // resource is ([`given_row`]).
                if key.is_none_or(|key| !matches!(key.kind, ExprKind::Read(Read::Value { .. }))) {
                    return HostKeyRead::Other;
                }
                let name = self.resources.get(resource.0).map_or_else(String::new, |info| info.syntax.name.text.clone());
                (base.clone(), name)
            }
            // Read by its own name: a case name names no host's answer,
            // whatever was matched.
            Read::Matched(_)
            | Read::Prop(_)
            | Read::State(_)
            | Read::Parameter(_)
            | Read::Fact(_)
            | Read::Value { .. }
            | Read::AppOpen
            | Read::Mutation(_)
            | Read::Asked(_)
            | Read::Let(_) => return HostKeyRead::Other,
        };
        let Some(key) = key else {
            let message = format!("a test names one key of what `{spelled}` answers, in `[ ]`, as a value of its enum: `{spelled}[{first}]`");
            let fix = Remedy::written(Written::HostKeyNoKey, format!("Write one key after `{spelled}`, as a value of its enum: `{spelled}[{first}]`."));
            if raise {
                self.refuse(file, written, ids::TEST_NOT_ANSWERED, message, fix);
            }
            return HostKeyRead::Refused;
        };
        // A key the checker could not read is refused already, or held.
        if is_poison(&key.ty) {
            return HostKeyRead::Refused;
        }
        let ExprKind::Read(Read::Value { value: index, .. }) = key.kind else {
            let message = format!("a key of `{spelled}` is written out, as a value of its enum");
            let fix = Remedy::written(Written::HostKeyKey, format!("Write the key as a value of the enum, quoted: `{spelled}[{first}]`."));
            if raise {
                self.refuse(file, key.span, ids::TEST_VALUE_NOT_FIXED, message, fix);
            }
            return HostKeyRead::Refused;
        };
        let key_name = key_name(self, key).unwrap_or_default();
        self.meter.charge(spelled.len().saturating_add(key_name.len()));
        let (positions, field_names) = fields.into_iter().unzip();
        let Some(field) = self.key_field(*enumeration, index) else {
            return HostKeyRead::Refused;
        };
        HostKeyRead::Keyed(HostKey { call, base: spelled, at: GivenKey { key: Some(field), fields: positions }, key_name, field_names, ty: read.ty.clone() })
    }

    /// The sends with an answer type in reach of the root, nearest first,
    /// said in full.
    fn externs_listed(&self, cx: &Cx<'a>) -> Listing {
        let mut names: Vec<&'a str> = Vec::new();
        self.names_in_reach(cx, Takes::Extern, &mut |name, _| names.push(name));
        let clause = match names.len() {
            0 => "no send with an answer type is in reach of the root".to_string(),
            1 => format!("the one send with an answer type in reach is {}", listed(names.iter().copied(), 1)), // unmetered: at most MAX_LISTED taken
            count => format!("the sends with an answer type in reach, nearest first, are {}", listed(names.iter().copied(), count)), // unmetered: at most MAX_LISTED taken
        };
        Listing { clause, declared: None }
    }

    /// The sends in reach of the root, nearest first, said in full.
    fn sends_listed(&self, cx: &Cx<'a>) -> Listing {
        let mut names: Vec<&'a str> = Vec::new();
        self.names_in_reach(cx, Takes::Sent, &mut |name, _| names.push(name));
        let clause = match names.len() {
            0 => format!("no `{}` is in reach of the root", words::SEND),
            1 => format!("the one send in reach is {}", listed(names.iter().copied(), 1)), // unmetered: at most MAX_LISTED taken
            count => format!("the sends in reach, nearest first, are {}", listed(names.iter().copied(), count)), // unmetered: at most MAX_LISTED taken
        };
        Listing { clause, declared: None }
    }

    /// `expect state read == value`: a state, a derive, a mutation or a
    /// resource that asks a source, of the root, read down its fields and
    /// keys ([`Self::held_read`]), and the value it
    /// holds, typed as what the read reaches, as every value is typed
    /// against its place, and written out.
    fn expected_state(&mut self, root: usize, file: usize, site: Site, line: syn::Span, read: &'a syn::Expr, equal: bool, value: &'a syn::Expr) -> Option<TestDoes> {
        let before = self.refusals.len();
        let mut cx = self.written_in(site, file);
        let (held, declared) = self.held_read(&mut cx, root, file, line, read)?;
        // What is read is the root's, declared in the root's file; the
        // line that reads it may be written in a test file.
        let root_file = self.components.get(root).map_or(file, |info| info.file);
        let expected = Expected::declared(Set::Expect { read }, root_file, declared);
        let checked = self.value(&mut cx, value, &held.ty, expected);
        if is_poison(&checked.ty) || self.refusals.len() > before {
            return None;
        }
        if let Some(at) = self.not_written_out(&checked) {
            let spelled = held_spelled(read);
            let message = format!(
                "`{} {}` compares what it reads with a value written out: a literal, an enum value, `{}`, or a list or shape of them",
                words::EXPECT,
                words::STATE,
                words::NONE
            );
            let fix = Remedy::written(
                Written::ExpectStateValue,
                format!(
                    "Write after `==` the `{}` that `{spelled}` should hold, as a literal, an enum value, `{}`, or a list or shape of them, so the test says what it is rather than working it out as the program does.",
                    self.show(&held.ty),
                    words::NONE
                ),
            );
            self.refuse(file, at, ids::TEST_VALUE_NOT_FIXED, message, fix);
            return None;
        }
        Some(TestDoes::ExpectState { read: held, equal, value: checked })
    }

    /// Resolves `(qualifier, variant)` for `expect state/saved <read> is [Enum.]Variant`.
    fn check_expect_is_variant(
        &mut self,
        cx: &Cx<'a>,
        file: usize,
        ty: &Ty,
        read_span: syn::Span,
        qualifier: Option<&'a syn::Name>,
        variant: &'a syn::Name,
    ) -> Option<(crate::checked::TaggedEnumId, usize)> {
        if is_poison(ty) {
            return None;
        }
        let Ty::TaggedEnum(enum_id) = *ty else {
            let shown = self.show(ty);
            let a = super::article(&shown);
            let message = format!(
                "`{} {}` tests a case of a declared `{}`, and this is {a} `{shown}`",
                words::EXPECT,
                words::IS,
                words::ENUM,
            );
            self.refuse(file, read_span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
            return None;
        };
        let enum_name = self.tagged_enums.get(enum_id.0).map_or("enum", |info| info.syntax.name.text.as_str()).to_string();
        if let Some(qual) = qualifier {
            match self.resolve_tagged_enum_type_name(cx, &qual.text) {
                Some(qid) if qid == enum_id => {
                    self.record_tagged_enum_qualifier(cx, qual.span, &qual.text);
                }
                Some(other) => {
                    let other_name = self.tagged_enums.get(other.0).map_or(qual.text.as_str(), |info| info.syntax.name.text.as_str());
                    let message = format!("`{}` names `{other_name}`, not `{enum_name}`", qual.text);
                    self.refuse(file, qual.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                    return None;
                }
                None => {
                    let message = format!("`{}` does not name `{enum_name}`", qual.text);
                    self.refuse(file, qual.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                    return None;
                }
            }
        }
        let Some(&vid) = self.tagged_enums.get(enum_id.0).and_then(|info| info.by_name.get(variant.text.as_str())) else {
            let names: Vec<String> = self
                .tagged_enums
                .get(enum_id.0)
                .map(|info| self.meter.each(&info.variants).map(|v| format!("`{}`", v.syntax.name.text)).collect())
                .unwrap_or_default();
            self.meter.charge(names.len());
            let message = format!(
                "`{}` is not a case of `{enum_name}`; expected one of {}",
                variant.text,
                names.join(", "), // unmetered: charged above
            );
            self.refuse(file, variant.span, ids::MATCH_UNKNOWN_CASE, message, ids::MATCH_UNKNOWN_CASE.remedy());
            return None;
        };
        self.record_ref_in_scope(
            file,
            cx.names(),
            variant.span,
            crate::refs::SymbolId::EnumVariant { of: enum_id, index: vid },
            crate::refs::RefKind::IsTest,
            None,
        );
        Some((enum_id, vid))
    }

    /// `expect state read is [Enum.]Variant`.
    fn expected_state_is(
        &mut self,
        root: usize,
        file: usize,
        site: Site,
        line: syn::Span,
        read: &'a syn::Expr,
        qualifier: Option<&'a syn::Name>,
        variant: &'a syn::Name,
    ) -> Option<TestDoes> {
        let mut cx = self.written_in(site, file);
        let (held, _) = self.held_read(&mut cx, root, file, line, read)?;
        let (of, vid) = self.check_expect_is_variant(&cx, file, &held.ty, read.span, qualifier, variant)?;
        Some(TestDoes::ExpectStateIs { read: held, of, variant: vid })
    }

    /// `expect saved goal == value` or `expect saved panel is creating`: a
    /// state of the root by its name (`test.saved` for any other name),
    /// compared against a written-out value or a variant tag. Whether the
    /// state is saved is known once the plan is finished, where `test.saved`
    /// is raised for one that is not.
    fn expected_saved(&mut self, root: usize, file: usize, site: Site, read: &'a syn::Expr, check: SavedCheck<'a>) -> Option<TestDoes> {
        let before = self.refusals.len();
        let mut cx = self.written_in(site, file);
        let syn::ExprKind::Name(name) = &read.kind else { return None };
        let found = self.find(&cx, name, Space::Value);
        let marked = match found {
            Found::Member(Member::State(index)) => self.components.get(root)?.state_syntax.get(index).copied().map(|state| (index, state)),
            Found::Item(Item::Broken) => return None,
            _ => None,
        };
        let Some((index, state)) = marked else {
            if matches!(found, Found::Nothing) && self.word(&cx, name).is_none() && self.lacked(&cx, name, Reads::Name(Takes::Held), read.span) {
                return None;
            }
            let is = match found {
                Found::Nothing => "no name of the root".to_string(),
                found => self.named(&cx, name, found).to_owned(),
            };
            let message = format!("`{name}` is {is}, and `{} {}` reads a state of the root", words::EXPECT, words::SAVED);
            self.refuse(file, read.span, ids::TEST_SAVED, message, ids::TEST_SAVED.remedy());
            return None;
        };
        self.record_ref_in_scope(
            file,
            cx.names(),
            read.span,
            crate::refs::SymbolId::State { component: ComponentId(root), index },
            crate::refs::RefKind::StoryRef,
            Some(name),
        );
        let info = self.components.get(root)?;
        let (ty, root_file) = (info.state_types.get(index).cloned().flatten()?, info.file);
        match check {
            SavedCheck::Is { qualifier, variant } => {
                let (of, vid) = self.check_expect_is_variant(&cx, file, &ty, read.span, qualifier, variant)?;
                self.meter.charge(name.len());
                Some(TestDoes::ExpectSavedIs { state: index, name: name.clone(), at: read.span, of, variant: vid })
            }
            SavedCheck::Equal { equal, value } => {
                let expected = Expected::declared(Set::Expect { read }, root_file, &state.name);
                let checked = self.value(&mut cx, value, &ty, expected);
                if is_poison(&checked.ty) || self.refusals.len() > before {
                    return None;
                }
                if let Some(at) = self.not_written_out(&checked) {
                    let message = format!(
                        "`{} {}` compares what the server has with a value written out: a literal, an enum value, `{}`, or a list or shape of them",
                        words::EXPECT,
                        words::SAVED,
                        words::NONE
                    );
                    self.refuse(file, at, ids::TEST_VALUE_NOT_FIXED, message, ids::TEST_VALUE_NOT_FIXED.remedy());
                    return None;
                }
                self.meter.charge(name.len());
                Some(TestDoes::ExpectSaved { state: index, name: name.clone(), at: read.span, equal, value: checked })
            }
        }
    }

    /// `expect state [not] pending(m)` or `expect state [not] failed(m)`:
    /// a mutation of the root, or a resource of the root that asks a
    /// source; `expect state [not] current(r)`: such a resource alone.
    fn expected_asked(&mut self, file: usize, site: Site, not: bool, ask: &'a syn::Expr) -> Option<TestDoes> {
        let cx = self.written_in(site, file);
        let syn::ExprKind::Call { name, arguments } = &ask.kind else { return None };
        if self.refuse_spread_arguments(file, arguments, &format!("`{}`", name.text)) {
            return None;
        }
        let failed = name.text == words::FAILED;
        let current = name.text == words::CURRENT;
        let expected = if current {
            format!("`{}` takes one resource of the root that asks a source, by its name, such as `{}(check)`", name.text, name.text)
        } else {
            format!("`{}` takes one mutation, or one resource that asks a source, of the root, by its name, such as `{}(bought)`", name.text, name.text)
        };
        let only = match arguments.as_slice() {
            [only] if only.name.is_none() => only,
            _ => {
                self.refuse(file, ask.span, ids::PENDING_ARGUMENT, expected, ids::PENDING_ARGUMENT.remedy());
                return None;
            }
        };
        let syn::ExprKind::Name(held) = &only.value.kind else {
            self.refuse(file, only.value.span, ids::PENDING_ARGUMENT, expected, ids::PENDING_ARGUMENT.remedy());
            return None;
        };
        let found = self.find(&cx, held, Space::Value);
        // What this place gives a name it finds: a resource of the root
        // that asks a source is read, a count is `count.not_asked`;
        // `current` takes nothing else; anything else is named as a
        // mutation is ([`mutation_named`](Self::mutation_named)).
        let at = only.value.span;
        let waits = |checker: &Self, name: &str, found: Found| match found {
            Found::Member(Member::Read(read)) if checker.is_count_read(checker.root, read) => Verdict::Refused(count_waiting_said(at, name)),
            Found::Member(Member::Read(_)) => Verdict::Takes,
            found if current && !matches!(found, Found::Nothing | Found::Item(Item::Broken)) => Verdict::Refused(Said {
                at,
                kind: ids::PENDING_ARGUMENT,
                message: format!("`{name}` is {}: {expected}", checker.named(&cx, name, found)),
                fix: ids::PENDING_ARGUMENT.remedy(),
            }),
            found => mutation_verdict(name, found),
        };
        if self.refuse_verdict(&cx, at, held, found, waits(self, held, found)) {
            return None;
        }
        if let Found::Member(Member::Read(read)) = found {
            self.record_ref_in_scope(
                file,
                cx.names(),
                at,
                crate::refs::SymbolId::Resource { component: ComponentId(self.root), index: read },
                crate::refs::RefKind::StoryRef,
                Some(held),
            );
            let is = if current {
                ReadIs::Current
            } else if failed {
                ReadIs::Failed
            } else {
                ReadIs::Pending
            };
            self.meter.charge(held.len());
            return Some(TestDoes::ExpectRead { read, name: held.clone(), is, not });
        }
        let named = syn::Name { text: held.clone(), span: at };
        let mutation = self.mutation_named(&cx, &named, waits)?;
        self.record_ref_in_scope(
            file,
            cx.names(),
            at,
            crate::refs::SymbolId::Mutation { component: ComponentId(self.root), index: mutation },
            crate::refs::RefKind::StoryRef,
            Some(held),
        );
        self.meter.charge(held.len());
        Some(TestDoes::ExpectAsked { mutation, name: held.clone(), failed, not })
    }

    /// What `expect state` reads: a state or a derive of the root by its
    /// name, found by the one resolver in the root's context, then each
    /// field and key it is read by, each against the type the part before
    /// it reaches, a value that may be `none` read through. The read and
    /// the name that declares the state or the derive.
    fn held_read(&mut self, cx: &mut Cx<'a>, root: usize, file: usize, line: syn::Span, read: &'a syn::Expr) -> Option<(HeldRead, &'a syn::Name)> {
        let before = self.refusals.len();
        // The name, and each part read below it, outermost last.
        let mut parts: Vec<&'a syn::Expr> = Vec::new();
        let mut at = read;
        let (name, span) = loop {
            match &at.kind {
                syn::ExprKind::Name(name) => break (name.as_str(), at.span),
                syn::ExprKind::Field { of, .. } | syn::ExprKind::Index { of, .. } => {
                    parts.push(at);
                    at = of;
                }
                // The reader reads nothing else here.
                _ => return None,
            }
        };
        self.meter.charge(parts.len());
        // A route of the `routes` table is no member of the root, and is
        // expected as one of the root's routes is.
        let table_route = self.table.as_ref().is_some_and(|table| table.by_name.contains_key(name));
        let held = match self.find(cx, name, Space::Value) {
            Found::Nothing if table_route => {
                let message = format!("`{name}` is a route, and `{} {}` reads a `{}` or a `{}` of the root", words::EXPECT, words::STATE, words::STATE, words::DERIVE);
                let expect_route = format!("{} {} {name}", words::EXPECT, words::ROUTE);
                let fix = Remedy::written(Written::ExpectStateRoute, format!("Write `{expect_route}` to expect that `{name}` is the route on top."));
                let mut found = Raised::new(file, span, ids::NAME_WRONG_ROLE, message, fix);
                found.write = Some(Edit { at: line, text: expect_route });
                self.raise(found);
                return None;
            }
            Found::Member(Member::State(index)) => {
                self.record_ref_in_scope(
                    file,
                    cx.names(),
                    span,
                    crate::refs::SymbolId::State { component: ComponentId(root), index },
                    crate::refs::RefKind::StoryRef,
                    Some(name),
                );
                Held::State(index)
            }
            Found::Member(Member::Derive(index)) => {
                self.record_ref_in_scope(
                    file,
                    cx.names(),
                    span,
                    crate::refs::SymbolId::Derive { component: ComponentId(root), index },
                    crate::refs::RefKind::StoryRef,
                    Some(name),
                );
                Held::Derive(index)
            }
            Found::Member(Member::Mutation(index)) => {
                self.record_ref_in_scope(
                    file,
                    cx.names(),
                    span,
                    crate::refs::SymbolId::Mutation { component: ComponentId(root), index },
                    crate::refs::RefKind::StoryRef,
                    Some(name),
                );
                Held::Mutation(index)
            }
            // A count is no answer the root holds: it is read where the
            // program reads it.
            Found::Member(Member::Read(index)) if !self.is_count_read(root, index) => {
                self.record_ref_in_scope(
                    file,
                    cx.names(),
                    span,
                    crate::refs::SymbolId::Resource { component: ComponentId(root), index },
                    crate::refs::RefKind::StoryRef,
                    Some(name),
                );
                Held::Read(index)
            }
            Found::Item(Item::Broken) => return None,
            Found::Nothing if self.word(cx, name).is_none() => {
                let answer = |checker: &mut Self| {
                    let message = format!("the root has no `{}`, `{}` or `{}` named `{name}`", words::STATE, words::DERIVE, words::MUTATION);
                    Unknown::Near(message, checker.unknown_remedy(cx, Takes::Held, name))
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| Verdict::of(checker.held_role(near, found, root));
                self.unknown_name(cx, span, name, &[Reads::Name(Takes::Held)], answer, verdict, Self::held_listed);
                return None;
            }
            found => {
                self.refuse_verdict(cx, span, name, found, Verdict::of(self.held_role(name, found, root)));
                return None;
            }
        };
        let info = self.components.get(root)?;
        let (ty, declared) = match held {
            Held::State(index) => (info.state_types.get(index).cloned().flatten(), info.state_syntax.get(index).copied().map(|state| &state.name)),
            Held::Derive(index) => (info.derive_types.get(index).cloned().flatten(), info.derive_syntax.get(index).copied().map(|derive| &derive.name)),
            Held::Mutation(index) => (
                info.mutations.get(index).map(|held| held.ty.clone()).filter(|ty| !is_poison(ty)).map(super::types::optional),
                info.mutation_syntax.get(index).copied().map(|mutation| &mutation.name),
            ),
            // A read reads as its answer, the type's empty value before one
            // lands.
            Held::Read(index) => (
                info.read_types.get(index).filter(|ty| !is_poison(ty)).map(|answer| super::types::read_value(answer).ty),
                info.read_syntax.get(index).copied().map(|asked| &asked.name),
            ),
        };
        let (mut ty, declared) = (ty?, declared?);
        let mut path = Vec::new();
        for part in self.meter.each(parts.iter().rev()) {
            // A value that may be `none` is read through.
            let here = bare(&ty).clone();
            if is_poison(&here) {
                return None;
            }
            match &part.kind {
                syn::ExprKind::Field { of, name: field, .. } => {
                    let Ty::Shape(shape) = here else {
                        let of = held_spelled(of);
                        let shown = self.show(&here);
                        let message = format!("`{of}` is {} `{shown}`, which has no fields", super::article(&shown));
                        let fix = Remedy::written(
                            Written::ExpectStateNoField,
                            format!("Read `.{}` of a shape; expect `{of}` whole: `{} {} {of} == …`.", field.text, words::EXPECT, words::STATE),
                        );
                        self.refuse(file, field.span, ids::TYPE_MISMATCH, message, fix);
                        return None;
                    };
                    let index = self.shapes.get(shape.0).and_then(|info| info.by_name.get(field.text.as_str())).copied();
                    let Some(index) = index else {
                        if self.incomplete_shape(shape.0) {
                            return None;
                        }
                        let message = format!("`{}` has no field `{}`", self.show(&Ty::Shape(shape)), field.text);
                        let pick = self.pick(&field.text, |visit| self.fields_of(shape.0, visit));
                        let fix = self.unknown_field_fix(shape, &field.text);
                        self.not_in_set(file, field.span, field.span, ids::SHAPE_UNKNOWN_FIELD, message, pick, fix, |checker| checker.fields_listed(shape.0));
                        return None;
                    };
                    self.record_ref(
                        file,
                        field.span,
                        crate::refs::SymbolId::ShapeField { shape, index },
                        crate::refs::RefKind::StoryRef,
                        None,
                    );
                    ty = self.shapes.get(shape.0).and_then(|info| info.fields.get(index)).map_or_else(poison, |declared| declared.ty.clone());
                    self.meter.charge(field.text.len());
                    path.push(HeldPart::Field { index, name: field.text.clone() });
                }
                syn::ExprKind::Index { of, index, .. } => match here {
                    Ty::Map { key: Key::Enum(enumeration), value } => {
                        let key = self.value(cx, index, &Ty::Enum(enumeration), Expected::by(Plain::MapKey));
                        if is_poison(&key.ty) || self.refusals.len() > before {
                            return None;
                        }
                        let ExprKind::Read(Read::Value { value: at, .. }) = key.kind else {
                            let first = self.written_members(enumeration).first().and_then(|first| words::quoted(first)).unwrap_or_else(|| words::REST.to_string());
                            let of = held_spelled(of);
                            let message = format!("a key of `{of}` is written out, as a value of its enum");
                            let fix = Remedy::written(Written::ExpectStateKey, format!("Write the key as a value of the enum, quoted: `{of}[{first}]`."));
                            self.refuse(file, index.span, ids::TEST_VALUE_NOT_FIXED, message, fix);
                            return None;
                        };
                        let name = self.member_at(enumeration, at).cloned().unwrap_or_default();
                        self.meter.charge(name.len());
                        let Some(field) = self.key_field(enumeration, at) else {
                            return None;
                        };
                        path.push(HeldPart::Key { index: field, name });
                        ty = *value;
                    }
                    Ty::List(element) => {
                        let item = self.value(cx, index, &Ty::Number, Expected::by(Plain::ListIndex));
                        if is_poison(&item.ty) || self.refusals.len() > before {
                            return None;
                        }
                        let at = match item.kind {
                            ExprKind::Number(at) if at >= 0.0 && at.fract() == 0.0 && at <= f64::from(u32::MAX) => u32::try_from(at as u64).ok(),
                            _ => None,
                        };
                        let Some(at) = at else {
                            let of = held_spelled(of);
                            let message = format!("an item of `{of}` is read at its place, a whole number from 0, written out");
                            let fix = Remedy::written(Written::ExpectStateItem, format!("Read the item at its place written as a whole number: `{of}[0]` is the first."));
                            self.refuse(file, index.span, ids::TEST_VALUE_NOT_FIXED, message, fix);
                            return None;
                        };
                        path.push(HeldPart::Item(at));
                        ty = *element;
                    }
                    other => {
                        let of = held_spelled(of);
                        let shown = self.show(&other);
                        let message = format!("`{of}` is {} `{shown}`, and `[ ]` reads a list or a map", super::article(&shown));
                        let fix = Remedy::written(
                            Written::ExpectStateNotIndexable,
                            format!("Read `[ ]` of a list or a map; expect `{of}` whole: `{} {} {of} == …`.", words::EXPECT, words::STATE),
                        );
                        self.refuse(file, index.span, ids::TYPE_MISMATCH, message, fix);
                        return None;
                    }
                },
                _ => return None,
            }
        }
        if is_poison(&ty) {
            return None;
        }
        self.meter.charge(name.len());
        Some((HeldRead { held, name: name.to_string(), path, ty }, declared))
    }
}

/// Whether Play's `Slot::empty` (`browser-host/src/nux_show.rs`) can synthesize a
/// default value for a field of a client `source` shape without failing `PlayWorld`.
fn person_client_slot_compatible(ty: &Ty) -> bool {
    matches!(ty, Ty::Boolean | Ty::Number | Ty::Text | Ty::Enum(_) | Ty::Optional(_))
}

/// What a `given` of `read`, typed, sets when it is not one key of what a
/// host's call answers ([`Checker::host_key`]).
enum GivenRow {
    /// The host's row, and the key of it when the read names one.
    Set(Expr, Option<GivenKey>),
    /// No host answers it: the row read (the map, for a key of one that
    /// is not keyed by an enum), and whether the read is of it whole.
    NotAnswered(Expr, bool),
    /// One key of a map, not written as a value of its enum, there.
    KeyNotWritten(Span),
}

/// The one rule of what a `given` of `read` sets, past
/// [`Checker::host_key`]: a host's row whole, one key, written as a value
/// of its enum, of one that is a map keyed by an enum, or a field of a
/// resource typed by a shape, and any fields below it.
/// Whether a test's first step is `call`: a test of a send's steps.
fn starts_with_call(test: &syn::Test) -> bool {
    matches!(test.steps.first().map(|step| &step.does), Some(syn::Does::Call { .. }))
}

/// The kinds of line that set what a test starts with of what the
/// person's device gives the Experience, each written at most once before
/// Which part of `nux/app`'s `device` a `given` tried to set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeviceRead {
    Connection,
    ReducedMotion,
}

/// Which setting a line gives, for refusing two of a kind at the top of
/// a test file or before a test's first step: `size`, `text-size`, and a
/// `prefer` of each name (`prefers-color-scheme`, `prefers-reduced-motion`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    Size,
    Scheme,
    Motion,
    TextSize,
}

impl Setting {
    /// The kind as written, as a refusal names it: `size`, `text-size`,
    /// `prefer prefers-color-scheme`, `prefer prefers-reduced-motion`.
    fn spelled(self) -> String {
        match self {
            Setting::Size => words::SIZE.to_string(),
            Setting::Scheme => format!("{} {}", words::PREFER, words::PREFERS_COLOR_SCHEME),
            Setting::Motion => format!("{} {}", words::PREFER, words::PREFERS_REDUCED_MOTION),
            Setting::TextSize => words::TEXT_SIZE.to_string(),
        }
    }
}

/// The kind of line a step is, when it sets what a test starts with.
fn setting(does: &syn::Does) -> Option<Setting> {
    match does {
        syn::Does::Size { .. } => Some(Setting::Size),
        syn::Does::Prefer(syn::Preference::Scheme { .. }) => Some(Setting::Scheme),
        syn::Does::Prefer(syn::Preference::Motion { .. }) => Some(Setting::Motion),
        syn::Does::TextSize(_) => Some(Setting::TextSize),
        _ => None,
    }
}

/// The word such a line starts with, where a refusal of the line is.
fn setting_word(does: &syn::Does) -> &'static str {
    match does {
        syn::Does::Prefer(_) => words::PREFER,
        syn::Does::TextSize(_) => words::TEXT_SIZE,
        _ => words::SIZE,
    }
}

/// `settings` with what such a line sets in place of what they held.
fn set_into(settings: &mut TestSettings, does: &syn::Does) {
    match *does {
        syn::Does::Size { width, height } => settings.size = Some((width, height)),
        syn::Does::Prefer(syn::Preference::Scheme { dark }) => settings.dark = Some(dark),
        syn::Does::Prefer(syn::Preference::Motion { reduce }) => settings.reduce_motion = Some(reduce),
        syn::Does::TextSize(size) => settings.text_size = Some(size),
        _ => {}
    }
}

/// The folder a path is in, by its path from the Experience's folder:
/// empty for one at its top.
fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// The word a declaration at the top of a file starts with.
fn declared_word(declaration: &syn::Declaration) -> &'static str {
    match declaration {
        syn::Declaration::Component(_) => words::COMPONENT,
        syn::Declaration::Shape(_) => words::SHAPE,
        syn::Declaration::Enum(_) => words::ENUM,
        syn::Declaration::TypeAlias(_) => words::TYPE,
        syn::Declaration::Resource(_) => words::RESOURCE,
        syn::Declaration::Send(_) => words::SEND,
        syn::Declaration::Function(_) => words::FN,
        syn::Declaration::Operation(_) => words::OPERATION,
        syn::Declaration::Derive(_) => words::DERIVE,
        syn::Declaration::Style(_) => words::STYLE,
        syn::Declaration::Theme(_) => words::THEME,
        syn::Declaration::Font(_) => words::FONT,
        syn::Declaration::Keyframes(_) => words::KEYFRAMES,
        syn::Declaration::Haptic(_) => words::HAPTIC,
        syn::Declaration::Event(_) => words::EVENT,
        syn::Declaration::Tag(_) => words::TAG,
    }
}

fn given_row(read: Expr) -> GivenRow {
    let span = read.span;
    let (row, key) = match read.kind {
        ExprKind::Index { of, index } => {
            if !matches!(bare(&of.ty), Ty::Map { key: Key::Enum(_), .. }) {
                return GivenRow::NotAnswered(*of, false);
            }
            let ExprKind::Read(Read::Value { value: key, .. }) = index.kind else {
                return GivenRow::KeyNotWritten(index.span);
            };
            (*of, Some(GivenKey { key: Some(key), fields: Vec::new() }))
        }
        // One field of a resource typed by a shape, and any fields below
        // it, each by its position, outermost first.
        kind @ ExprKind::Field { field: Field::Shape { .. }, .. } if shape_fields_of_resource(&kind) => {
            let mut fields = Vec::new();
            let mut row = Expr { span, ty: read.ty, kind };
            while let ExprKind::Field { of, field: Field::Shape { index, .. } } = row.kind { // unmetered: as deep as the resource's type nests
                fields.push(index);
                row = *of;
            }
            fields.reverse();
            (row, Some(GivenKey { key: None, fields }))
        }
        kind => (Expr { span, ty: read.ty, kind }, None),
    };
    if !answered(&row) {
        let whole = key.is_none();
        return GivenRow::NotAnswered(row, whole);
    }
    GivenRow::Set(row, key)
}

/// A read of the root, `headline`, or one field of a shape below it,
/// `headline.title`: the read's position and each field's, outermost
/// first. None for any other read.
fn held_row(read: &Expr) -> Option<(usize, Vec<usize>)> {
    let mut fields = Vec::new();
    let mut at = read;
    while let ExprKind::Field { of, field: Field::Shape { index, .. } } = &at.kind { // unmetered: as deep as the read's type nests
        fields.push(*index);
        at = of;
    }
    let ExprKind::Read(Read::Asked(index)) = at.kind else { return None };
    fields.reverse();
    Some((index, fields))
}

/// The read of the root a [`held_row`] read is of, or a field of.
fn held_base(read: Expr) -> Expr {
    match read.kind {
        ExprKind::Field { of, .. } => held_base(*of),
        kind => Expr { span: read.span, ty: read.ty, kind },
    }
}

/// Whether `kind` is a field of a shape, read down fields of shapes
/// alone, of a resource: `net.online`.
fn shape_fields_of_resource(kind: &ExprKind) -> bool {
    let mut kind = kind;
    while let ExprKind::Field { of, field: Field::Shape { .. } } = kind { // unmetered: as deep as the resource's type nests
        kind = &of.kind;
    }
    matches!(kind, ExprKind::Read(Read::Resource(_)))
}

/// Whether a read is what a host answers as one row of the plan: a
/// resource read whole.
fn answered(read: &Expr) -> bool {
    matches!(read.kind, ExprKind::Read(Read::Resource(_)))
}

/// Where a line of `expect sent` or `expect called` reached
/// ([`Checker::within_sent`]): the type it compares with, where that is
/// declared and how it is spelled, and, within a parameter with no type,
/// each type the field has in a shape the calls hand.
struct Within<'a> {
    want: Ty,
    owner_file: usize,
    written: &'a syn::Name,
    reached: String,
    stated: Vec<Ty>,
}

/// A value compared within a parameter with no type
/// ([`Checker::stated_written`]).
enum StatedWritten {
    /// As written, and the shape it is when it is a shape written out.
    Written(AsWritten, Option<ShapeId>),
    /// A value that is not written out, checked; `whole` when it is the
    /// whole value compared and not an item within it.
    Unfixed { value: Expr, whole: bool },
    /// Refused where it is written.
    Broken,
}

/// What no shape a parameter with no type is handed can be
/// ([`Checker::handed_unknown`]).
#[derive(Clone, Copy)]
enum Unhanded<'a> {
    /// A field named within it.
    Field(&'a syn::Name),
    /// The whole parameter compared with this shape, written at `at`.
    Shape { at: Span, shape: ShapeId },
}

/// What [`Checker::host_key`] read.
enum HostKeyRead {
    Keyed(HostKey),
    /// It was that form, and was refused.
    Refused,
    /// It was not that form.
    Other,
}

/// The name of the enum value a key is written as, `annual` in
/// `prices["annual"]`.
fn key_name(checker: &Checker<'_>, key: &Expr) -> Option<String> {
    let ExprKind::Read(Read::Value { of, value }) = &key.kind else { return None };
    checker.member_at(*of, *value).cloned()
}

/// The line that shows `content`, written at `element`: its words when
/// they are written out. A line whose value was refused has none: the
/// refusal already says why.
fn text_line(element: Span, content: &Content, under: Vec<Under>, key: &'static str) -> TextLine {
    let words = match content {
        Content::Fixed(expr) => written_words(expr),
        Content::Bound(_) => None,
    };
    TextLine { element, words, under, key, paragraph: None }
}

/// The words of a `string` written out: quoted text, or a template with
/// no value in it.
fn written_words(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Text(text) => Some(text.clone()),
        ExprKind::Template(parts) => parts.iter().try_fold(String::new(), |mut words, part| match part { // unmetered: the parts of one value, charged when it was checked
            crate::checked::Part::Text(text) => {
                words.push_str(text);
                Some(words)
            }
            crate::checked::Part::Value(_) => None,
        }),
        _ => None,
    }
}

/// Which line compares a send's parameters ([`Checker::compared`]): `expect
/// sent`, `expect called`, or a top-level test's `call`, which gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comparing {
    Sent,
    Called,
    Call,
    /// A test's `event` step, which gives the event's values.
    Event,
}

/// A verb with its first letter upper case, to start a remedy.
fn capitalized(verb: &str) -> String {
    let mut letters = verb.chars(); // unmetered: one word
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// What a call of `nuxie/person`'s `count` written in a test or a read
/// counts, as written: the name, written out, and the span, when one is
/// written out, by position or by name. `None` for a name not written
/// out.
fn count_words(arguments: &[syn::Argument]) -> Option<(&str, Option<(u32, syn::Unit)>)> {
    let [event_name, within_name] = crate::library::COUNT_PARAMETERS;
    let mut event = None;
    let mut within = None;
    for (at, argument) in arguments.iter().enumerate() { // unmetered: the call's arguments, charged by the caller
        if argument.spread.is_some() {
            return None;
        }
        let named = argument.name.as_ref().map(|name| name.text.as_str());
        let is_event = named.map_or(at == 0, |name| name == event_name);
        let is_within = named.map_or(at == 1, |name| name == within_name);
        match &argument.value.kind {
            syn::ExprKind::Text(text) if is_event => event = Some(text.as_str()),
            syn::ExprKind::Duration { count, unit } if is_within => within = Some((*count, *unit)),
            _ => return None,
        }
    }
    Some((event?, within))
}

/// Which trailing pacing words a step of a `take` accepts in addition
/// to `at=`, which every step of a `take` accepts.
#[derive(Debug, Clone, Copy)]
struct AllowedPacing {
    hold: bool,
    duration: bool,
    from: bool,
}

fn allowed_pacing(does: &syn::Does) -> AllowedPacing {
    match does {
        syn::Does::Tap { .. } | syn::Does::Press(_) => AllowedPacing { hold: true, duration: false, from: true },
        syn::Does::Swipe | syn::Does::SwipeBack | syn::Does::PullSheet { .. } | syn::Does::Type { .. } => {
            AllowedPacing { hold: false, duration: true, from: false }
        }
        syn::Does::SwipeElement { .. } | syn::Does::Flick { .. } | syn::Does::Scroll { .. } | syn::Does::ScrollTo { .. } | syn::Does::Drag { .. } => {
            AllowedPacing { hold: false, duration: true, from: true }
        }
        _ => AllowedPacing { hold: false, duration: false, from: false },
    }
}

fn step_kind_name(does: &syn::Does) -> &'static str {
    match does {
        syn::Does::Given { .. } => words::GIVEN,
        syn::Does::Provide(_) => words::PROVIDE,
        syn::Does::ClockTo(_) | syn::Does::ClockBy(_) => words::CLOCK,
        syn::Does::Heard { .. } => words::EVENT,
        syn::Does::Wait(_) => words::WAIT,
        syn::Does::Tap { .. } => words::TAP,
        syn::Does::Press(_) | syn::Does::PressKey(_) => words::PRESS,
        syn::Does::Focus(_) => words::FOCUS,
        syn::Does::Blur(_) => words::BLUR,
        syn::Does::Type { .. } => words::TYPE,
        syn::Does::Slide { .. } => words::SLIDE,
        syn::Does::Select { .. } => words::SELECT,
        syn::Does::Swipe => words::SWIPE,
        syn::Does::SwipeBack => "swipe back",
        syn::Does::SwipeElement { .. } => words::SWIPE,
        syn::Does::Flick { .. } => words::FLICK,
        syn::Does::Scroll { .. } | syn::Does::ScrollTo { .. } => words::SCROLL,
        syn::Does::Drag { .. } => words::DRAG,
        syn::Does::PullSheet { .. } => "pull sheet",
        syn::Does::Back => words::BACK,
        syn::Does::Navigate { .. } => words::NAVIGATE,
        syn::Does::AppCloses | syn::Does::AppOpens => words::APP,
        syn::Does::Offline => words::OFFLINE,
        syn::Does::Online => words::ONLINE,
        syn::Does::On(_) => words::ON,
        syn::Does::Answers { .. } => words::ANSWERS,
        syn::Does::Fails { .. } => words::FAILS,
        syn::Does::Call { .. } => words::CALL,
        syn::Does::Size { .. } => words::SIZE,
        syn::Does::Prefer(_) => words::PREFER,
        syn::Does::TextSize(_) => words::TEXT_SIZE,
        syn::Does::ExpectRoute(_)
        | syn::Does::ExpectOwed(_)
        | syn::Does::ExpectHeld(_)
        | syn::Does::ExpectEnded
        | syn::Does::ExpectState { .. }
        | syn::Does::ExpectStateIs { .. }
        | syn::Does::ExpectSaved { .. }
        | syn::Does::ExpectSavedIs { .. }
        | syn::Does::ExpectAsked { .. }
        | syn::Does::ExpectText { .. }
        | syn::Does::ExpectHas(_)
        | syn::Does::ExpectMissing(_)
        | syn::Does::ExpectSent { .. }
        | syn::Does::ExpectNotSent(_)
        | syn::Does::ExpectCalled { .. }
        | syn::Does::ExpectNotCalled(_)
        | syn::Does::ExpectHaptic { .. }
        | syn::Does::ExpectNotHaptic(_)
        | syn::Does::ExpectStatusBar(_)
        | syn::Does::ExpectHomeBar(_)
        | syn::Does::ExpectFocused(_) => words::EXPECT,
    }
}

fn pacing_duration_ms(length: syn::Duration) -> i64 {
    let count = i64::from(length.count);
    let unit = match length.unit {
        syn::Unit::Milliseconds => 1i64,
        syn::Unit::Seconds => 1_000,
        syn::Unit::Minutes => 60_000,
        syn::Unit::Hours => 3_600_000,
        syn::Unit::Days => 86_400_000,
    };
    count.saturating_mul(unit)
}
