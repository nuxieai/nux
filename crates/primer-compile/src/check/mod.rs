//! The checker: from the trees the reader builds for a set of files to a
//! [`Checked`] program, or the refusals that stop one.
//!
//! It works in phases, each over every file before the next starts, so no
//! declaration is checked again for each use of it:
//!
//! 1. Read every file handed in, and every shipped library a `use` names.
//!    What the reader refused is kept, and the checker runs on the rest.
//! 2. Declare: each file's names and each component's members.
//! 3. Bring in what each `use` names.
//! 4. Resolve every declared type: shapes, resources, sends,
//!    functions, props, states written with a type, what actions receive.
//!    Each goes through one function with its place ([`TypeAt`]), which
//!    holds what a type may be there: where a router and an entry may be,
//!    and that only a prop's own type is an action.
//! 5. Type the bodies of functions, then facts, then each component's
//!    states and derives, each in an order where what is read comes first.
//! 6. Check each component's actions, `on` lines and tasks, and
//!    work out where each root action may run (`flow`).
//! 7. Check each component's view (`view`): what it shows and what a tap
//!    on it runs, once every action is checked.
//! 8. Check the tests (`test`), the root's and its test files', once
//!    every view is: each step resolved by the functions that resolve the
//!    rest of the program.
//!
//! The libraries' own declarations are checked by the same rules as the
//! program's. One rule names what a library declares: a test sets
//! `nux/app`'s `device` only with the steps `offline` and `online`
//! ([`crate::library::CONNECTION`], `test.given_connection`).
//!
//! **Names.** Two namespaces, told apart by where a name is written: types,
//! and values and lines ([`names`]). In each, the words of the language
//! mean themselves, and nothing that lives there may be named one
//! (`name.reserved`), so no word is in any scope and none can be hidden. A
//! place that takes a word matches the word; a place that takes a declared
//! name asks one resolver ([`Checker::find`]), which holds declared names
//! only, walking one chain of scopes from the place: what an action or
//! function receives, the component's own names, then the file's names. A
//! value of an enum is quoted text, never a name. Each place takes the kinds it takes
//! and refuses any other where the name is written. What is in reach is
//! set by a [`Site`], and a site in a component carries that component, so
//! no lookup there can leave its names out ([`scope`]).
//!
//! **A `use` a file lacks.** Where nothing in reach is named so, every
//! place that reads a name asks one rule ([`Checker::lacked`]) before it
//! gives its own answer: a name another file or a shipped library declares
//! at its top is refused as lacked (`use.missing`), once for each word a
//! file lacks, at its read earliest in the file's text, with the one `use`
//! line that brings it in when exactly one declaration fits ([`lacks`]).
//!
//! **Bounded.** The checker walks only trees the reader built, which the
//! reader bounds ([`crate::limits`]), and the types it builds from them,
//! whose deepest value is never more than [`MAX_VALUE_DEPTH`] levels deep
//! (`limit.type_nesting`, counted as the machine counts a value,
//! [`types::depth`]): a type is checked against it where it is built (a
//! declared type at each level, `nested`; a shape at its declaration,
//! [`Checker::shape_depths`]; every expression, [`Checker::used`]), since a
//! type worked out from a value can grow along a chain of declarations. Nothing
//! else the checker builds is copied from one declaration into another: a
//! value reads another by its position, never by a copy of its tree. A
//! chain the program can make as long as it likes (derives that read each
//! other, facts, functions that call each other, actions that run or bind
//! each other, shapes that hold each other) is walked by [`graph::walk`],
//! which keeps its own stack. A `use` reads only the other file's own
//! declarations, never what it brings in, and files that bring names in
//! from each other in a circle are refused (`use.circle`): the files and
//! their `use`s are a graph walked once ([`Checker::circles`]).
//!
//! **A function.** The same files give the same result every time, in
//! whatever order they are handed in: they are read in the order of
//! their paths ([`in_path_order`]), and each is named by its place in
//! that order. A hash map is only ever looked up: nothing walks one, so
//! the order it holds its keys in decides nothing. Every walk is over
//! files in path order, and declarations, uses, values or arguments in
//! the order written. What is shown of the refusals is decided by one
//! function ([`shown`]) from what each says, never from the order found.
//!
//! **Linear.** Every name is found in a map built once; every declaration
//! is typed once, and each use reads the type it was given. Some checks
//! cost the product of two counts however they are written: a row of the
//! stack gives every prop of the component it shows, a shape written out
//! gives every field, a line that runs an action is checked against each
//! state that action writes, and a file that imports an enum has each of
//! its values in reach. Those, and every other loop, are paid for from one
//! work budget, a fixed number of units for each byte read ([`meter`]):
//! when it is spent the check stops, keeps what it refused so far, and
//! adds one refusal, `limit.work`. So the checker's work and memory are linear in
//! the text it reads, whatever the program holds. Refusals are found,
//! and what is listed of them picked out in linear time ([`shown`]). A
//! refusal names its file by position until then, and only those listed
//! are written out with the file's path, which the budget counts as
//! bytes read.

mod animator;
mod capabilities;
mod expected;
mod expr;
mod flow;
mod gradient;
mod graph;
mod headings;
mod lacks;
mod look;
pub(crate) mod media;
mod motion;
pub(crate) mod meter;
mod names;
mod near;
pub(crate) mod operations;
mod overrides;
mod recording;
mod router;
mod rules;
mod scope;
mod filter;
mod shadow;
mod steps;
mod svg;
mod symbol;
mod tags;
mod test;
pub(crate) mod types;
mod view;

pub(crate) use look::{
    StoredMove, expand_collapsed_shorthands, fill_unset_shown, held as held_number,
    raw_border_widths_before_fold, resolve_borders_and_shorthands, select_face, stored_move,
};

use std::cell::Cell;
use crate::hashed::{HashMap, HashSet};

use crate::checked::{self as out, Checked, ComponentId, EnumId, FactId, FieldDecl, FileId, Key, ShapeId, StepsOf, Ty};
use crate::library::library;
use crate::limits::{MAX_PATH_BYTES, WORK_FLOOR, WORK_PER_BYTE};
use primer_plan::limits::MAX_VALUE_DEPTH;
use crate::read::read;
use crate::refusals::{self as ids, Kind, Raised, Refused, Remedy, Seen, Stage, WHOLE_FILE, Written, shown};
use crate::syntax::{self as syn, Pos, Side, Span};
use crate::words;
use expected::{Expected, Set};
use expr::{Found, Space};
use graph::Edge;
use meter::{Meter, WorkPhase};
pub use meter::Work;
use names::{Declares, TypeWord, type_word};
pub use near::near;
pub use names::{reserved_for_answered_sends, reserved_for_any, reserved_for_types};
use router::{Handed, holds_entry};
use scope::{Cx, Given, Site};
use types::{Use, depth, entry_measure, is_poison, may_hold_action, optional, poison, router_measure};

/// Checks a program: `files` are the files handed in, each a path and its
/// text, and `root` is the path of the file whose first component is the
/// program. A path may end in `.pr` or leave it out; a `use` leaves it out.
/// A `use` of a path that starts `nuxie/` reads a library the compiler
/// ships ([`crate::library`]); any other path names a file handed in.
///
/// Gives the checked program, or the refusals, what is listed of them
/// and what is counted decided by [`shown`], with the furthest stage that
/// ran ([`Refused`]). Both are the same for every order the files are
/// handed in. The checker runs on what the reader could
/// read, and what each refuses is kept together. A line the reader refused
/// leaves its mark ([`syn::Broken`], and its place): a name it declares is
/// broken, so no read of it is refused again, and every block it may have
/// belonged to is incomplete ([`syn::File::left`]). Nothing the checker
/// would refuse inside an incomplete member, test or declaration at the
/// top of a file is said ([`held`]), nor anything concluded about another
/// from what that line would have given ([`Checker::incomplete`]). No
/// place the reader refused is refused again. Nothing is checked when the
/// root file was refused as a whole, or which of its components is the
/// program is not known ([`checkable`]): then only what the reader refused
/// is reported.
///
/// It never panics, and its work is bounded as the module says.
pub fn check(files: &[(&str, &str)], root: &str) -> Result<Checked, Refused> {
    check_with_work_in(files, &[], &[], root).0
}

/// [`check`], with the folder's other files handed in beside the source
/// files ([`crate::Asset`]): the files an `image` shows; and the drawings
/// of the icons a `symbol` may name ([`crate::Drawing`]). What is refused
/// is the same for every order the rows and the drawings are handed in.
pub fn check_in(files: &[(&str, &str)], assets: &[crate::Asset<'_>], drawings: &[crate::Drawing<'_>], root: &str) -> Result<Checked, Refused> {
    check_with_work_in(files, assets, drawings, root).0
}

/// [`check_in`], with chosen generated media pictures handed in beside the
/// folder's files ([`crate::ResolvedMedia`]).
pub fn check_in_with_media(
    files: &[(&str, &str)],
    assets: &[crate::Asset<'_>],
    drawings: &[crate::Drawing<'_>],
    media: &[crate::ResolvedMedia<'_>],
    root: &str,
) -> Result<Checked, Refused> {
    check_with_work_in_media(files, assets, drawings, media, root).0
}

/// Options controlling [`check_with_options`] and [`check_with_work_options`].
#[derive(Debug, Clone, Copy)]
pub struct CheckOptions<'a> {
    pub assets: &'a [crate::Asset<'a>],
    pub drawings: &'a [crate::Drawing<'a>],
    pub media: &'a [crate::ResolvedMedia<'a>],
    pub external: crate::ExternalPackages<'a>,
    /// Closed data-driven catalog specification governing standalone mode,
    /// library admission, capability enforcement, and trusted host escape hatches.
    pub catalog: crate::CatalogSpec<'a>,
    /// Structural admission budget (`Mobile`, `Desktop`, `WorkspaceTool`).
    pub budget: primer_plan::AdmissionBudget,
    /// Trusted host-only escape hatches (`hatch=`, `data-*`, and `[modules]`
    /// custom tags). Ignored unless `catalog.allows_host_features()` is `true`.
    pub host_features: crate::HostFeatures<'a>,
    /// Declared deployment targets from `nux.toml` `[app].targets`
    /// (e.g. `["ios:apple_app_store"]`). Empty when omitted/unspecified.
    pub targets: &'a [&'a str],
    /// Explicitly declared capability allowlist from `[capabilities].required`
    /// in `nux.toml`. When `Some`, or when `catalog.require_declared_capabilities`
    /// is `true`, every derived capability must appear in this list.
    pub declared_capabilities: Option<&'a [&'a str]>,
    /// Whether to run post-refusal autofix edit verification trials (`edits_tried` /
    /// `edits_hold`). Defaults to `true`. Preview and map-only checks set `false` to
    /// avoid up to `1 + N` extra full-program checks on refused sources.
    pub verify_edits: bool,
    /// When `true`, an empty-starter root file paired with sibling `.pr` files declaring
    /// components synthesizes a non-drawing `$preview_root` component so sibling screens
    /// compile cleanly while the agent is still writing them before wiring `main.pr`.
    /// Defaults to `false`.
    pub preview_empty_root: bool,
    /// When `true`, records every provably redundant `some(x)` wrapper inside a
    /// typed `option<T>` boundary that lifts plain values cleanly
    /// ([`Checked::redundant_somes`]) for compiler-checked codemods such as
    /// `unwrap-some-v1`. Defaults to `false`.
    pub collect_redundant_some: bool,
    /// When `Some(pkg_name)`, checks the handed-in folder as a standalone
    /// `[lib]` package named `pkg_name`: enforces library declaration rules
    /// (allowing UI/client declarations and `preview` blocks while refusing
    /// `routes`, `goal`, `test`, `take`, `person`, `needs server`, and
    /// `event server`), applies package import semantics (`./`, `../`, and
    /// `<pkg_name>/...`), requires no root component, and typechecks/compiles
    /// all `preview` blocks in the library.
    pub library_package: Option<&'a str>,
    /// Optional explicit `[exports]` map (`Some(&[(subpath, target_path)])` when
    /// `[exports]` was declared in `nux.toml`, `None` when omitted for implicit
    /// exports) used alongside `library_package` so standalone `[lib]`
    /// self-imports match consumer resolution.
    pub library_exports: Option<&'a [(&'a str, &'a str)]>,
    /// When `true`, collects a complete [`crate::refs::SymbolIndex`] on
    /// [`Checked::symbols`] for `nux callers` and `nux rename`. Defaults to `false`
    /// so ordinary compiles pay zero overhead.
    pub collect_refs: bool,
}

impl Default for CheckOptions<'_> {
    fn default() -> Self {
        Self {
            assets: &[],
            drawings: &[],
            media: &[],
            external: crate::ExternalPackages::default(),
            catalog: crate::CatalogSpec::HOSTED,
            budget: primer_plan::AdmissionBudget::Mobile,
            host_features: crate::HostFeatures::default(),
            targets: &[],
            declared_capabilities: None,
            verify_edits: true,
            preview_empty_root: false,
            collect_redundant_some: false,
            library_package: None,
            library_exports: None,
            collect_refs: false,
        }
    }
}

/// Internal check mode threaded through `check_once` and edit trials without
/// duplicating parameter lists.
#[derive(Debug, Clone, Copy)]
struct CheckMode<'a> {
    catalog: crate::CatalogSpec<'a>,
    budget: primer_plan::AdmissionBudget,
    allow_hatches: bool,
    allow_host_modules: bool,
    host_modules: &'a [&'a str],
    targets: &'a [&'a str],
    declared_capabilities: Option<&'a [&'a str]>,
    verify_edits: bool,
    preview_empty_root: bool,
    collect_redundant_some: bool,
    library_package: Option<&'a str>,
    library_exports: Option<&'a [(&'a str, &'a str)]>,
    collect_refs: bool,
}

impl Default for CheckMode<'_> {
    fn default() -> Self {
        Self {
            catalog: crate::CatalogSpec::HOSTED,
            budget: primer_plan::AdmissionBudget::Mobile,
            allow_hatches: false,
            allow_host_modules: false,
            host_modules: &[],
            targets: &[],
            declared_capabilities: None,
            verify_edits: true,
            preview_empty_root: false,
            collect_redundant_some: false,
            library_package: None,
            library_exports: None,
            collect_refs: false,
        }
    }
}

/// Checks a program with explicit [`CheckOptions`] (assets, drawings, media,
/// external packages, library catalog, admission budget, and host features).
pub fn check_with_options(files: &[(&str, &str)], options: CheckOptions<'_>, root: &str) -> Result<Checked, Refused> {
    check_with_work_options(files, options, root).0
}

/// [`check_with_options`], and the work it spent.
pub fn check_with_work_options(files: &[(&str, &str)], options: CheckOptions<'_>, root: &str) -> (Result<Checked, Refused>, Work) {
    let host_ok = options.catalog.allows_host_features();
    let allow_host_modules = host_ok && options.host_features.allow_host_modules;
    let mode = CheckMode {
        catalog: options.catalog,
        budget: options.budget,
        allow_hatches: host_ok && options.host_features.allow_hatches,
        allow_host_modules,
        host_modules: if allow_host_modules { options.host_features.host_modules } else { &[] },
        targets: options.targets,
        declared_capabilities: options.declared_capabilities,
        verify_edits: options.verify_edits,
        preview_empty_root: options.preview_empty_root,
        collect_redundant_some: options.collect_redundant_some,
        library_package: options.library_package,
        library_exports: options.library_exports,
        collect_refs: options.collect_refs,
    };
    check_with_work_in_mode(files, options.assets, options.drawings, options.media, options.external, mode, root)
}

/// [`check_in_with_media`], with external `.pr` declaration packages handed in
/// beside the folder's files ([`crate::ExternalPackages`]).
pub fn check_in_with_packages(
    files: &[(&str, &str)],
    assets: &[crate::Asset<'_>],
    drawings: &[crate::Drawing<'_>],
    media: &[crate::ResolvedMedia<'_>],
    external: crate::ExternalPackages<'_>,
    root: &str,
) -> Result<Checked, Refused> {
    check_with_work_in_packages(files, assets, drawings, media, external, root).0
}

/// [`check`], and the work it spent against its budget
/// ([`crate::limits::WORK_PER_BYTE`]), so a test can require that no
/// program takes more.
pub fn check_with_work(files: &[(&str, &str)], root: &str) -> (Result<Checked, Refused>, Work) {
    check_with_work_in(files, &[], &[], root)
}

/// [`check_in`], and the work it spent, as [`check_with_work`] gives it.
/// The work is the one check's: an edit tried by checking the program
/// again ([`edits_tried`]) spends its own.
pub fn check_with_work_in(files: &[(&str, &str)], assets: &[crate::Asset<'_>], drawings: &[crate::Drawing<'_>], root: &str) -> (Result<Checked, Refused>, Work) {
    check_with_work_in_mode(files, assets, drawings, &[], crate::ExternalPackages::default(), CheckMode::default(), root)
}

/// [`check_in_with_media`], and the work it spent.
pub fn check_with_work_in_media(
    files: &[(&str, &str)],
    assets: &[crate::Asset<'_>],
    drawings: &[crate::Drawing<'_>],
    media: &[crate::ResolvedMedia<'_>],
    root: &str,
) -> (Result<Checked, Refused>, Work) {
    check_with_work_in_mode(files, assets, drawings, media, crate::ExternalPackages::default(), CheckMode::default(), root)
}

/// [`check_in_with_packages`], and the work it spent.
pub fn check_with_work_in_packages(
    files: &[(&str, &str)],
    assets: &[crate::Asset<'_>],
    drawings: &[crate::Drawing<'_>],
    media: &[crate::ResolvedMedia<'_>],
    external: crate::ExternalPackages<'_>,
    root: &str,
) -> (Result<Checked, Refused>, Work) {
    check_with_work_in_mode(files, assets, drawings, media, external, CheckMode::default(), root)
}

fn check_with_work_in_mode<'a>(
    files: &[(&str, &str)],
    assets: &[crate::Asset<'a>],
    drawings: &[crate::Drawing<'_>],
    media: &[crate::ResolvedMedia<'_>],
    external: crate::ExternalPackages<'a>,
    mode: CheckMode<'_>,
    root: &str,
) -> (Result<Checked, Refused>, Work) {
    let (result, work, found) = check_once(files, assets, drawings, media, external, mode, root, false);
    match result {
        Err(mut refused) => {
            if mode.verify_edits {
                edits_tried(&mut refused, &found, files, assets, drawings, external, mode, root);
            } else {
                for refusal in &mut refused.refusals { // unmetered: the refusals listed, at most MAX_REFUSALS
                    if !unverified(refusal.id) {
                        refusal.write = None;
                    }
                }
            }
            (Err(refused), work)
        }
        checked => (checked, work),
    }
}

/// A refusal as it was raised, before what is listed is decided: its
/// file's path, its place and its id.
type Placed = (String, Span, &'static str);

/// Each refusal raised, as [`Placed`]: what a check of the program with an
/// edit in place is held to ([`edits_tried`]). Empty unless `tally`, or a
/// refusal carries an edit.
fn placed(refusals: &[Raised], sources: &[Source], root: &str, tally: bool) -> Vec<Placed> {
    if !tally && !refusals.iter().any(|raised| raised.write.is_some() && !unverified(raised.kind.id)) { // unmetered: one for each refusal raised, each charged as it was raised
        return Vec::new();
    }
    refusals.iter().map(|raised| (sources.get(raised.file).map_or(root, |source| source.path.as_str()).to_string(), raised.at, raised.kind.id)).collect() // unmetered: one for each refusal raised, each charged as it was raised
}

/// Refusal ids whose edits are not held to the whole-program trial
/// ([`edits_tried`]):
/// - `use.missing`, `name.unknown`, `type.unknown`
///   ([`near::is_name_resolution_edit`]): resolving an unimported or
///   misspelled name/type intentionally un-poisons the site and lets the
///   checker report a second mistake beneath or around it (missing
///   arguments, type mismatches, wrong send answers).
/// - `syntax.bad_indent`: a whole-file tabs-to-spaces re-indentation edit
///   already judged by the reader (`read::spaced_edit` and `read::Judge`);
///   its span crosses unrelated lines between the first and last tabbed
///   line, and fixing indentation intentionally exposes checker refusals on
///   lines the reader previously skipped.
fn unverified(id: &str) -> bool {
    near::is_name_resolution_edit(id) || id == ids::SYNTAX_BAD_INDENT.id
}

/// Every listed refusal's edit is kept only where [`edits_hold`] says it
/// holds (except the ids in [`unverified`]); an edit dropped leaves its
/// refusal its fix. Nothing is tried once the work ran out.
fn edits_tried<'a>(
    refused: &mut Refused,
    found: &[Placed],
    files: &[(&str, &str)],
    assets: &[crate::Asset<'a>],
    drawings: &[crate::Drawing<'_>],
    external: crate::ExternalPackages<'a>,
    mode: CheckMode<'_>,
    root: &str,
) {
    if refused.ran_out {
        return;
    }
    let at: Vec<usize> = refused
        .refusals
        .iter() // unmetered: the refusals listed, at most MAX_REFUSALS
        .enumerate()
        .filter(|(_, refusal)| refusal.write.is_some() && !unverified(refusal.id))
        .map(|(at, _)| at)
        .collect();
    if at.is_empty() {
        return;
    }
    let edits: Vec<(&ids::Refusal, &ids::Edit)> = at.iter().filter_map(|at| refused.refusals.get(*at)).filter_map(|refusal| Some((refusal, refusal.write.as_ref()?))).collect(); // unmetered: as above
    let hold = edits_hold(&edits, found, files, assets, drawings, external, mode, root);
    for (at, holds) in at.iter().zip(hold) { // unmetered: as above
        if let Some(refusal) = refused.refusals.get_mut(*at).filter(|_| !holds) {
            refusal.write = None;
        }
    }
}

/// Which of `edits`, each the edit a listed refusal of the program `files`
/// carries, holds: the promise of every edit offered is that it removes
/// the refusal it is attached to and never produces a wrong program. An
/// edit holds when the program checked again by this same check
/// ([`check_once`]), with it in place, is refused nothing that the program
/// was not refused already (`found`), the refusals the edits put in place
/// are attached to aside.
///
/// All of them are put in place together first, in one more check; when
/// that holds, each holds. Otherwise, or where they cannot be put in place
/// together, each is put in place alone, one check each. A check of an
/// edited program tries no edit of its own.
fn edits_hold<'a>(
    edits: &[(&ids::Refusal, &ids::Edit)],
    found: &[Placed],
    files: &[(&str, &str)],
    assets: &[crate::Asset<'a>],
    drawings: &[crate::Drawing<'_>],
    external: crate::ExternalPackages<'a>,
    mode: CheckMode<'_>,
    root: &str,
) -> Vec<bool> {
    let found: HashSet<(&str, Span, &str)> = found.iter().map(|(path, at, id)| (path.as_str(), *at, *id)).collect(); // unmetered: one for each refusal raised, each charged as it was raised
    let placed: Vec<Option<Moved<'_>>> = edits.iter().map(|(refusal, edit)| Moved::of(refusal, edit, files)).collect(); // unmetered: the edits tried
    let held = |tried: &[&Moved<'_>]| holds(tried, &found, files, assets, drawings, external, mode, root);
    if edits.len() > 1 {
        let all: Option<Vec<&Moved<'_>>> = placed.iter().map(Option::as_ref).collect(); // unmetered: the edits tried
        if all.is_some_and(|all| held(&all)) {
            return vec![true; edits.len()]; // unmetered: the edits tried
        }
    }
    placed.iter().map(|one| one.as_ref().is_some_and(|one| held(&[one]))).collect() // unmetered: the edits tried, one check each
}

/// How an edit moves positions that follow it in its file.
enum EditShape {
    /// One line replaced with one line: keeps the leading characters up to
    /// `past` unchanged and shifts later columns on that line back by `moved`.
    OneLine { past: u32, moved: i64 },
    /// Spans lines or writes a line break: `end_after` is the position
    /// right after `edit.text` in the edited text.
    MultiLine { end_after: Pos },
}

/// An edit to try, put in place as [`edits_hold`] says: the refusal it is
/// attached to, the file handed in that it edits, its text, and how
/// positions in the edited file map back to the original file.
struct Moved<'r> {
    refusal: &'r ids::Refusal,
    edit: &'r ids::Edit,
    /// The file handed in, by its place among `files`.
    handed: usize,
    shape: EditShape,
}

impl<'r> Moved<'r> {
    /// `edit`, of `refusal`, as it is put in place in `files`: `None` when
    /// no one file handed in is the refusal's, or when its span is not in
    /// that file's text.
    fn of(refusal: &'r ids::Refusal, edit: &'r ids::Edit, files: &[(&str, &str)]) -> Option<Self> {
        let stem = |path: &str| path.strip_suffix(words::SOURCE_EXTENSION).unwrap_or(path).to_string();
        let mut named = files.iter().enumerate().filter(|(_, (path, _))| stem(path) == refusal.file); // unmetered: the files handed in, once for each edit tried
        let (Some((handed, (_, text))), None) = (named.next(), named.next()) else { return None };
        let was = crate::read::offsets(text, edit).and_then(|(start, end)| text.get(start..end))?;
        let shape = if edit.at.start.line == edit.at.end.line && !edit.text.contains('\n') {
            let kept = was.chars().zip(edit.text.chars()).take_while(|(was, now)| was == now).count(); // unmetered: one line's text
            let moved = i64::try_from(was.chars().count()).ok()?.checked_sub(i64::try_from(edit.text.chars().count()).ok()?)?; // unmetered: as above
            let past = edit.at.start.column.checked_add(u32::try_from(kept).ok()?)?;
            EditShape::OneLine { past, moved }
        } else {
            let new_lines = u32::try_from(edit.text.bytes().filter(|&b| b == b'\n').count()).ok()?; // unmetered: one edit's text
            let tail = u32::try_from(edit.text.rsplit('\n').next().unwrap_or("").chars().count()).ok()?; // unmetered: one line's text
            let end_after = if new_lines == 0 {
                Pos::new(edit.at.start.line, edit.at.start.column.checked_add(tail)?)
            } else {
                Pos::new(edit.at.start.line.checked_add(new_lines)?, 1u32.checked_add(tail)?)
            };
            EditShape::MultiLine { end_after }
        };
        Some(Self { refusal, edit, handed, shape })
    }

    /// Whether it and `other` are in one file and the text one replaces
    /// meets the other's.
    fn meets(&self, other: &Self) -> bool {
        let (one, two) = (self.edit.at, other.edit.at);
        self.handed == other.handed && one.start <= two.end && two.start <= one.end
    }

    /// Maps `pos` from the file with this edit applied back to the file
    /// without it. `is_end` distinguishes an exclusive span end right at
    /// an edit's start from a span start inside newly inserted text.
    fn back_pos(&self, pos: Pos, is_end: bool) -> Option<Pos> {
        match self.shape {
            EditShape::OneLine { past, moved } => {
                if pos.line != self.edit.at.start.line {
                    return Some(pos);
                }
                if self.edit.at.start == self.edit.at.end {
                    if pos.column < self.edit.at.start.column || (is_end && pos.column == self.edit.at.start.column) {
                        return Some(pos);
                    }
                    let end_col = u32::try_from(i64::from(self.edit.at.start.column).checked_sub(moved)?).ok()?;
                    if pos.column < end_col {
                        return None;
                    }
                    return Some(Pos::new(pos.line, u32::try_from(i64::from(pos.column).checked_add(moved)?).ok()?));
                }
                if pos.column < past || (is_end && pos.column == past) {
                    return Some(pos);
                }
                Some(Pos::new(pos.line, u32::try_from(i64::from(pos.column).checked_add(moved)?).ok()?))
            }
            EditShape::MultiLine { end_after } => {
                if pos < self.edit.at.start || (is_end && pos == self.edit.at.start) {
                    return Some(pos);
                }
                if pos < end_after {
                    return None;
                }
                if pos.line == end_after.line {
                    let delta = i64::from(self.edit.at.end.column).checked_sub(i64::from(end_after.column))?;
                    let column = u32::try_from(i64::from(pos.column).checked_add(delta)?).ok()?;
                    Some(Pos::new(self.edit.at.end.line, column))
                } else {
                    let delta = i64::from(self.edit.at.end.line).checked_sub(i64::from(end_after.line))?;
                    let line = u32::try_from(i64::from(pos.line).checked_add(delta)?).ok()?;
                    Some(Pos::new(line, pos.column))
                }
            }
        }
    }
}

/// Whether the program `files`, with every edit of `tried` put in place, is
/// refused nothing the program was not refused already (`found`), the
/// refusals of `tried` aside, each place the edited program is refused at
/// read back where it was before them. Edits that meet each other are not
/// put in place together.
fn holds<'a>(
    tried: &[&Moved<'_>],
    found: &HashSet<(&str, Span, &str)>,
    files: &[(&str, &str)],
    assets: &[crate::Asset<'a>],
    drawings: &[crate::Drawing<'_>],
    external: crate::ExternalPackages<'a>,
    mode: CheckMode<'_>,
    root: &str,
) -> bool {
    for (at, one) in tried.iter().enumerate() { // unmetered: the edits tried, each against those after it
        if tried.iter().skip(at.saturating_add(1)).any(|other| one.meets(other)) { // unmetered: as above
            return false;
        }
    }
    // Each file with its edits put in place from its end back, so each
    // edit's span is still the text it was written for.
    let mut order: Vec<&&Moved<'_>> = tried.iter().collect(); // unmetered: the edits tried
    order.sort_by_key(|one| std::cmp::Reverse((one.handed, one.edit.at.start)));
    let mut texts: Vec<Option<String>> = vec![None; files.len()]; // unmetered: the files handed in
    for one in order { // unmetered: the edits tried
        let (Some((_, handed)), Some(slot)) = (files.get(one.handed), texts.get_mut(one.handed)) else { return false };
        let text = slot.take().unwrap_or_else(|| (*handed).to_string());
        let Some(edited) = crate::read::put(&text, one.edit) else { return false };
        *slot = Some(edited);
    }
    let trial: Vec<(&str, &str)> = files.iter().zip(&texts).map(|((path, text), edited)| (*path, edited.as_deref().unwrap_or(text))).collect(); // unmetered: the files handed in
    let (result, _, again) = check_once(&trial, assets, drawings, &[], external, mode, root, true);
    let own: HashSet<(&str, Span, &str)> = tried.iter().map(|one| (one.refusal.file.as_str(), one.refusal.at, one.refusal.id)).collect(); // unmetered: the edits tried
    // A place of the edited program read back where it was: un-apply each
    // edit in that file from earliest to latest, the reverse of how `order`
    // applied them to the text.
    let back = |path: &str, mut pos: Pos, is_end: bool| -> Option<Pos> {
        let mut on: Vec<&&Moved<'_>> = tried.iter().filter(|one| one.refusal.file == path).collect(); // unmetered: the edits tried
        on.sort_by_key(|one| one.edit.at.start);
        for one in on { // unmetered: as above
            pos = one.back_pos(pos, is_end)?;
        }
        Some(pos)
    };
    match result {
        Ok(_) => true,
        Err(refused) if refused.ran_out => false,
        Err(_) => again.iter().all(|(path, at, id)| { // unmetered: one for each refusal of the edited program
            let (Some(start), Some(end)) = (back(path, at.start, false), back(path, at.end, true)) else { return false };
            let placed = (path.as_str(), Span::new(start, end), *id);
            !own.contains(&placed) && found.contains(&placed)
        }),
    }
}

thread_local! {
    static CHECKS: Cell<u64> = const { Cell::new(0) };
}

/// How many checks of a whole program have run on this thread, a count
/// that only grows: each [`check`] runs one, and one more for each check
/// of the program with edits in place that it tries ([`edits_hold`]). A
/// test reads it before and after a check to see how many it tried.
#[doc(hidden)]
pub fn checks_run() -> u64 {
    CHECKS.with(Cell::get)
}

/// One check of `files`, as [`check_with_work_in`] gives it with no edit
/// tried, and what was raised, as [`Placed`] ([`placed`]: everything when
/// `tally`).
fn check_once<'a>(
    files: &[(&str, &str)],
    assets: &[crate::Asset<'a>],
    drawings: &[crate::Drawing<'_>],
    resolved_media: &[crate::ResolvedMedia<'_>],
    external: crate::ExternalPackages<'a>,
    mode: CheckMode<'_>,
    root: &str,
    tally: bool,
) -> (Result<Checked, Refused>, Work, Vec<Placed>) {
    CHECKS.with(|checks| checks.set(checks.get().saturating_add(1)));
    let root_path = root.strip_suffix(words::SOURCE_EXTENSION).unwrap_or(root);
    // The rows in the order of their paths, as the files are: the
    // reader's work, before the meter is made, bounded by the bytes their
    // paths take. A path handed twice is looked up as its least row.
    let mut merged_assets = Vec::with_capacity(assets.len().saturating_add(external.assets.len())); // unmetered: the reader's work, as above
    merged_assets.extend_from_slice(assets);
    merged_assets.extend_from_slice(external.assets);
    merged_assets.sort_by(|a, b| (a.path, a.bytes, kind_order(a.kind)).cmp(&(b.path, b.bytes, kind_order(b.kind)))); // unmetered: the reader's work, as above
    let assets = merged_assets;
    // The drawings in the order of their sets and names, so a name is
    // found by a search, bounded as the rows are by what they hold. One
    // named twice is looked up as its least.
    let mut drawings = drawings.to_vec(); // unmetered: the reader's work, as above
    drawings.sort_by(|a, b| (a.set, a.name, a.body).cmp(&(b.set, b.name, b.body)).then(a.width.total_cmp(&b.width)).then(a.height.total_cmp(&b.height))); // unmetered: the reader's work, as above
    let mut refusals = Vec::new();
    let (mut sources, paths, mut module_index, external_texts, bytes) = load(
        &in_path_order(files),
        external,
        mode.library_package,
        mode.library_exports,
        root_path,
        &mut refusals,
    );
    let meter = Meter::new(meter::budget(bytes));
    let root_file = if mode.library_package.is_some() {
        let synthetic_idx = sources.len();
        sources.push(Source {
            path: "$library_root".to_string(),
            shipped: false,
            external: false,
            package: None,
            internal_path: None,
            private_module: false,
            script: false,
            shader: false,
            test_file: false,
            handed: synthetic_idx,
            file: syn::File {
                declarations: vec![syn::Declaration::Component(syn::Component {
                    span: Span::default(),
                    name: syn::Name { text: "$library_root".to_string(), span: Span::default() },
                    transferable: None,
                    members: Vec::new(),
                    comments: Vec::new(),
                    broken: Vec::new(),
                })],
                ..syn::File::default()
            },
            text: String::new(),
            lines: Vec::new(),
            unread: false,
            refused: Vec::new(),
            held: Vec::new(),
        });
        module_index.resolved_uses.push(Vec::new());
        module_index.resolved_theme_from.push(None);
        Some(synthetic_idx)
    } else {
        paths.get(root_path).copied().filter(|&file| sources.get(file).is_some_and(|s| !s.is_library()))
    };
    if !refusals.is_empty() && !checkable(&sources, root_file) {
        let found = if mode.verify_edits || tally { placed(&refusals, &sources, root_path, tally) } else { Vec::new() };
        return (Err(finish(refusals, &sources, files, &external_texts, root_path, Stage::Reading)), meter.work(), found);
    }
    let root_component = root_file.and_then(|file| {
        let source = sources.get(file)?;
        // unmetered: the root file's declarations, walked once
        let component = source.file.declarations.iter().any(|declaration| matches!(declaration, syn::Declaration::Component(_)));
        component.then_some(file)
    });
    let root_file = match root_component {
        Some(file) => file,
        None => {
            if refusals.is_empty()
                && let Some(file) = root_file
                && sources.iter().filter(|s| !s.is_library()).all(|s| is_empty_starter(&s.file)) // unmetered: empty starter check, one pass over handed-in files
            {
                return (Ok(empty_starter_checked(&sources, file, &assets, &drawings, mode.budget, mode.targets, bytes)), meter.work(), Vec::new());
            }
            if mode.preview_empty_root
                && let Some(file) = root_file
                && sources.get(file).is_some_and(|s| is_empty_starter(&s.file))
                && sources
                    .iter() // unmetered: preview empty-root check, one pass over handed-in files
                    .enumerate()
                    .any(|(idx, s)| {
                        idx != file
                            && !s.is_library()
                            && s.file.declarations.iter().any(|declaration| matches!(declaration, syn::Declaration::Component(_))) // unmetered: preview empty-root check, each handed-in file's declarations walked once
                    })
                && let Some(source) = sources.get_mut(file)
            {
                source.file.declarations.push(syn::Declaration::Component(syn::Component {
                    span: Span::default(),
                    name: syn::Name { text: "$preview_root".to_string(), span: Span::default() },
                    transferable: None,
                    members: Vec::new(),
                    comments: Vec::new(),
                    broken: Vec::new(),
                }));
                file
            } else {
                let (file, kind, message) = match root_file {
                    Some(file) => (file, ids::ROOT_NO_COMPONENT, format!("`{root_path}` declares no component, and its first component is the program")),
                    None => (0, ids::ROOT_MISSING, format!("no file handed in is `{root_path}`, the root this program names")),
                };
                refusals.push(Raised::new(file, WHOLE_FILE, kind, message, kind.remedy()));
                let found = if mode.verify_edits || tally { placed(&refusals, &sources, root_path, tally) } else { Vec::new() };
                return (Err(finish(refusals, &sources, files, &external_texts, root_path, Stage::Checking)), meter.work(), found);
            }
        }
    };
    let mut checker = Box::new(Checker::new(&sources, &meter, !refusals.is_empty(), mode));
    checker.assets = &assets;
    checker.drawings = &drawings;
    checker.resolved_media = resolved_media;
    checker.index_folder_pictures();
    meter.set_phase(WorkPhase::Declare);
    checker.declare(&sources, root_file);
    // Each phase starts only while there is budget left; a phase that runs
    // out stops at its next charge.
    if !meter.out() {
        meter.set_phase(WorkPhase::Imports);
        checker.bring_in(&module_index);
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Types);
        checker.resolve();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Capabilities);
        checker.check_capability_annotations();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Bodies);
        checker.bodies();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Derives);
        checker.facts();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Derives);
        checker.starts_and_derives();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Reads);
        checker.reads();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Flow);
        checker.flow();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Steps);
        checker.send_steps();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Operations);
        checker.check_operations();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Keyframes);
        checker.keyframes_blocks();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Media);
        checker.media_assets();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Views);
        checker.views();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Flow);
        checker.check_audio_sends();
    }
    checker.in_non_production = true;
    if !meter.out() {
        meter.set_phase(WorkPhase::Tests);
        checker.previews();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Tests);
        checker.people();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Tests);
        checker.tests();
    }
    if !meter.out() {
        meter.set_phase(WorkPhase::Tests);
        checker.call_tests();
    }
    checker.in_non_production = false;
    if !meter.out() {
        meter.set_phase(WorkPhase::Imports);
        checker.raise_lacking();
    }
    if !meter.out() && refusals.is_empty() && checker.refusals.is_empty() {
        meter.set_phase(WorkPhase::Capabilities);
        checker.check_capabilities();
    }
    // A shape's rules that nothing reads are said only of a program
    // nothing else is refused in: a refusal may have left a read unread.
    if !meter.out() && refusals.is_empty() && checker.refusals.is_empty() {
        checker.rules_unread();
    }
    // So is a read of `response` of a shape no `submit` hands over: a
    // refusal may have left a `submit` unread.
    if !meter.out() && refusals.is_empty() && checker.refusals.is_empty() {
        checker.responses_unsubmitted();
    }
    // So is a nested row where nothing calls `open`: a refusal may have
    // left the call unread.
    if !meter.out() && refusals.is_empty() && checker.refusals.is_empty() {
        checker.nesting_unused();
    }
    // Track which publish-time media steps are consumed by reachable production
    // views only on a clean program: a refusal may have left a view or binding unread.
    if !meter.out() && refusals.is_empty() && checker.refusals.is_empty() {
        checker.collect_used_media_steps();
    }
    // Collect non-blocking independent server-read advisories after publish-time
    // media classification has populated `media_only_steps` and `waits.media_asset`.
    if !meter.out() && refusals.is_empty() && checker.refusals.is_empty() {
        checker.collect_server_read_advisories();
    }
    // What was raised, for an edit tried ([`edits_tried`]); none once the
    // work ran out, when no edit is tried.
    let mut found = Vec::new();
    let result = if meter.out() {
        // What was found before the work ran out stands, and the check of
        // the rest is cut short, and says so. Each refusal the checker
        // raised is one it raises with any larger budget: it is raised
        // only through [`Checker::raise`], which charges first, and the
        // meter, once spent, refuses every charge after. So nothing is
        // raised once a walk has stopped short, and nothing concluded from
        // a walk cut short (a `use` lacked, an answer owed, a test's
        // verdict) is said; what was raised before was raised by the same
        // steps a check with work to spare takes, in the same order, as
        // the files are walked in path order.
        refusals.extend(checker.refusals); // unmetered: each was charged as it was raised
        refusals.push(checker.ran_out_at.unwrap_or_else(|| out_of_work_raised(&sources, root_file, &meter)));
        Err(Refused { ran_out: true, ..finish(refusals, &sources, files, &external_texts, root_path, Stage::Checking) })
    } else if !refusals.is_empty() || !checker.refusals.is_empty() {
        // Nothing the checker raised is said in a place the reader refused
        // or left incomplete ([`Checker::raise`]).
        refusals.extend(checker.refusals); // unmetered: each was charged as it was raised
        found = if mode.verify_edits || tally { placed(&refusals, &sources, root_path, tally) } else { Vec::new() };
        Err(finish(refusals, &sources, files, &external_texts, root_path, Stage::Checking))
    } else {
        meter.set_phase(WorkPhase::Assemble);
        let checked = checker.assemble(bytes);
        // What runs out while the program is put together leaves it
        // unfinished, so it is refused too.
        if meter.out() { Err(out_of_work(&sources, root_file, &meter)) } else { Ok(checked) }
    };
    (result, meter.work(), found)
}

/// An asset row's kind, as a key the rows are put in order by.
fn kind_order(kind: crate::AssetKind) -> (u8, u32, u32) {
    match kind {
        crate::AssetKind::Picture { width, height } => (0, width, height),
        crate::AssetKind::Font => (1, 0, 0),
        crate::AssetKind::Video { width, height } => (2, width, height),
        crate::AssetKind::Shader => (3, 0, 0),
        crate::AssetKind::Model3d => (4, 0, 0),
        crate::AssetKind::Audio => (5, 0, 0),
        crate::AssetKind::Other => (6, 0, 0),
    }
}

/// The files handed in, each with its place among them, in the order of
/// their paths, a path's `.pr` left out (the two spellings of one path
/// next to each other), then the path as handed, then the text. Every
/// walk of the checker follows the files in this order, so what is
/// refused, which refusals are given a suggestion while lookups last
/// ([`crate::limits::MAX_LOOKUPS`]), and how far a check that runs out of
/// work got, are the same for every order the files are handed in. Two
/// files handed under one path are told apart by their text, and the
/// least is read ([`ids::FILE_TWICE`]).
///
/// Sorting them is the reader's work, before the checker's meter is made:
/// how many files there are is bounded by the bytes their paths take.
fn in_path_order<'f>(files: &[(&'f str, &'f str)]) -> Vec<(usize, &'f str, &'f str)> {
    let mut ordered: Vec<(usize, &str, &str)> = files.iter().enumerate().map(|(handed, (path, text))| (handed, *path, *text)).collect(); // unmetered: the reader's pass over the files handed in
    fn stem(path: &str) -> &str {
        path.strip_suffix(words::SOURCE_EXTENSION).unwrap_or(path)
    }
    ordered.sort_by(|a, b| (stem(a.1), a.1, a.2).cmp(&(stem(b.1), b.1, b.2))); // unmetered: the reader's, as above
    ordered
}

/// The file and span to blame when `meter` ran out of work during checking.
fn out_of_work_place(sources: &[Source], root_file: usize, meter: &Meter) -> (usize, Span) {
    match meter.exhausted_scope() {
        Some(scope) if sources.get(scope.file).is_some() => (scope.file, scope.span),
        _ => (root_file, WHOLE_FILE),
    }
}

/// The one refusal of a program whose checking spent its budget.
fn out_of_work(sources: &[Source], root_file: usize, meter: &Meter) -> Refused {
    let (file, at) = out_of_work_place(sources, root_file, meter);
    let path = sources.get(file).map_or("", |source| source.path.as_str());
    let refused = ids::alone(ids::LIMIT_WORK, path, at, out_of_work_message(meter), ids::LIMIT_WORK.remedy(), Stage::Checking);
    Refused { ran_out: true, ..refused }
}

/// The refusal of [`out_of_work`], kept beside what the reader refused.
fn out_of_work_raised(sources: &[Source], root_file: usize, meter: &Meter) -> Raised {
    let (file, at) = out_of_work_place(sources, root_file, meter);
    Raised::new(file, at, ids::LIMIT_WORK, out_of_work_message(meter), ids::LIMIT_WORK.remedy())
}

/// The work budget `meter` gives, and the bytes read that give it.
pub(super) fn work_given(meter: &Meter) -> (u64, u64) {
    let budget = meter.work().budget;
    // Every byte read, a library read for its names among them.
    (budget, budget.saturating_sub(WORK_FLOOR) / WORK_PER_BYTE)
}

fn out_of_work_message(meter: &Meter) -> String {
    let (budget, bytes) = work_given(meter);
    let spent = meter.work().spent;
    let phase = meter.exhausted_phase().label();
    let top = meter.top_phases_summary(3);
    let breakdown = if top.is_empty() { String::new() } else { format!(" (top phases: {top})") };
    format!(
        "checking this program ran out of work in phase `{phase}` ({spent} of {budget} work units allowed for {bytes} bytes{breakdown}): something in it grows as the product of two counts, such as calls of a function times its parameters, or route rows times the props of what they present"
    )
}

/// Whether the checker can run on what was read: the root names a file
/// handed in, that file was read, and which of its components is the
/// program is known. The reader refuses a file as a whole
/// ([`Source::unread`]) when it cannot read it line by line, and a root so
/// refused is a program with nothing to check, as is a root the loader
/// refused (its path past the longest, handed in twice, or a library's).
/// A line the reader refused above the root file's first component or on
/// its line, or in a root file with none, may have been the program's
/// component ([`syn::Broken::component`]): then nothing is known of the
/// program, and nothing is checked.
fn checkable(sources: &[Source], root_file: Option<usize>) -> bool {
    let Some(source) = root_file.and_then(|file| sources.get(file)) else { return true };
    let first = source.file.declarations.iter().find_map(|declaration| match declaration { // unmetered: the root file's declarations, walked once
        syn::Declaration::Component(component) => Some(component.span.start),
        _ => None,
    });
    // In a root file with no component, any line refused at its top may
    // have been the program's.
    let unsure = source.file.broken.iter().any(|refused| first.is_none_or(|first| refused.component && refused.span.start.line <= first.line)); // unmetered: what the reader refused, which the reader bounds
    !source.unread && !unsure
}

/// Whether `file` is a blank or comment-only starter with no code, uses,
/// declarations, tests, takes, previews, people, routes, goals, or read errors.
fn is_empty_starter(file: &syn::File) -> bool {
    file.uses.is_empty()
        && file.declarations.is_empty()
        && file.broken.is_empty()
        && file.tests.is_empty()
        && file.takes.is_empty()
        && file.previews.is_empty()
        && file.people.is_empty()
        && file.settings.is_empty()
        && file.tables.is_empty()
        && file.goals.is_empty()
        && !file.unread
}

/// Builds an empty [`Checked`] program for an empty `main.pr` starter so a new
/// Experience checks clean and opens an empty canvas without failing with
/// `root.no_component` (Goal 2 Ask C1).
fn empty_starter_checked(
    sources: &[Source],
    root_file: usize,
    assets: &[crate::Asset<'_>],
    drawings: &[crate::Drawing<'_>],
    budget: primer_plan::AdmissionBudget,
    targets: &[&str],
    bytes: usize,
) -> Checked {
    let files = sources
        .iter() // unmetered: empty starter file list, bounded by handed-in files
        .map(|info| out::SourceFile { path: info.path.to_string(), shipped: info.shipped, external: info.external, handed: info.handed })
        .collect();
    let root = out::ComponentDecl {
        file: FileId(root_file),
        span: Span::default(),
        name: syn::Name { text: String::new(), span: Span::default() },
        root: true,
        explicitly_exported: false,
        transferable: None,
        slot: None,
        slots: Vec::new(),
        uses_has_slot: false,
        slot_fill: None,
        slot_uses: Vec::new(),
        props: Vec::new(),
        states: Vec::new(),
        derives: Vec::new(),
        mutations: Vec::new(),
        reads: Vec::new(),
        value_order: Vec::new(),
        actions: Vec::new(),
        router: None,
        hearings: Vec::new(),
        tasks: Vec::new(),
        view: Vec::new(),
        host_tags: Vec::new(),
        recording: None,
        tests: Vec::new(),
        animator: None,
    };
    Checked {
        files,
        root: ComponentId(0),
        enums: Vec::new(),
        sets: Vec::new(),
        shapes: Vec::new(),
        tagged_enums: Vec::new(),
        resources: Vec::new(),
        externs: Vec::new(),
        sends: Vec::new(),
        functions: Vec::new(),
        facts: Vec::new(),
        fact_order: Vec::new(),
        components: vec![root],
        tokens: Vec::new(),
        needs_server: false,
        budget,
        targets: targets.iter().map(|t| (*t).to_owned()).collect(), // unmetered: small configured target list
        required_capabilities: Vec::new(),
        used_library_widgets: Vec::new(),
        compiled_operations: primer_plan::CompiledOperations::default(),
        operation_unused_needs: Vec::new(),
        server_read_advisories: Vec::new(),
        redundant_somes: Vec::new(),
        steps: Vec::new(),
        call_tests: Vec::new(),
        keyframes: Vec::new(),
        haptics: Vec::new(),
        previews: Vec::new(),
        people: Vec::new(),
        matched: Vec::new(),
        matched_extract: Vec::new(),
        media_steps: Vec::new(),
        media_step_places: Vec::new(),
        used_media_steps: std::collections::BTreeSet::new(),
        media_summary: Vec::new(),
        media_only_steps: Vec::new(),
        runtime_folder_pictures: Vec::new(),
        runtime_folder_videos: Vec::new(),
        action_audio_assets: Vec::new(),
        runtime_video_poster_steps: std::collections::BTreeSet::new(),
        goal: None,
        assets: assets
            .iter() // unmetered: caller-provided build inventory
            .map(|asset| out::OwnedAsset { path: asset.path.to_owned(), kind: asset.kind, bytes: asset.bytes })
            .collect(),
        drawings: drawings
            .iter() // unmetered: caller-provided build drawings
            .map(|drawing| out::OwnedDrawing {
                set: drawing.set.to_owned(),
                name: drawing.name.to_owned(),
                width: drawing.width,
                height: drawing.height,
                body: drawing.body.to_owned(),
            })
            .collect(),
        probe_styles: Vec::new(),
        file_styles: Vec::new(),
        theme_visible_files: Vec::new(),
        token_scopes: Vec::new(),
        fonts: Vec::new(),
        symbols: None,
        bytes,
    }
}

/// The refusals found, what is listed and what is counted decided by
/// [`shown`], each listed one with its file's path: `root` for the one
/// refusal of a program with no file at all. A refusal names its file by position until then, so
/// however many refusals a long path has, it is copied at most
/// [`MAX_REFUSALS`](crate::limits::MAX_REFUSALS) times. The work is linear in how many there are: at
/// most one for each unit the checker charged, and the reader's, which
/// the reader bounds.
fn finish<'e>(
    refusals: Vec<Raised>,
    sources: &[Source],
    files: &[(&str, &str)],
    external_texts: &HashMap<String, &'e str>,
    root: &str,
    stage: Stage,
) -> Refused {
    // Each file's text, which judges the edits listed in it: a shipped
    // library's own, an external library's own, or the text handed in.
    let text = |file: usize| -> Option<&str> {
        let source = sources.get(file)?;
        if source.shipped {
            library(&source.path)
        } else if source.external {
            external_texts.get(&source.path).copied()
        } else {
            files.get(source.handed).map(|(_, text)| *text)
        }
    };
    shown(refusals, Vec::new(), |file| sources.get(file).map_or(root, |source| source.path.as_str()), text, stage)
}

/// A file as read.
struct Source {
    path: String,
    shipped: bool,
    /// Whether it is an external `.pr` declaration library module.
    external: bool,
    /// Owning external package name (`None` for local files and shipped libraries).
    package: Option<String>,
    /// Normalized relative `.pr` stem inside the owning package (`None` for local files and shipped libraries).
    internal_path: Option<String>,
    /// Whether this external module is package-private (not exported by `[exports]`).
    private_module: bool,
    /// Whether it is a Luau drawing script (`.luau`), never read as `.pr`.
    script: bool,
    /// Whether it is a WGSL shader source (`.wgsl`), never read as `.pr`.
    shader: bool,
    /// Whether it is a test file, by its path's ending
    /// ([`words::TEST_FILE_EXTENSION`]): one handed in, never a library.
    test_file: bool,
    /// Its place among the files handed in ([`out::SourceFile::handed`]).
    handed: usize,
    file: syn::File,
    /// Its text, as handed in, and where each of its lines starts in it
    /// ([`Checker::as_written`]): empty for a file refused as a whole.
    text: String,
    lines: Vec<usize>,
    /// Whether the file was refused as a whole, so that nothing of it is
    /// checked and every name another file brings in from it is broken:
    /// its text is past the longest the reader reads, a line of it nests
    /// past the deepest, its path is past the longest, or it is handed in
    /// a second time or under the path of a shipped library. Its `file`
    /// is empty.
    unread: bool,
    /// Where the reader refused text in it: the places of its refusals,
    /// those that touch or overlap made one, in file order. A
    /// declaration or block is incomplete when one of them lies within it
    /// ([`Checker::incomplete`]).
    refused: Vec<Span>,
    /// The units of it that are incomplete ([`held`]), in file order:
    /// nothing the checker would refuse inside one is said.
    held: Vec<Span>,
}

impl Source {
    fn is_library(&self) -> bool {
        self.shipped || self.external
    }
}

/// Resolution outcome for one `use ... from "<spec>"` or `theme from "<spec>"` statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum UseResolution {
    /// Resolved to a loaded `Source` index.
    File(usize),
    /// Target is a package-private module owned by another package.
    PrivateModule(String),
    /// Target belongs to a package that is not a direct dependency of the importer.
    NotDirectDependency { importer: String, target: String },
    /// External package module attempted to import a local Experience file.
    BlockedLocal,
    /// Target is a public specifier ambiguously claimed by two external modules.
    Ambiguous { first_package: String, second_package: String },
    /// Target path does not match any known module or shipped library.
    NotFound,
}

/// Pre-resolved `use` and `theme from` targets for every loaded [`Source`],
/// computed once by [`load`] so `load`, [`Checker::circles`],
/// [`Checker::bring_in`], and [`Checker::resolve_themes`] share a single
/// source of truth.
pub(super) struct ModuleIndex {
    resolved_uses: Vec<Vec<UseResolution>>,
    resolved_theme_from: Vec<Option<UseResolution>>,
    direct_deps: HashMap<String, HashSet<String>>,
}

impl ModuleIndex {
    fn resolved(&self, file: usize, use_idx: usize) -> &UseResolution {
        self.resolved_uses
            .get(file)
            .and_then(|uses| uses.get(use_idx))
            .unwrap_or(&UseResolution::NotFound)
    }

    pub(super) fn resolved_theme_from(&self, file: usize) -> &UseResolution {
        self.resolved_theme_from
            .get(file)
            .and_then(Option::as_ref)
            .unwrap_or(&UseResolution::NotFound)
    }
}

/// Returns the configured external package prefix that local file `path`
/// collides with (`path == prefix` or `path` sits under `<prefix>/...`).
fn matching_external_prefix<'a>(path: &str, prefixes: &[&'a str]) -> Option<&'a str> {
    prefixes
        .iter() // unmetered: configured external prefixes handed in by caller
        .copied()
        .find(|prefix| {
            path == *prefix
                || path
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
}

/// Normalizes a relative `./...` or `../...` module specifier against
/// `base_path` (a slash-separated module stem without `.pr`). Rejects `.pr`
/// extensions, empty segments, backslashes, NUL bytes, and traversals that
/// escape past the package/project root.
fn normalize_relative_module(base_path: &str, rel: &str) -> Option<String> {
    if !(rel.starts_with("./") || rel.starts_with("../")) {
        return None;
    }
    if rel.ends_with(words::SOURCE_EXTENSION) || rel.contains('\\') || rel.contains('\0') {
        return None;
    }
    let mut parts: Vec<&str> = match base_path.rsplit_once('/') {
        Some((dir, _)) => dir
            .split('/') // unmetered: bounded path segments
            .filter(|seg| !seg.is_empty())
            .collect(),
        None => Vec::new(),
    };
    for segment in rel.split('/') { // unmetered: bounded relative path segments
        match segment {
            "" => return None,
            "." => continue,
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/")) // unmetered: bounded path segments
}

/// Validates a flat external module specifier (either a single valid package
/// segment like `"panelkit"` or a multi-segment path like `"acme/account"`).
fn is_valid_flat_external_specifier(specifier: &str) -> bool {
    if specifier.is_empty()
        || specifier.starts_with('/')
        || specifier.ends_with('/')
        || specifier.contains('\\')
        || specifier.contains('\0')
    {
        return false;
    }
    let mut segs = specifier.split('/');
    let Some(first) = segs.next() else {
        return false;
    };
    if !crate::library::is_valid_package_prefix(first) {
        return false;
    }
    segs.all(|seg| !seg.is_empty() && seg != "." && seg != "..") // unmetered: bounded specifier segments
}

/// Reads every file handed in, then every shipped or external library a `use`
/// names, each once. Gives the files, a map from each local path to its file,
/// the pre-resolved `use` index, the normalized external module text table, and
/// how many bytes were read, each file's path and text, which sets the
/// checker's budget. A path handed in longer than [`MAX_PATH_BYTES`] is
/// refused, and its file is not read.
///
/// Its loops are the reader's: one pass over each file and its `use`s,
/// linear in the text and bounded by the reader's limits, before the
/// checker's meter is made.
#[inline(never)]
fn load<'e>(
    files: &[(usize, &str, &str)],
    external: crate::ExternalPackages<'e>,
    library_package: Option<&str>,
    library_exports: Option<&[(&str, &str)]>,
    root_path: &str,
    refusals: &mut Vec<Raised>,
) -> (Vec<Source>, HashMap<String, usize>, ModuleIndex, HashMap<String, &'e str>, usize) {
    struct ExtDef<'e> {
        specifier: &'e str,
        package: &'e str,
        internal_path: &'e str,
        public: bool,
        text: &'e str,
    }

    let mut external_prefixes: Vec<&str> = external
        .prefixes
        .iter() // unmetered: configured external prefixes handed in by caller
        .copied()
        .filter(|prefix| crate::library::is_valid_package_name(prefix))
        .collect();

    let mut ext_defs: Vec<ExtDef<'e>> = Vec::new();
    let mut ext_public_def: HashMap<String, usize> = HashMap::new();
    let mut ext_ambiguous_spec: HashMap<String, (String, String)> = HashMap::new();
    let mut ext_internal_def: HashMap<(String, String), usize> = HashMap::new();
    let mut ext_private_spec: HashMap<String, String> = HashMap::new();

    fn register_public_spec<'e>(
        spec: String,
        def_idx: usize,
        pkg: &str,
        ext_defs: &[ExtDef<'e>],
        ext_public_def: &mut HashMap<String, usize>,
        ext_ambiguous_spec: &mut HashMap<String, (String, String)>,
    ) {
        if ext_ambiguous_spec.contains_key(&spec) {
            return;
        }
        if let Some(&existing_idx) = ext_public_def.get(&spec) {
            if existing_idx != def_idx {
                let first_pkg = ext_defs
                    .get(existing_idx)
                    .map_or("", |d| d.package)
                    .to_owned();
                ext_public_def.remove(&spec);
                ext_ambiguous_spec.insert(spec, (first_pkg, pkg.to_owned()));
            }
        } else {
            ext_public_def.insert(spec, def_idx);
        }
    }

    // 1. Package-scoped external modules (from `primer_folder::package_graph`).
    for module in external.package_modules { // unmetered: configured package modules handed in by caller
        if !crate::library::is_valid_package_name(module.package) {
            continue;
        }
        let def_idx = ext_defs.len();
        external_prefixes.push(module.package);
        ext_defs.push(ExtDef {
            specifier: module.specifier,
            package: module.package,
            internal_path: module.internal_path,
            public: module.public,
            text: module.text,
        });
        ext_internal_def
            .entry((module.package.to_owned(), module.internal_path.to_owned()))
            .or_insert(def_idx);
        if module.public {
            register_public_spec(
                module.specifier.to_owned(),
                def_idx,
                module.package,
                &ext_defs,
                &mut ext_public_def,
                &mut ext_ambiguous_spec,
            );
            for &alias in module.aliases { // unmetered: public export aliases of one module
                register_public_spec(
                    alias.to_owned(),
                    def_idx,
                    module.package,
                    &ext_defs,
                    &mut ext_public_def,
                    &mut ext_ambiguous_spec,
                );
            }
        } else {
            ext_private_spec
                .entry(module.specifier.to_owned())
                .or_insert_with(|| module.package.to_owned());
            let canonical_internal = format!("{}/{}", module.package, module.internal_path);
            ext_private_spec
                .entry(canonical_internal)
                .or_insert_with(|| module.package.to_owned());
        }
    }

    // 2. Flat external `(specifier, text)` modules (direct test/caller mode).
    let mut ordered_flat: Vec<(&'e str, &'e str)> = external
        .modules
        .iter() // unmetered: configured flat external modules handed in by caller
        .copied()
        .filter(|&(specifier, _)| is_valid_flat_external_specifier(specifier))
        .collect();
    ordered_flat.sort_unstable(); // unmetered: deterministic order for flat external modules
    for (specifier, text) in ordered_flat { // unmetered: deduplicating configured flat external modules
        if ext_public_def.contains_key(specifier) || ext_ambiguous_spec.contains_key(specifier) {
            continue;
        }
        let (package, internal_path) = match specifier.split_once('/') {
            Some((prefix, rest)) => (prefix, rest),
            None => (specifier, "main"),
        };
        let def_idx = ext_defs.len();
        external_prefixes.push(package);
        ext_defs.push(ExtDef {
            specifier,
            package,
            internal_path,
            public: true,
            text,
        });
        register_public_spec(
            specifier.to_owned(),
            def_idx,
            package,
            &ext_defs,
            &mut ext_public_def,
            &mut ext_ambiguous_spec,
        );
        ext_internal_def
            .entry((package.to_owned(), internal_path.to_owned()))
            .or_insert(def_idx);
    }

    let mut direct_deps: HashMap<String, HashSet<String>> = HashMap::new();
    for &(importer, deps) in external.direct_dependencies { // unmetered: direct dependency allowlists
        let entry = direct_deps.entry(importer.to_owned()).or_default();
        for &dep in deps { // unmetered: direct deps of one package
            entry.insert(dep.to_owned());
        }
    }

    external_prefixes.sort_unstable(); // unmetered: deterministic order for configured external prefixes
    external_prefixes.dedup();

    let mut sources: Vec<Source> = Vec::new();
    let mut paths: HashMap<String, usize> = HashMap::new();
    // The paths handed in so far.
    let mut handed: HashSet<String> = HashSet::new();
    let mut bytes = 0usize;
    let mut pending_reads: Vec<(usize, String, usize, &str, bool, bool, bool, Option<syn::Parsed>)> = Vec::new();
    for &(handed_at, path, text) in files { // unmetered: the reader's pass over the files handed in
        bytes = bytes.saturating_add(path.len()).saturating_add(text.len());
        let long = path.len() > MAX_PATH_BYTES;
        let is_script = path.ends_with(words::SCRIPT_EXTENSION);
        let is_shader = path.ends_with(words::SHADER_EXTENSION);
        let path = path.strip_suffix(words::SOURCE_EXTENSION).unwrap_or(path);
        let file = pending_reads.len();
        if !is_script && !is_shader {
            paths.insert(path.to_string(), file);
        }
        if long {
            let message = format!("a file's path is at most {MAX_PATH_BYTES} bytes, and this one is {} bytes", path.len());
            refusals.push(Raised::new(file, WHOLE_FILE, ids::LIMIT_PATH_BYTES, message, ids::LIMIT_PATH_BYTES.remedy()));
            pending_reads.push((file, path.to_string(), handed_at, text, true, is_script, is_shader, None));
            continue;
        }
        if is_script || is_shader {
            let mut unread = false;
            if handed.contains(path) {
                let message = format!("a file `{path}` is handed in twice");
                refusals.push(Raised::new(file, WHOLE_FILE, ids::FILE_TWICE, message, ids::FILE_TWICE.remedy()));
                unread = true;
            }
            handed.insert(path.to_string());
            pending_reads.push((file, path.to_string(), handed_at, text, unread, is_script, is_shader, None));
            continue;
        }
        let parsed = read(text);
        let mut unread = parsed.file.unread;
        if crate::library::is_reserved_library_path(path) {
            let message = if path.starts_with(crate::library::NUX_NAMESPACE_PREFIX)
                || path.starts_with(crate::library::NUXIE_NAMESPACE_PREFIX)
            {
                format!("`{path}` is under a reserved library namespace (`nux/` or `nuxie/`); give this file another path")
            } else {
                format!("`{path}` is the path of a library the compiler ships; give this file another")
            };
            refusals.push(Raised::new(file, WHOLE_FILE, ids::FILE_LIBRARY_PATH, message, ids::FILE_LIBRARY_PATH.remedy()));
            unread = true;
        } else if let Some(prefix) = matching_external_prefix(path, &external_prefixes) {
            let message = format!("`{path}` is under the configured external package `{prefix}`; give this file another path");
            refusals.push(Raised::new(file, WHOLE_FILE, ids::FILE_LIBRARY_PATH, message, ids::FILE_LIBRARY_PATH.remedy()));
            unread = true;
        } else if handed.contains(path) {
            let message = format!("a file `{path}` is handed in twice");
            refusals.push(Raised::new(file, WHOLE_FILE, ids::FILE_TWICE, message, ids::FILE_TWICE.remedy()));
            unread = true;
        }
        handed.insert(path.to_string());
        pending_reads.push((file, path.to_string(), handed_at, text, unread, false, false, Some(parsed)));
    }
    for (file, path, handed_at, text, unread, script, shader, parsed) in pending_reads { // unmetered: reader pass over handed-in files
        if script || shader {
            let (text, lines) = if unread { (String::new(), Vec::new()) } else { (text.to_string(), line_starts(text)) };
            sources.push(Source { path, shipped: false, external: false, package: None, internal_path: None, private_module: false, script, shader, test_file: false, handed: handed_at, file: syn::File::default(), text, lines, unread, refused: Vec::new(), held: Vec::new() });
            continue;
        }
        let Some(parsed) = parsed else {
            sources.push(Source {
                path: path.clone(),
                shipped: false,
                external: false,
                package: library_package.map(str::to_owned),
                internal_path: library_package.map(|_| path.clone()),
                private_module: false,
                script: false,
                shader: false,
                test_file: words::is_test_file(&path),
                handed: handed_at,
                file: syn::File::default(),
                text: String::new(),
                lines: Vec::new(),
                unread: true,
                refused: Vec::new(),
                held: Vec::new(),
            });
            continue;
        };
        let refused = joined(&parsed);
        refusals.extend(parsed.refusals.into_iter().map(|refused| from_reader(file, refused))); // unmetered: what the reader refused, which the reader bounds
        let file = if unread { syn::File::default() } else { parsed.file };
        let held = held(&file, &refused);
        let (text, lines) = if unread { (String::new(), Vec::new()) } else { (text.to_string(), line_starts(text)) };
        sources.push(Source {
            path: path.clone(),
            shipped: false,
            external: false,
            package: library_package.map(str::to_owned),
            internal_path: library_package.map(|_| path.clone()),
            private_module: false,
            script: false,
            shader: false,
            test_file: words::is_test_file(&path),
            handed: handed_at,
            file,
            text,
            lines,
            unread,
            refused,
            held,
        });
    }

    let mut shipped_loaded: HashMap<String, usize> = HashMap::new();
    let mut ext_loaded: HashMap<usize, usize> = HashMap::new();
    let mut external_texts: HashMap<String, &'e str> = HashMap::new();
    let mut resolved_uses: Vec<Vec<UseResolution>> = Vec::new();
    let mut resolved_theme_from: Vec<Option<UseResolution>> = Vec::new();

    let is_direct_dep_allowed = |importer_pkg: &str, target_pkg: &str| -> bool {
        direct_deps.is_empty()
            || importer_pkg == target_pkg
            || direct_deps
                .get(importer_pkg)
                .is_some_and(|allowed| allowed.contains(target_pkg))
    };

    let mut next = 0;
    while next < sources.len() { // unmetered: one pass over each loaded file and its `use`s
        let (importer_external, importer_path, importer_pkg, importer_internal, raw_uses, raw_theme_from): (
            bool,
            String,
            Option<String>,
            Option<String>,
            Vec<String>,
            Option<String>,
        ) = match sources.get(next) {
            Some(source) => (
                source.external,
                source.path.clone(),
                source.package.clone(),
                source.internal_path.clone(),
                source
                    .file
                    .uses
                    .iter() // unmetered: the file's own `use`s
                    .map(|used| used.from.text.clone())
                    .collect(),
                source
                    .file
                    .declarations
                    .iter() // unmetered: the file's own declarations
                    .find_map(|decl| match decl {
                        syn::Declaration::Theme(theme) => theme.from.as_ref().map(|t| t.text.clone()),
                        _ => None,
                    }),
            ),
            None => break,
        };

        let mut resolve_one = |spec: String| -> UseResolution {
            if words::is_test_file(&spec) {
                return UseResolution::NotFound;
            }
            // 1. Local file (app mode only) or shipped built-in library (`nux/*`, `nuxie/*`).
            if !importer_external && library_package.is_none() && let Some(&local_idx) = paths.get(&spec) {
                return UseResolution::File(local_idx);
            }
            if let Some(shipped_text) = library(&spec) {
                let target_idx = if let Some(&idx) = shipped_loaded.get(&spec) {
                    idx
                } else {
                    let file = sources.len();
                    bytes = bytes.saturating_add(spec.len()).saturating_add(shipped_text.len());
                    let parsed = read(shipped_text);
                    let unread = parsed.file.unread;
                    let refused = joined(&parsed);
                    refusals.extend(parsed.refusals.into_iter().map(|refused| from_reader(file, refused))); // unmetered: fixed shipped library
                    let parsed_file = if unread { syn::File::default() } else { parsed.file };
                    let held = held(&parsed_file, &refused);
                    let (stored_text, lines) = if unread { (String::new(), Vec::new()) } else { (shipped_text.to_string(), line_starts(shipped_text)) };
                    shipped_loaded.insert(spec.clone(), file);
                    sources.push(Source { path: spec, shipped: true, external: false, package: None, internal_path: None, private_module: false, script: false, shader: false, test_file: false, handed: file, file: parsed_file, text: stored_text, lines, unread, refused, held });
                    file
                };
                return UseResolution::File(target_idx);
            }

            // 2. Relative imports (`./...` or `../...`) within the current package or local project.
            if spec.starts_with("./") || spec.starts_with("../") {
                if importer_external {
                    if let (Some(pkg), Some(base_internal)) = (importer_pkg.as_deref(), importer_internal.as_deref()) {
                        if let Some(target_internal) = normalize_relative_module(base_internal, &spec)
                            && let Some(&def_idx) = ext_internal_def.get(&(pkg.to_owned(), target_internal))
                        {
                            let target_idx = load_external_def(
                                def_idx,
                                &ext_defs,
                                &mut ext_loaded,
                                &mut external_texts,
                                &mut sources,
                                &mut bytes,
                                refusals,
                            );
                            return UseResolution::File(target_idx);
                        }
                    }
                    return UseResolution::NotFound;
                }
                let base = importer_internal.as_deref().unwrap_or(importer_path.as_str());
                if let Some(target_local) = normalize_relative_module(base, &spec)
                    && let Some(&local_idx) = paths.get(&target_local)
                {
                    return UseResolution::File(local_idx);
                }
                return UseResolution::NotFound;
            }

            // 3. Same-package non-relative internal import (e.g. `kit` or `kit/internal` from inside `kit`).
            if let Some(pkg) = importer_pkg.as_deref() {
                if importer_external {
                    if spec == pkg
                        && let Some(def_idx) = ext_defs
                            .iter() // unmetered: the reader's pass over external package modules
                            .position(|def| def.package == pkg && def.specifier == pkg)
                    {
                        let target_idx = load_external_def(
                            def_idx,
                            &ext_defs,
                            &mut ext_loaded,
                            &mut external_texts,
                            &mut sources,
                            &mut bytes,
                            refusals,
                        );
                        return UseResolution::File(target_idx);
                    }
                    if let Some(sub) = spec.strip_prefix(pkg).and_then(|rest| rest.strip_prefix('/'))
                        && let Some(&def_idx) = ext_internal_def.get(&(pkg.to_owned(), sub.to_owned()))
                    {
                        let target_idx = load_external_def(
                            def_idx,
                            &ext_defs,
                            &mut ext_loaded,
                            &mut external_texts,
                            &mut sources,
                            &mut bytes,
                            refusals,
                        );
                        return UseResolution::File(target_idx);
                    }
                } else if library_package == Some(pkg) {
                    // Match external-package precedence:
                    // 1. Internal file stem (`<pkg>/<internal_stem>`) first (matches Step 3 `ext_internal_def`).
                    if let Some(sub) = spec.strip_prefix(pkg).and_then(|rest| rest.strip_prefix('/'))
                        && let Some(&local_idx) = paths.get(sub)
                    {
                        return UseResolution::File(local_idx);
                    }
                    // 2. Public export specifiers (matches Step 5 `ext_public_def`):
                    //    when `[exports]` is explicit (`Some`), bare `<pkg>` ONLY resolves if `"."`
                    //    is explicitly exported; when omitted (`None`), bare `<pkg>` resolves to `root_path`.
                    if let Some(exports) = library_exports {
                        let exported_target = |key: &str| -> Option<&str> {
                            exports
                                .iter() // unmetered: the reader's pass over standalone `[exports]`
                                .find_map(|&(subpath, target)| {
                                    let norm = subpath.strip_prefix("./").unwrap_or(subpath);
                                    (subpath == key || norm == key)
                                        .then_some(target.strip_suffix(words::SOURCE_EXTENSION).unwrap_or(target))
                                })
                        };
                        if spec == pkg {
                            if let Some(target) = exported_target(".")
                                && let Some(&local_idx) = paths.get(target)
                            {
                                return UseResolution::File(local_idx);
                            }
                        } else if let Some(sub) = spec.strip_prefix(pkg).and_then(|rest| rest.strip_prefix('/'))
                            && let Some(target) = exported_target(sub)
                            && let Some(&local_idx) = paths.get(target)
                        {
                            return UseResolution::File(local_idx);
                        }
                    } else if spec == pkg
                        && let Some(&local_idx) = paths.get(root_path)
                    {
                        return UseResolution::File(local_idx);
                    }
                }
            }

            // 4. Ambiguous public external module specifier across packages.
            if let Some((first_package, second_package)) = ext_ambiguous_spec.get(&spec) {
                return UseResolution::Ambiguous {
                    first_package: first_package.clone(),
                    second_package: second_package.clone(),
                };
            }

            // 5. Public external package module lookup (with direct-dependency check).
            if let Some(&def_idx) = ext_public_def.get(&spec)
                && let Some(def) = ext_defs.get(def_idx)
            {
                let importer_key = if importer_external {
                    importer_pkg.as_deref().unwrap_or("")
                } else {
                    ""
                };
                if !is_direct_dep_allowed(importer_key, def.package) {
                    let importer_label = if importer_key.is_empty() {
                        "this project".to_owned()
                    } else {
                        format!("package `{importer_key}`")
                    };
                    return UseResolution::NotDirectDependency {
                        importer: importer_label,
                        target: def.package.to_owned(),
                    };
                }
                let target_idx = load_external_def(
                    def_idx,
                    &ext_defs,
                    &mut ext_loaded,
                    &mut external_texts,
                    &mut sources,
                    &mut bytes,
                    refusals,
                );
                return UseResolution::File(target_idx);
            }

            // 6. Private external module imported from outside its owning package.
            if let Some(owner_pkg) = ext_private_spec.get(&spec) {
                return UseResolution::PrivateModule(owner_pkg.clone());
            }

            // 7. External library trying to import a local Experience file.
            if importer_external && paths.contains_key(&spec) {
                return UseResolution::BlockedLocal;
            }

            UseResolution::NotFound
        };

        let mut file_resolutions: Vec<UseResolution> = Vec::with_capacity(raw_uses.len()); // unmetered: the file's own `use`s
        for spec in raw_uses { // unmetered: the file's own `use`s
            file_resolutions.push(resolve_one(spec));
        }
        let theme_from_res = raw_theme_from.map(&mut resolve_one);

        resolved_uses.push(file_resolutions);
        resolved_theme_from.push(theme_from_res);
        next = next.saturating_add(1);
    }

    fn load_external_def<'e>(
        def_idx: usize,
        ext_defs: &[ExtDef<'e>],
        ext_loaded: &mut HashMap<usize, usize>,
        external_texts: &mut HashMap<String, &'e str>,
        sources: &mut Vec<Source>,
        bytes: &mut usize,
        refusals: &mut Vec<Raised>,
    ) -> usize {
        if let Some(&existing) = ext_loaded.get(&def_idx) {
            return existing;
        }
        let Some(def) = ext_defs.get(def_idx) else {
            return 0;
        };
        let file = sources.len();
        let path = def.specifier.to_owned();
        let text = def.text;
        *bytes = bytes.saturating_add(path.len()).saturating_add(text.len());
        external_texts.insert(path.clone(), text);
        ext_loaded.insert(def_idx, file);
        if path.len() > MAX_PATH_BYTES {
            let message = format!("a file's path is at most {MAX_PATH_BYTES} bytes, and this one is {} bytes", path.len());
            refusals.push(Raised::new(file, WHOLE_FILE, ids::LIMIT_PATH_BYTES, message, ids::LIMIT_PATH_BYTES.remedy()));
            sources.push(Source {
                path,
                shipped: false,
                external: true,
                package: Some(def.package.to_owned()),
                internal_path: Some(def.internal_path.to_owned()),
                private_module: !def.public,
                script: false,
                shader: false,
                test_file: false,
                handed: file,
                file: syn::File::default(),
                text: String::new(),
                lines: Vec::new(),
                unread: true,
                refused: Vec::new(),
                held: Vec::new(),
            });
            return file;
        }
        let parsed = read(text);
        let unread = parsed.file.unread;
        let refused = joined(&parsed);
        refusals.extend(parsed.refusals.into_iter().map(|refused| from_reader(file, refused))); // unmetered: what the reader refused, which the reader bounds
        let parsed_file = if unread { syn::File::default() } else { parsed.file };
        let held = held(&parsed_file, &refused);
        let (stored_text, lines) = if unread { (String::new(), Vec::new()) } else { (text.to_string(), line_starts(text)) };
        sources.push(Source {
            path,
            shipped: false,
            external: true,
            package: Some(def.package.to_owned()),
            internal_path: Some(def.internal_path.to_owned()),
            private_module: !def.public,
            script: false,
            shader: false,
            test_file: false,
            handed: file,
            file: parsed_file,
            text: stored_text,
            lines,
            unread,
            refused,
            held,
        });
        // When a submodule of a `[lib]` package is loaded, also load that
        // package's root module (if one exists) so package-level `theme` and
        // `font` declarations in `brand.pr`/`main.pr` are always available to
        // its components even when the consumer didn't import the root directly.
        if def.specifier != def.package
            && let Some(root_def_idx) = ext_defs
                .iter() // unmetered: the reader's pass over external package modules
                .position(|other| other.package == def.package && other.specifier == def.package)
        {
            load_external_def(
                root_def_idx,
                ext_defs,
                ext_loaded,
                external_texts,
                sources,
                bytes,
                refusals,
            );
        }
        file
    }

    // The built-in `Failure` and `FailureCode`, in reach in every file
    // without a `use` ([`Checker::bring_in`]). No path names it, and its
    // bytes are the compiler's, not the program's.
    let file = sources.len();
    let parsed = read(BUILT_IN);
    let refused = joined(&parsed);
    refusals.extend(parsed.refusals.into_iter().map(|refused| from_reader(file, refused))); // unmetered: a fixed text
    let held = held(&parsed.file, &refused);
    sources.push(Source {
        path: BUILT_IN_PATH.to_string(),
        shipped: true,
        external: false,
        package: None,
        internal_path: None,
        private_module: false,
        script: false,
        shader: false,
        test_file: false,
        handed: file,
        file: parsed.file,
        text: BUILT_IN.to_string(),
        lines: line_starts(BUILT_IN),
        unread: false,
        refused,
        held,
    });
    resolved_uses.push(Vec::new());
    resolved_theme_from.push(None);
    (sources, paths, ModuleIndex { resolved_uses, resolved_theme_from, direct_deps }, external_texts, bytes)
}

/// Where the built-in declarations are, as a shipped library's path: no
/// `use` reaches it, as every file has them in reach already.
const BUILT_IN_PATH: &str = "nux/built_in";

/// What every file has in reach without a `use`: why a send into a
/// mutation brought no answer, as `failure(bought)` gives it, its code one
/// of [`words::FAILURE_CODES`].
pub const BUILT_IN: &str = "\
shape Failure
  code: enum<\"offline\", \"timeout\", \"refused\", \"shape\", \"error\">
  reason: string
  message: string
";

/// Where each line of `text` starts in it, the first at 0.
fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at.saturating_add(1))).collect() // unmetered: the reader's pass over the files handed in
}

/// Where the reader refused text in a file: the places of its refusals,
/// the end of each block a refused line below it may belong to
/// ([`syn::File::left`]), as an empty place, and the members of a
/// component that a refused line among them may have taken as a
/// component's own, in file order, with those that touch or overlap made
/// one.
fn joined(parsed: &crate::syntax::Parsed) -> Vec<Span> {
    let mut places: Vec<Span> = parsed.refusals.iter().map(|refused| refused.at).collect(); // unmetered: what the reader refused, which the reader bounds
    places.extend(parsed.file.left.iter().map(|&end| Span::new(end, end))); // unmetered: as above
    // What a refused line among a component's members that may have been
    // a component's own line covers ([`syn::Broken::component`]): the
    // members below it may be that component's.
    for declaration in &parsed.file.declarations { // unmetered: as above
        if let syn::Declaration::Component(component) = declaration {
            places.extend(component.broken.iter().filter(|broken| broken.component).map(|broken| broken.span)); // unmetered: as above
        }
    }
    places.sort_unstable_by_key(|at| (at.start, at.end)); // unmetered: as above
    let mut joined: Vec<Span> = Vec::new();
    for at in places { // unmetered: what the reader refused, which the reader bounds
        match joined.last_mut() {
            Some(last) if at.start <= last.end => last.end = last.end.max(at.end),
            _ => joined.push(at),
        }
    }
    joined
}

/// Whether a place the reader refused lies within `span`, or touches it:
/// the one mark of a declaration or block that is incomplete
/// ([`Checker::incomplete`]). A search of `refused`, which is in order.
fn touches(refused: &[Span], span: Span) -> bool {
    let at = refused.partition_point(|line| line.end < span.start);
    refused.get(at).is_some_and(|line| line.start <= span.end)
}

/// The units of a file the reader refused a line of, or that a refused
/// line may have belonged to ([`syn::File::left`]), in file order. A unit
/// is the smallest of a component's member (a test among them) and a
/// declaration at the top of the file other than a component. Whatever
/// the checker would refuse inside one is not said: the line refused may
/// be what it lacks, or what it has twice, and is refused already. The
/// declarations and members are walked once, each with one search of
/// `refused`, and only when the reader refused something.
fn held(file: &syn::File, refused: &[Span]) -> Vec<Span> {
    if refused.is_empty() {
        return Vec::new();
    }
    let mut held = Vec::new();
    for declaration in &file.declarations { // unmetered: the reader's declarations, walked once before the meter is made
        let syn::Declaration::Component(component) = declaration else {
            held.push(declaration.span());
            continue;
        };
        held.extend(component.members.iter().map(syn::Member::span)); // unmetered: as above
    }
    held.extend(file.previews.iter().map(|preview| preview.span)); // unmetered: as above
    held.extend(file.people.iter().map(|person| person.span)); // unmetered: as above
    held.extend(file.takes.iter().map(|take| take.span)); // unmetered: as above
    held.sort_unstable_by_key(|span| (span.start, span.end)); // unmetered: as above
    held.retain(|unit| touches(refused, *unit));
    held
}

/// Whether the place `at` in `file` says nothing: it lies inside text the
/// reader refused, so that a refusal there would refuse that text again,
/// or inside a unit the reader left incomplete ([`held`]). A refusal about
/// a whole file, whose place is empty, is never held.
fn silent(refused: &[Span], held: &[Span], at: Span) -> bool {
    let inside = |spans: &[Span], whole: bool| {
        let before = spans.partition_point(|line| line.start <= at.start);
        before.checked_sub(1).and_then(|last| spans.get(last)).is_some_and(|line| if whole { at.end <= line.end } else { at.start <= line.end })
    };
    at.start != at.end && (inside(refused, true) || inside(held, false))
}

/// What the reader refused in `file`, as the checker keeps it, with the
/// reader's kind. Every id the reader gives is a kind's
/// ([`ids::READ`]), so the fallback is never taken.
fn from_reader(file: usize, refused: syn::Refused) -> Raised {
    let kind = ids::kind_of(refused.id).unwrap_or(ids::SYNTAX_UNEXPECTED);
    Raised { write: refused.write, ..Raised::new(file, refused.at, kind, refused.message, refused.fix) }
}

/// What a name at the top of a file, or brought in by `use`, denotes. Each
/// is a position in the checker's table of that kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Item {
    Shape(usize),
    TaggedEnum(usize),
    TypeAlias(usize),
    Resource(usize),
    Extern(usize),
    Send(usize),
    Function(usize),
    Fact(usize),
    Component(usize),
    Style(usize),
    /// An `event`, which the root hears on an `on` line.
    Event(usize),
    /// A tag a library declares, which a view writes as an element.
    Tag(usize),
    /// A name whose declaration or `use` was refused. Reading it refuses
    /// nothing more.
    Broken,
}

/// What a declaration at the top of a file is, as far as any place's
/// taking it goes: its kind, and for a send whether it has an answer
/// type. Every place that takes such declarations takes them by class
/// ([`near::takes_class`], [`Allow::takes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Shape,
    TaggedEnum,
    TypeAlias,
    Resource,
    /// A send with an answer type, sent into a mutation.
    Extern,
    /// A send with no answer type, written as a line.
    Send,
    /// A source, which a resource of the root asks.
    Source,
    Function,
    Fact,
    Component,
    Style,
    Event,
    /// A tag of the view a library declares.
    Tag,
}

/// Every class, each at its own position.
const CLASSES: [Class; 13] = [
    Class::Shape,
    Class::TaggedEnum,
    Class::TypeAlias,
    Class::Resource,
    Class::Extern,
    Class::Send,
    Class::Source,
    Class::Function,
    Class::Fact,
    Class::Component,
    Class::Style,
    Class::Event,
    Class::Tag,
];

/// The class of a declaration at the top of a file, read from its syntax:
/// what [`Checker::class`] gives for it once it is declared. A `theme`
/// and a `font` declare no name, and have none: a font's name is quoted
/// text, which only a `font-family` names.
fn declared_class(declaration: &syn::Declaration) -> Option<Class> {
    Some(match declaration {
        syn::Declaration::Component(_) => Class::Component,
        syn::Declaration::Shape(_) => Class::Shape,
        syn::Declaration::Enum(_) => Class::TaggedEnum,
        syn::Declaration::TypeAlias(_) => Class::TypeAlias,
        syn::Declaration::Resource(_) => Class::Resource,
        syn::Declaration::Send(send) => send_class(send),
        syn::Declaration::Function(_) => Class::Function,
        syn::Declaration::Derive(_) => Class::Fact,
        syn::Declaration::Style(_) => Class::Style,
        syn::Declaration::Event(_) => Class::Event,
        syn::Declaration::Tag(_) => Class::Tag,
        syn::Declaration::Operation(_)
        | syn::Declaration::Theme(_)
        | syn::Declaration::Font(_)
        | syn::Declaration::Keyframes(_)
        | syn::Declaration::Haptic(_) => return None,
    })
}

/// A send's class: one with an answer type is sent into a mutation. A
/// source is asked by a resource.
fn send_class(send: &syn::Send) -> Class {
    if send.source {
        Class::Source
    } else if send.answer.is_some() {
        Class::Extern
    } else {
        Class::Send
    }
}

/// What a declaration of `class` is, for a refusal that names it: "a
/// component".
fn denotes_class(class: Class) -> &'static str {
    match class {
        Class::Shape => "a shape",
        Class::TaggedEnum => "an enum",
        Class::TypeAlias => "a type",
        Class::Resource => "a resource",
        Class::Extern => "a send with an answer type",
        Class::Send => "a send with no answer type",
        Class::Source => "a `source`",
        Class::Function => "a function",
        Class::Fact => "a fact",
        Class::Component => "a component",
        Class::Style => "a style",
        Class::Event => "an event",
        Class::Tag => "a tag",
    }
}

/// What a name declared in a component denotes, by position among the
/// component's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Member {
    Prop(usize),
    State(usize),
    Derive(usize),
    Action(usize),
    /// A task of the root, by position among its tasks.
    Task(usize),
    /// A `mutation` of the root, by position among its mutations.
    Mutation(usize),
    /// A `resource` of the root that asks a source, by position among
    /// them.
    Read(usize),
}

/// A declaration exported by a file (either directly via `export` / default
/// public visibility, or transitively via `export use ... from "..."`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Exported {
    Item(Item),
    Theme(usize),
    Keyframes(usize),
    Haptic(usize),
}

struct FileInfo<'a> {
    path: &'a str,
    shipped: bool,
    /// An external `.pr` declaration library module.
    external: bool,
    /// Owning external package name (`Some("workspace/ui")` for package files, `None` for local/shipped).
    package: Option<&'a str>,
    /// Whether this external module is package-private (not exposed in `[exports]`).
    private_module: bool,
    /// A Luau drawing script (`.luau`), never read as `.pr`.
    script: bool,
    /// A WGSL shader source (`.wgsl`), never read as `.pr`.
    shader: bool,
    /// A test file ([`Source::test_file`]).
    test_file: bool,
    handed: usize,
    /// Refused as a whole by the reader ([`Source::unread`]).
    unread: bool,
    /// Where the reader refused text in it ([`Source::refused`]).
    refused: &'a [Span],
    /// Its units the reader left incomplete ([`Source::held`]).
    held: &'a [Span],
    /// Whether a line the reader refused at its top may have declared a
    /// name it did not read ([`syn::Broken::more`]).
    lost: bool,
    /// Whether it brings in a name that is broken where it is declared, or
    /// from a file the reader refused as a whole.
    brings_broken: bool,
    syntax: &'a syn::File,
    /// Its text and where each line starts ([`Source::text`]).
    text: &'a str,
    lines: &'a [usize],
    /// The file's own declarations.
    declared: HashMap<&'a str, Item>,
    /// Names of program-global declarations (`theme`, `keyframes`, `haptic`)
    /// declared in this file, used to distinguish `use.not_exported` from
    /// `name.unknown`.
    declared_globals: HashSet<&'a str>,
    /// The file's own directly exported declarations (before `export use`
    /// re-exports are merged in [`Checker::bring_in`]).
    own_exports: HashMap<&'a str, Exported>,
    /// Its components, in the order written.
    components: Vec<usize>,
    /// Its own declarations and what its `use`s bring in.
    scope: HashMap<&'a str, Item>,
}

impl FileInfo<'_> {
    fn is_library(&self) -> bool {
        self.shipped || self.external
    }
}

/// A list of an enum's values written in place, `enum<"a", "b">`: its
/// members in the order written, and its set. The same members in the
/// same order are one list wherever they are written
/// ([`Checker::enumeration`]).
struct EnumInfo {
    members: Vec<String>,
    set: usize,
}

/// A set of an enum's values: its members, a value being its position, and
/// each member's position by its text. Every list of the same members, in
/// whatever order, is of one set; its order is the first list of it met
/// ([`Checker::enumeration`]), and is the checker's own: the plan holds a
/// value as its word.
struct SetInfo {
    members: Vec<String>,
    values: HashMap<String, usize>,
}

struct ShapeInfo<'a> {
    file: usize,
    syntax: &'a syn::Shape,
    label: Option<String>,
    fields: Vec<FieldDecl>,
    defaults: Vec<Option<std::rc::Rc<out::Expr>>>,
    by_name: HashMap<&'a str, usize>,
}

struct ResourceInfo<'a> {
    file: usize,
    syntax: &'a syn::Resource,
    /// The side whose host hands it in: the one written, or `client`
    /// ([`Checker::resource_place`]).
    side: Side,
    /// `None` when its type was refused.
    ty: Option<Ty>,
    /// Optional parsed `needs` capabilities on a library resource.
    needs: Option<crate::DeclaredNeeds>,
}

/// The parameters of a function or a send.
struct Signature<'a> {
    parameters: Vec<FieldDecl>,
    /// Each parameter's name as its declaration writes it, by the same
    /// position: what a value that misses its type names as the
    /// declaration ([`expected::Expected::declared`]).
    written: Vec<&'a syn::Name>,
    by_name: HashMap<&'a str, usize>,
    /// How many parameters a call must give: those that are not optional.
    required: usize,    /// Whether a parameter takes a shape each call states (`Ty::Stated`).
    stated: bool,
}

/// Whether a declaration's parameters may leave out their types: only a
/// `source` or `send` line the host answers, with no steps beneath it,
/// whose calls each state the shape the value has. Anywhere else a type
/// left out is refused (`parameter.type_missing`), written from where the
/// declaration starts.
#[derive(Clone, Copy)]
enum Untyped {
    Stated,
    Refused(Pos),
}

impl Untyped {
    /// A `source` or `send` line: stated with no steps beneath it.
    fn of_send(send: &syn::Send) -> Untyped {
        if send.body.is_some() { Untyped::Refused(send.span.start) } else { Untyped::Stated }
    }
}

/// A send with an answer type.
struct ExternInfo<'a> {
    file: usize,
    syntax: &'a syn::Send,
    signature: Signature<'a>,
    place: Side,
    /// The type of its answer, once resolved: [`poison`] until then, and
    /// where it is refused; none for a source that leaves it to each read
    /// of it to say.
    answer: Option<Ty>,
    /// Declared with `source`: a resource asks it, and nothing sends it.
    source: bool,
    /// The shapes its calls hand its parameters with no type.
    handed: out::Handed,
    /// Optional parsed `needs` capabilities on a library extern.
    needs: Option<crate::DeclaredNeeds>,
}

/// An `event`, which the root hears on an `on` line.
struct EventInfo<'a> {
    file: usize,
    syntax: &'a syn::Event,
    /// Its values, as parameters: what a test's `event` step gives by
    /// name.
    signature: Signature<'a>,
    place: Side,
}

/// A send with no answer type.
struct SendInfo<'a> {
    file: usize,
    syntax: &'a syn::Send,
    signature: Signature<'a>,
    place: Side,
    /// The shapes its calls hand its parameters with no type.
    handed: out::Handed,
    /// Optional parsed `needs` capabilities on a library send.
    needs: Option<crate::DeclaredNeeds>,
}

struct FunctionInfo<'a> {
    file: usize,
    syntax: &'a syn::Function,
    signature: Signature<'a>,
    returns: Ty,
    body: Option<out::Expr>,
}

/// A derive of the root, a fact or a function body, by position: what the
/// walk of [`Checker::prepared`] follows from one value into another. A
/// resource of the root that asks a source, by position, is followed into
/// its arguments and its `when` only by [`Checker::reads_unsaved`]. What a
/// view's `match` matched, by the id of its case name, is followed from a
/// read of that name ([`Checker::matched_subject`]); what a `match` in the
/// value walked matched is lent to its case names by the id, by a walk
/// that reads it only where they are read ([`Checker::lend_matched`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Walked {
    Derive(usize),
    Fact(usize),
    Function(usize),
    Read(usize),
    Matched(usize),
}

/// What a walk through [`Checker::settled`] has found so far: what each
/// derive of the root, fact and function body it has settled reads (for
/// [`Checker::prepared`], whether it reads the person's device; for
/// [`Checker::reads_phone_fact`], what only the person's device knows
/// that it reads), so each is settled once however many read it; what
/// the walk of a `match` in a value lent its case names
/// ([`Checker::lend_matched`]); the
/// ones being settled now, which read [`Settles::LOOPING`] to anything
/// that reads them meanwhile; and each one the value being walked read
/// that is neither, which the walk settles next, from a list of its own,
/// never by calling itself.
#[derive(Default)]
pub(super) struct Prepared<V = bool> {
    known: HashMap<Walked, V>,
    settling: HashSet<Walked>,
    wanted: Vec<Walked>,
}

/// What one walk through [`Checker::settled`] finds for a value.
pub(super) trait Settles: Clone {
    /// What one being settled reads to anything that reads it meanwhile:
    /// the checker refuses that loop elsewhere.
    const LOOPING: Self;
    /// What a derive, fact or function with no body, or a refused one,
    /// reads.
    const BODILESS: Self;
    /// What one not settled yet reads for now, while it waits its turn.
    const NOTHING: Self;
    /// Whether this is found, so what reads it is settled at once.
    fn found(&self) -> bool;
}

/// Whether a value reads something that can change on the person's
/// device ([`Checker::reads_device`]). What is not known reads it.
impl Settles for bool {
    const LOOPING: Self = true;
    const BODILESS: Self = true;
    const NOTHING: Self = false;
    fn found(&self) -> bool {
        *self
    }
}

/// The first thing only the person's device knows that a value reads
/// ([`Checker::reads_phone_fact`]). What is not known reads none: a
/// refused value is refused already.
impl Settles for Option<PhoneRead> {
    const LOOPING: Self = None;
    const BODILESS: Self = None;
    const NOTHING: Self = None;
    fn found(&self) -> bool {
        self.is_some()
    }
}

/// Whether a value reads something other than state
/// ([`Checker::reads_outside`]): what a side knows with no Experience
/// open. What is not known reads it: a refused value is refused already.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Outside(pub bool);

impl Settles for Outside {
    const LOOPING: Self = Outside(false);
    const BODILESS: Self = Outside(true);
    const NOTHING: Self = Outside(false);
    fn found(&self) -> bool {
        self.0
    }
}

/// Whether a value reads a fact as it is ([`Checker::reads_bare_fact`]):
/// what [`Outside`] finds, with what `since` is handed left out. What is
/// not known reads one, as for [`Outside`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Bare(pub bool);

impl Settles for Bare {
    const LOOPING: Self = Bare(false);
    const BODILESS: Self = Bare(true);
    const NOTHING: Self = Bare(false);
    fn found(&self) -> bool {
        self.0
    }
}

/// Whether a value changes a router so it may show a component that was
/// not showing ([`Checker::grows_router`]). What is not known does not: a
/// refused value is refused already.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Grows(pub bool);

impl Settles for Grows {
    const LOOPING: Self = Grows(false);
    const BODILESS: Self = Grows(false);
    const NOTHING: Self = Grows(false);
    fn found(&self) -> bool {
        self.0
    }
}

/// Whether a value reads the clock, `since` of anything
/// (`reads_clock` in `check::flow`). What is not known reads none: it is
/// kept as written, and the machine reads it as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Clock(pub bool);

impl Settles for Clock {
    const LOOPING: Self = Clock(false);
    const BODILESS: Self = Clock(false);
    const NOTHING: Self = Clock(false);
    fn found(&self) -> bool {
        self.0
    }
}

/// The two readings of one walk ([`Checker::outside_read`]): whether what
/// `since` is handed counts, and the answer made from a yes or no.
trait Reading: Settles {
    /// Whether what `since` is handed is read.
    const SINCE: bool;
    fn of(found: bool) -> Self;
}

impl Reading for Outside {
    const SINCE: bool = true;
    fn of(found: bool) -> Self {
        Outside(found)
    }
}

impl Reading for Bare {
    const SINCE: bool = false;
    fn of(found: bool) -> Self {
        Bare(found)
    }
}

/// The first state of the root that may not be saved which a value reads
/// ([`Checker::reads_unsaved`]). What is not known reads none: a refused
/// value is refused already.
impl Settles for Option<UnsavedRead> {
    const LOOPING: Self = None;
    const BODILESS: Self = None;
    const NOTHING: Self = None;
    fn found(&self) -> bool {
        self.is_some()
    }
}

/// A read of a state of the root that may not be saved
/// ([`Checker::unsaveable`]), by a value whose reads are saved
/// ([`Checker::reads_unsaved`]): the state, where the value walked reads
/// it (the read of the derive or resource it reads it through, or the read
/// itself), and, when it reads the state only through one field of the
/// state's shape, that field by position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct UnsavedRead {
    pub state: usize,
    pub at: Span,
    pub field: Option<usize>,
}

/// The first read of ephemeral entry presentation state (`e.presented`) that a
/// saved condition reads (`Checker::reads_presented`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PresentedRead {
    pub at: Span,
}

impl Settles for Option<PresentedRead> {
    const LOOPING: Self = None;
    const BODILESS: Self = None;
    const NOTHING: Self = None;
    fn found(&self) -> bool {
        self.is_some()
    }
}

/// Something only the person's device knows, which the server is never
/// told: a `resource client`, or a
/// read of a component (`resource annual = product(…)`) that asks a
/// `source client`, by the component and the read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PhoneFact {
    Resource(usize),
    Read(usize, usize),
}

/// A read of what only the person's device knows ([`Checker::reads_phone_fact`]):
/// what it reads, however far down, and where the value walked reads it,
/// the read of the derive, fact or function it reads it through, or the
/// read itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PhoneRead {
    pub fact: PhoneFact,
    pub at: Span,
}

struct FactInfo<'a> {
    file: usize,
    syntax: &'a syn::Derive,
    /// `None` until typed, and while it is read inside its own loop.
    ty: Option<Ty>,
    value: Option<out::Expr>,
    server: bool,
}

struct ComponentInfo<'a> {
    file: usize,
    syntax: &'a syn::Component,
    root: bool,
    explicitly_exported: bool,
    members: HashMap<&'a str, Member>,
    /// The names of its members whose lines the reader refused, where no
    /// member it read is named so ([`syn::Broken`]).
    broken: HashSet<&'a str>,
    /// Whether a member line the reader refused may have declared a name
    /// it did not read.
    lost: bool,
    prop_syntax: Vec<&'a syn::Field>,
    props: Vec<FieldDecl>,
    prop_defaults: Vec<Option<std::rc::Rc<out::Expr>>>,
    /// The word `props` that declares them, for a refusal that lists them.
    props_span: Option<Span>,
    /// Where it declares the unnamed default `slot`, when it accepts direct
    /// child elements from its use sites.
    slot: Option<Span>,
    /// All declared slots (unnamed default slot and named `slot <name>`
    /// declarations) in declaration order, with `has_fallback` updated after
    /// checking the component's view.
    slots: Vec<out::SlotDecl>,
    /// Named slots declared on this component (`name -> declaration span`).
    named_slots: HashMap<&'a str, Span>,
    /// Whether any expression in this component calls `has_slot(...)`.
    uses_has_slot: bool,
    state_syntax: Vec<&'a syn::State>,
    /// What each state was written with, when it was: `state x: T = …`.
    state_declared: Vec<Option<Ty>>,
    state_types: Vec<Option<Ty>>,
    state_values: Vec<Option<out::Expr>>,
    derive_syntax: Vec<&'a syn::Derive>,
    derive_types: Vec<Option<Ty>>,
    derive_values: Vec<Option<out::Expr>>,
    derive_server: Vec<bool>,
    value_order: Vec<out::Value>,
    action_syntax: Vec<&'a syn::Action>,
    receives: Vec<Vec<FieldDecl>>,
    actions: Vec<flow::ActionWork>,
    /// The component each route of the table shows, by the row of the
    /// root's view that shows it: `None` when it was refused.
    route_components: Vec<Option<usize>>,
    /// Its `on` lines, as written.
    hearing_syntax: Vec<&'a syn::Hearing>,
    /// Each `on` line that checked, the event it hears, by position in
    /// the checker's table, and its action as written: what a test's
    /// `event` step finds, and where `event.away` points.
    hearings: Vec<(out::HearingDecl, usize, Span)>,
    task_syntax: Vec<&'a syn::Task>,
    tasks: Vec<out::TaskDecl>,
    /// For each of `tasks`, by the same position, what only the person's
    /// device knows that its `when` or key reads, and whether its `when`
    /// reads it: what `task.here` and `task.device_timer` name.
    task_phone: Vec<Option<(PhoneRead, bool)>>,
    mutation_syntax: Vec<&'a syn::Mutation>,
    mutations: Vec<out::MutationDecl>,
    /// Its resources that ask a source, as written.
    read_syntax: Vec<&'a syn::Asked>,
    /// The source each asks, once resolved: `None` where it was refused.
    read_sources: Vec<Option<usize>>,
    /// The type each reads as, its source's answer: [`poison`] where it
    /// was refused.
    read_types: Vec<Ty>,
    /// Whether each resource's `when` or arguments read something only
    /// the server works out, as [`Self::derive_server`] for a derive:
    /// what reads the resource reads that too.
    read_server: Vec<bool>,
    /// Whether each resource's `when` and arguments are checked, and what
    /// they were checked as: `None` where they were refused.
    read_checked: Vec<bool>,
    read_decls: Vec<Option<out::ReadDecl>>,
    reads: Vec<out::ReadDecl>,
    view_syntax: Option<&'a [syn::Node]>,
    view: Vec<out::ViewNode>,
    /// The root's router, in a table program, once its view is checked.
    router: Option<out::RouterDecl>,
    /// Every `id` in its view, and where it is, once the view is checked
    /// ([`headings::IdPlace`]).
    ids: HashMap<&'a str, headings::IdPlace>,
    tests: Vec<out::TestDecl>,
    /// Its `animator`, as written: the first, a second refused
    /// (`animator.twice`).
    animator_syntax: Option<&'a syn::Animator>,
    /// Its `animator`, once checked ([`animator`]).
    animator: Option<out::AnimatorDecl>,
    /// Tags a library declares with `host=`, written in its view.
    host_tags: Vec<out::HostTagDecl>,
    /// Whether this non-root component's `view` syntax writes a
    /// `recording-device` element anywhere beneath it, known before its
    /// members are walked.
    recording_syntax: bool,
    /// Internal metadata parallel to `host_tags` (tag declaration index and
    /// view-tree steps of the enclosing element).
    host_tag_meta: Vec<tags::HostTagMeta>,
    /// External-library host widget tags instantiated in this component's production view:
    /// `(declared_tag_index, tag_span)`.
    pub(super) library_widget_uses: Vec<(usize, Span)>,
    /// Recording metadata when this component is a valid recording.
    recording: Option<out::RecordingInfo>,
}

/// A `style`, and its look once worked out ([`look`]).
struct StyleInfo<'a> {
    file: usize,
    syntax: &'a syn::Style,
    /// Each property once, with its value: those of the style it starts
    /// from first, then its own, each of its own replacing the one of the
    /// same name; a `padding` or `margin` as its four sides. Empty until
    /// worked out, and for a style that starts from itself.
    look: Vec<look::Row<'a>>,
    /// The same for its `:disabled` part.
    disabled: Vec<look::Row<'a>>,
    /// The same for its `:checked` part.
    checked: Vec<look::Row<'a>>,
    /// The same for its `:active` part, mapped to its `LayoutCssStyle` keys.
    active: Vec<look::Row<'a>>,
    /// The same for its `:hover` part (`profile = "app"` only).
    hover: Vec<look::Row<'a>>,
    /// The same for its `:focus-visible` part (`profile = "app"` only).
    focus_visible: Vec<look::Row<'a>>,
    /// The style it starts from, once worked out: none for a style that
    /// starts from itself.
    base: Option<usize>,
    /// Whether an element takes it, itself or through a style that starts
    /// from it.
    taken: Cell<bool>,
    /// Whether an `input` with a `placeholder=` takes it so: its
    /// `::placeholder` colors something (`placeholder.unused`).
    hinted: Cell<bool>,
}

/// Visibility scope of a resolved theme color token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum TokenVisibility<'a> {
    /// Part of the public merged theme (visible wherever `theme_visible_in(file)` holds).
    Public,
    /// Private to an unexported library package (`info.package == Some(pkg)`).
    Package(&'a str),
    /// Private to one local file that used explicit `export` without exporting `theme`.
    File(usize),
}

/// A token of the theme.
pub(super) struct TokenInfo<'a> {
    pub(super) syntax: &'a syn::ThemeToken,
    pub(super) visibility: TokenVisibility<'a>,
}

/// One top-level `theme` (or `theme from "<module>"`) declaration recorded in Phase 2
/// and merged in [`Checker::resolve_themes`].
pub(super) struct ThemeDecl<'a> {
    pub(super) file: usize,
    pub(super) package: Option<&'a str>,
    pub(super) syntax: &'a syn::Theme,
    pub(super) exported: bool,
    pub(super) package_visible: bool,
}

/// A font, declared with `font` in any file and known in every file of
/// the Experience ([`look`]).
struct FontInfo<'a> {
    file: usize,
    syntax: &'a syn::Font,
    /// Its faces, the lightest first. Empty when the reader refused a line
    /// of it or the checker refused a file of it: nothing draws in it, and
    /// a text that names it is not refused again.
    faces: Vec<look::Face<'a>>,
}

/// Owning declaration of a production `resource` or top-level `derive` (`fact`)
/// read recorded during expression checking, used by [`Checker::check_capabilities`]
/// to compute exact declaration-level capability reachability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CapabilityOwner {
    Component(usize),
    ComponentDerive(usize, usize),
    Fact(usize),
    Steps(usize),
    Operation(usize),
    File(usize),
}

/// Reflected keyable property contract for a `<shader>`, `<model3d>`, or
/// `<scene3d>` element.
#[derive(Clone)]
pub(super) enum GraphicsContract {
    Model3d,
    Shader {
        path: String,
        analysis: std::rc::Rc<crate::wgsl::WgslAnalysis>,
    },
    Scene3d {
        script: String,
        analysis: std::rc::Rc<crate::luau::Scene3dAnalysis>,
    },
}

/// Resolution state of a top-level `type` alias.
#[derive(Debug, Clone)]
enum AliasState {
    Pending,
    Resolved(Option<Ty>),
}

/// Top-level `[export] type Name = Type` declaration being resolved.
struct TypeAliasInfo<'a> {
    file: usize,
    syntax: &'a syn::TypeAlias,
    state: AliasState,
}

pub(super) struct VariantInfo<'a> {
    pub(super) syntax: &'a syn::EnumVariant,
    pub(super) fields: Vec<out::FieldDecl>,
}

pub(super) struct TaggedEnumInfo<'a> {
    pub(super) file: usize,
    pub(super) syntax: &'a syn::EnumDecl,
    pub(super) variants: Vec<VariantInfo<'a>>,
    pub(super) by_name: HashMap<&'a str, usize>,
}

pub(crate) struct Checker<'a> {
    files: Vec<FileInfo<'a>>,
    enums: Vec<EnumInfo>,
    /// Each enum written in place, by its members in order
    /// ([`Self::enumeration`]).
    interned: HashMap<Vec<String>, usize>,
    sets: Vec<SetInfo>,
    /// Each set, by a key the same for every order of its members
    /// ([`set_key`]): the sets that share it.
    set_of: HashMap<u64, Vec<usize>>,
    shapes: Vec<ShapeInfo<'a>>,
    pub(super) tagged_enums: Vec<TaggedEnumInfo<'a>>,
    type_aliases: Vec<TypeAliasInfo<'a>>,
    /// Whether each shape holds an entry of the stack, in a field or in a
    /// shape a field holds, however deep; empty until the shapes are
    /// resolved ([`Self::shape_entries`]).
    shape_entries: Vec<bool>,
    /// Whether each tagged enum holds an entry.
    tagged_enum_entries: Vec<bool>,
    /// Whether each shape directly or transitively holds a declared `enum Name`
    /// (`Ty::TaggedEnum`), used to reject nested host-boundary escapes in v1.
    pub(super) shape_tagged_enums: Vec<bool>,
    /// How deep each shape's deepest value is ([`types::depth`]); empty
    /// until the shapes are resolved ([`Self::shape_depths`]), and 1 for a
    /// shape refused for its depth, so what holds it is not refused again.
    shape_depths: Vec<u32>,
    /// How deep each tagged enum's deepest value is ([`types::depth`]).
    tagged_enum_depths: Vec<u32>,
    resources: Vec<ResourceInfo<'a>>,
    externs: Vec<ExternInfo<'a>>,
    sends: Vec<SendInfo<'a>>,
    events: Vec<EventInfo<'a>>,
    functions: Vec<FunctionInfo<'a>>,
    operations: Vec<operations::OperationInfo<'a>>,
    facts: Vec<FactInfo<'a>>,
    fact_order: Vec<usize>,
    components: Vec<ComponentInfo<'a>>,
    styles: Vec<StyleInfo<'a>>,
    /// The tags the libraries a `use` reaches declare, in the order
    /// declared ([`tags`]).
    tags: Vec<tags::TagInfo<'a>>,
    /// The tags of a view waiting for the whole view to be checked, to go
    /// with the element each names ([`Checker::place_tags`]).
    placed_tags: Vec<tags::Placed<'a>>,
    /// `shader-effect` tags written with `target="id"`, waiting to attach to
    /// their target element in [`Checker::place_tags`].
    placed_shader_effects: Vec<tags::PlacedShaderEffect<'a>>,
    /// `shader-paint` tags written with `target="id"`, waiting to attach to
    /// their target element in [`Checker::place_tags`].
    placed_shader_paints: Vec<tags::PlacedShaderPaint<'a>>,
    /// `shader-effect` tags nested directly inside the current parent element.
    child_shader_effects: Vec<out::ShaderEffect>,
    /// `shader-paint` tag nested directly inside the current parent element.
    child_shader_paint: Option<out::ShaderPaint>,
    /// Nesting depth inside conditional `if` / `match` view arms.
    in_conditional_branch: u32,
    /// Conditional branch depth at which the current `view_holder` element was entered.
    holder_branch_depth: u32,
    /// Host-tag attributes of type `id` waiting for the whole view to be
    /// checked ([`Checker::place_tags`]).
    placed_host_ids: Vec<tags::PlacedHostId<'a>>,
    /// Host-tag attributes of type `element-id` waiting for every route's
    /// view to be checked ([`Checker::check_host_element_ids`]).
    pending_host_targets: Vec<tags::PendingElementId<'a>>,
    /// Inline `svg` drawings whose box sizing succeeded during `views()`,
    /// deferred until after `animators()` and `headings()` so outer
    /// animations and component `animator` states can target inner parts
    /// before walking shapes, transforms, paints, and morphed paths
    /// ([`Checker::finalize_svgs`]).
    pending_svgs: Vec<svg::PendingSvg<'a>>,
    /// The tag of the element whose lines a view is being read beneath,
    /// none at the top of a view: where a library's tag stands.
    view_holder: Option<&'a str>,
    /// Enclosing elements while walking a view, outermost first, for
    /// recording where each host tag stands.
    view_parents: Vec<out::HostTagParent>,
    /// View-tree steps (`headings::Step`) to the enclosing element while
    /// walking a view, so headings can check whether a host tag is beneath a
    /// player.
    view_steps: Vec<headings::Step>,
    /// Child position among siblings while walking a view.
    view_child_index: usize,
    /// The tokens of the program's effective merged `theme`, in the order resolved.
    tokens: Vec<TokenInfo<'a>>,
    /// Public merged theme tokens by name.
    token_names: HashMap<&'a str, usize>,
    /// Private (unexported package or file-private) tokens keyed by `(visibility, name)`
    /// so same-named private tokens across distinct packages never collide.
    private_token_names: HashMap<(TokenVisibility<'a>, &'a str), usize>,
    /// The file and the word of the primary `theme`, if any.
    theme: Option<(usize, Span)>,
    /// All per-package/app `theme` declarations collected during Phase 2.
    theme_decls: Vec<ThemeDecl<'a>>,
    /// Explicit `use theme from "..."` imports `(importing_file, origin_file, span)`.
    theme_imports: Vec<(usize, usize, Span)>,
    /// Files where the merged `theme` tokens are visible (computed in `resolve_themes`).
    theme_visible_files: HashSet<usize>,
    /// Whether any declared `theme` is publicly exported across package boundaries.
    theme_exported: bool,
    /// Whether the declared `theme` is visible to sibling modules in its owning package.
    theme_package_visible: bool,
    /// When `Some(pkg)`, handed-in files are checked as a standalone `[lib]` package.
    library_package: Option<&'a str>,
    /// Direct dependency allowlist per package (`""` = root app), copied from [`ModuleIndex`].
    direct_deps: HashMap<String, HashSet<String>>,
    /// The Experience's fonts, in the order declared, and each by its
    /// name as written: one declared alike in two files is one.
    fonts: Vec<FontInfo<'a>>,
    font_names: HashMap<&'a str, usize>,
    /// The Experience's `keyframes` blocks, in the order declared, and
    /// each by its name: one name in any file names it ([`motion`]).
    keyframes: Vec<motion::KeyframesInfo<'a>>,
    keyframes_names: HashMap<&'a str, usize>,
    /// The Experience's top-level `haptic` declarations (preset aliases and
    /// reusable multi-pulse patterns), in the order declared, and each by its
    /// name: one name in any file names it ([`motion`]).
    haptics: Vec<motion::HapticInfo<'a>>,
    haptic_names: HashMap<&'a str, usize>,
    /// Headings (`(keyframes_index, heading_index)`) whose frame keys were
    /// deferred during `keyframes_blocks` because their block and `id` may
    /// target a host-read tag; undeferred before any element or SVG part
    /// inspects them, with any remaining non-host headings resolved in
    /// `headings()`.
    deferred_headings: Vec<(usize, usize)>,
    /// Deferred headings whose element-heading resolution raised refusals, so
    /// later consumers do not double-check a broken heading.
    deferred_failed: HashSet<(usize, usize)>,
    /// Flat `keyframes` blocks (`block_index`) whose frame keys were deferred
    /// during `keyframes_blocks` because a `<shader>`, `<model3d>`, or `<scene3d>`
    /// plays them directly.
    deferred_flat_blocks: Vec<usize>,
    /// Deferred flat blocks whose plain-box resolution raised refusals.
    deferred_flat_failed: HashSet<usize>,
    /// Lazily-built per-component reachability index for Phase 8 test element `id` resolution.
    test_id_index: Option<test::ComponentIdIndex>,
    /// Deferred flat blocks resolved by at least one graphics element.
    resolved_graphics_flat: HashSet<usize>,
    /// Deferred headings `(keyframes_index, heading_index)` resolved by a
    /// graphics element's own `animation=` / `-primer-enter-animation=` /
    /// `-primer-exit-animation=`.
    resolved_graphics_headings: HashSet<(usize, usize)>,
    /// Graphics element contracts keyed by `ElementDecl::span`, used when
    /// resolving joined `keyframes` headings targeting `<shader>`, `<model3d>`,
    /// or `<scene3d>` elements.
    graphics_contracts: HashMap<Span, GraphicsContract>,
    /// How many sides of a view's `if` or cases of its `match` hold the
    /// element being checked: an animation that plays once is refused
    /// there (`animation.in_if`).
    in_side: usize,
    /// While a paragraph's lines are checked: the looks of the paragraph
    /// each of its runs takes where it gives none of its own
    /// ([`crate::checked::ElementDecl::run`]).
    paragraph: Option<Vec<out::AttributeDecl>>,
    /// The paragraph's looks, handed to the next element checked when it
    /// is one of its runs, and taken by it as it starts.
    run_of: Option<Vec<out::AttributeDecl>>,
    /// How many `animation=` have been read: the next one's clock
    /// ([`crate::checked::Animation::clock`]).
    clocks: usize,
    /// Whether the value of the look being read is a frame's, which is one
    /// value when the file compiles ([`Checker::varies`]): an edit to it is
    /// offered only when what it writes is ([`Checker::look_edit`]).
    in_frame: bool,
    /// Whether the reading of the look under way offers no edit: a trial
    /// reading, which reads back what an edit would write
    /// ([`Checker::reads_back`]), or the reading of text worked out, where
    /// nothing is written to edit. While it is set the reader builds no
    /// edit and reads none back, so no reading starts another.
    edits_off: bool,
    root: usize,
    needs_server: bool,
    /// Active closed package catalog specification (`CheckOptions::catalog`).
    pub(super) catalog: crate::CatalogSpec<'a>,
    /// Whether the standalone compile-time gate (`catalog.is_standalone()`) is active.
    pub(super) standalone: bool,
    /// Optional declared capability allowlist from `nux.toml` `[capabilities].required`.
    pub(super) declared_capabilities: Option<&'a [&'a str]>,
    /// True while checking non-production sections (`previews`, `people`, `tests`, `call_tests`).
    pub(super) in_non_production: bool,
    /// Active top-level `derive` (`fact`) index while [`Self::facts`] checks its expression.
    pub(super) current_fact: Option<usize>,
    /// Active non-root component `(component, derive)` while [`Self::starts_and_derives`] checks it.
    pub(super) current_derive: Option<(usize, usize)>,
    /// Recorded production reads of top-level `resource` declarations:
    /// `(owner, use_file, use_span, resource_index)`.
    pub(super) resource_reads: Vec<(CapabilityOwner, usize, Span, usize)>,
    /// Recorded production reads of top-level `derive` (`fact`) declarations:
    /// `(owner, fact_index)`.
    pub(super) fact_reads: Vec<(CapabilityOwner, usize)>,
    /// Recorded production reads of non-root component `derive` declarations:
    /// `(owner, component_index, derive_index)`.
    pub(super) derive_reads: Vec<(CapabilityOwner, usize, usize)>,
    /// Derived deduplicated sorted capability IDs computed by [`Self::check_capabilities`].
    pub(super) required_capabilities: Vec<String>,
    /// Unused capabilities declared on `export operation` `needs` clauses.
    pub(super) operation_unused_needs: Vec<out::UnusedOperationNeed>,
    /// Non-blocking independent server-read advisory groups (`#10`).
    pub(super) server_read_advisories: Vec<crate::read_deps::ServerReadGroup>,
    /// Whether to record provably redundant `some(x)` spans (`CheckOptions::collect_redundant_some`).
    pub(super) collect_redundant_some: bool,
    /// Provably redundant `some(x)` spans collected during checking (`#11`).
    pub(super) redundant_somes: Vec<out::RedundantSome>,
    /// Deduplicated sorted external-library host widget tag names instantiated in production views.
    pub(super) used_library_widgets: std::collections::BTreeSet<String>,
    /// Structural admission budget for this check (`CheckOptions::budget`).
    pub(super) budget: primer_plan::AdmissionBudget,
    /// Declared deployment targets from `CheckOptions::targets`.
    pub(super) targets: Vec<String>,
    /// Whether trusted host escape hatches (`hatch=` and `data-*`) are admitted.
    pub(super) allow_hatches: bool,
    /// Whether custom host module tags from `[modules]` are admitted.
    pub(super) allow_host_modules: bool,
    /// Registered custom host module tags from `nux.toml` `[modules]`
    /// (always empty when `allow_host_modules` is `false`), indexed once for O(1) lookup.
    pub(super) host_modules: HashSet<&'a str>,
    refusals: Vec<Raised>,
    /// The `limit.work` refusal that names what spent the work, where the
    /// place that spent it knows (a drawing's dashes, [`svg`]): said in
    /// place of the general one, about the whole root file.
    ran_out_at: Option<Raised>,
    /// The one work meter of this `check` call ([`meter`]).
    meter: &'a Meter,
    /// How many sets this call has looked a name over in ([`near`]).
    lookups: Cell<usize>,
    /// How many times this call has looked over what is in reach for a
    /// remedy that offers a name in reach ([`near`]): at most
    /// [`crate::limits::MAX_LOOKUPS`], past which none is offered.
    reach_lookups: Cell<usize>,
    /// The declarations at the top of files, for a read a file lacks
    /// ([`lacks`]).
    tops: lacks::Tops<'a>,
    /// The names of declarations at the top of files whose lines the
    /// reader refused: a read of one elsewhere may be meant for it.
    broken_tops: HashSet<&'a str>,
    /// Whether a declaration at the top of a file that the reader refused
    /// may have declared a name it did not read.
    tops_lost: bool,
    /// The built-in `Failure` shape, by position in its table, and the
    /// enum of its `code` ([`words::FAILURE_CODES`]), once declared.
    built_in: Option<(usize, EnumId)>,
    /// The enum of [`words::ROLE_WORDS`], once made: the type of `role=`,
    /// made where a `role=` is first checked.
    pub(super) role: Option<EnumId>,
    /// The folder's other files, handed in beside the source files, in the
    /// order of their paths: what an `image` names ([`view`]).
    assets: &'a [crate::Asset<'a>],
    /// The drawings of the icons a `symbol` may name, handed in beside
    /// them, in the order of their sets and names ([`view`]).
    drawings: &'a [crate::Drawing<'a>],
    /// Chosen generated pictures handed in beside the folder's files.
    resolved_media: &'a [crate::ResolvedMedia<'a>],
    /// Publish-time media steps discovered during [`Self::media_assets`].
    media_steps: Vec<crate::media::MediaStep>,
    /// Source `(file, span)` for each entry in [`Self::media_steps`], 1:1.
    media_step_places: Vec<(FileId, Span, Option<usize>)>,
    /// Statically resolved `MediaStep` indices observed per component during
    /// [`Self::views`], filtered to production-reachable components in
    /// [`Self::collect_used_media_steps`].
    view_resolved_media_steps: std::collections::BTreeMap<usize, std::collections::BTreeSet<usize>>,
    /// Indices into [`Self::media_steps`] transitively referenced by reachable
    /// production views, shaders, canvases, or 3D scenes.
    used_media_steps: std::collections::BTreeSet<usize>,
    /// Summary rows for `nux check`'s media list.
    media_summary: Vec<crate::media::MediaSummaryRow>,
    /// `source server` bodies used only at publish time for media assets.
    media_only_steps: Vec<StepsOf>,
    /// Component prop bindings `(component, prop)` that receive publish-time
    /// media values across every use of that component (production + preview).
    media_props: std::collections::BTreeMap<(usize, usize), media::MediaPropValues>,
    /// Production-only component prop bindings `(component, prop)`, strictly
    /// isolated from top-level `preview` uses (`UNIV-8327`).
    prod_media_props: std::collections::BTreeMap<(usize, usize), media::MediaPropValues>,
    /// Components reachable from `self.root` or any `preview` target after
    /// dead-branch pruning in `collect_media_props` (`UNIV-8327`).
    media_reachable_components: std::collections::BTreeSet<usize>,
    /// Components reachable in production from `self.root` after dead-branch
    /// pruning in `collect_media_props` (`UNIV-8327`).
    media_prod_reachable_components: std::collections::BTreeSet<usize>,
    /// Memoized per-`(fn_idx, proj)` folder-picture summaries for top-level
    /// helper functions (`UNIV-8327`).
    fn_proj_summaries: std::cell::RefCell<std::collections::BTreeMap<(usize, Vec<(usize, usize)>), media::FnProjSummary>>,
    /// Index of folder picture assets (`AssetKind::Picture`) by path (keeping
    /// the first row when duplicates exist, matching `asset_row`), built once
    /// under `self.meter` so lookups never scan `self.assets` linearly.
    folder_pictures: HashMap<&'a str, usize>,
    /// Index of folder video assets (`AssetKind::Video`) by path.
    folder_videos: HashMap<&'a str, usize>,
    /// Index of folder 3D model assets (`AssetKind::Model3d`) by path.
    folder_model3ds: HashMap<&'a str, usize>,
    /// Index of folder audio assets (`AssetKind::Audio`) by path.
    folder_audios: HashMap<&'a str, usize>,
    /// Production-only folder picture asset indices flowing into `(component, prop)`
    /// keyed by checked field-projection path (used to retain production folder
    /// pictures when an `image <expr>` falls back to runtime `ImageAsset`, without
    /// pulling in unshown `text "..."` literals, preview-only pictures, or unrelated
    /// shape fields on dynamic props, `UNIV-8327`).
    prop_folder_pictures: std::collections::BTreeMap<(usize, usize), media::PropFolderPictures>,
    /// Deduplication set of folder picture asset indices already added to
    /// `runtime_folder_pictures`.
    runtime_folder_picture_indices: HashSet<usize>,
    /// Production-referenced folder pictures flowing into a runtime
    /// `image <expr>`, retained for `scene.assets` (`UNIV-8327`).
    runtime_folder_pictures: Vec<crate::checked::Picture>,
    /// Deduplication set of folder video asset indices already added to
    /// `runtime_folder_videos`.
    runtime_folder_video_indices: HashSet<usize>,
    /// Production-referenced folder videos flowing into a runtime
    /// `video <expr>`, retained for `scene.assets` (`UNIV-8051`).
    runtime_folder_videos: Vec<crate::checked::VideoAsset>,
    /// Deduplication set of audio paths already added to `action_audio_assets`.
    action_audio_asset_set: HashSet<String>,
    /// Verified audio asset paths referenced by `nux/audio` `play_audio` sends
    /// in root actions, retained for `scene.assets` (`SceneAsset::Audio`).
    action_audio_assets: Vec<String>,
    /// Indices into `media_steps` of video steps whose `.poster` is explicitly
    /// reachable through a mixed runtime `image`/`poster` expression.
    runtime_video_poster_steps: std::collections::BTreeSet<usize>,
    /// Whether publish-time `media_steps` picture limits have already been
    /// checked for runtime `image <expr>` / `poster=<expr>` fallback bundling.
    runtime_media_limits_checked: bool,
    /// Whether publish-time `media_steps` video limits have already been
    /// checked for runtime `video <expr>` fallback bundling.
    runtime_video_media_limits_checked: bool,
    /// The bytes of the pictures the views show so far, each counted once,
    /// and the paths counted: the views' files together are held to
    /// [`crate::limits::MAX_ASSETS_BYTES`] as they are checked.
    shown_bytes: u64,
    shown_paths: HashSet<String>,
    /// Whether the reader or the loader refused anything in the program:
    /// the one notion of it, whatever the refusal's place, a file refused
    /// as a whole among them.
    read_refused: bool,
    /// Each component used in a view, as the views are checked: the
    /// component whose view holds the use, and an edge to the component
    /// used, at its name ([`view`]).
    uses: Vec<(usize, Edge)>,
    /// Whether a view holds an `input`, as the views are checked: only
    /// then are they walked for what covers one ([`view`]).
    inputs: bool,
    /// Each send with steps beneath it, as the steps are checked
    /// ([`steps`]).
    bodies: Vec<steps::Body<'a>>,
    /// The tests at the top of files, checked ([`test`]).
    call_tests: Vec<out::CallTestDecl>,
    /// Each test's name, and where the first of it is written: one name
    /// for each test of the program, of both kinds and in every file.
    test_names: HashMap<&'a str, (usize, Span)>,
    /// Each take's name, and where the first of it is written: one name
    /// for each take of the Experience, across all its `.pr` files.
    take_names: HashMap<&'a str, (usize, Span)>,
    /// All top-level `take` names declared across non-test Experience files,
    /// populated in [`Self::declare`] so views can resolve `take` attributes.
    declared_takes: HashMap<&'a str, (usize, Span)>,
    /// The names in [`Self::declared_takes`], in file and source order.
    declared_take_list: Vec<&'a str>,
    /// The test files beside the root's file, the root's own first
    /// (`main.test.pr` beside `main.pr`), then the others in path order:
    /// the files whose tests run the Experience, found once in
    /// [`Self::declare`] ([`test`]).
    test_files: Vec<usize>,
    /// The non-test Experience files that hold at least one top-level
    /// `take`, in path order, found once in [`Self::declare`] ([`test`]).
    take_files: Vec<usize>,
    /// The non-test Experience files that hold at least one top-level
    /// `preview`, in path order, found once in [`Self::declare`] ([`view`]).
    preview_files: Vec<usize>,
    /// Where each preview name was first seen for a given component:
    /// `(component_index, preview_name) -> (file, name_span)`.
    preview_names: HashMap<(usize, &'a str), (usize, Span)>,
    /// Checked `preview` blocks, in file and source order.
    previews: Vec<out::PreviewDecl>,
    /// The non-test Experience files that hold at least one top-level
    /// `person`, in path order, found once in [`Self::declare`] ([`test`]).
    person_files: Vec<usize>,
    /// Where each person name was first seen across the Experience:
    /// `person_name -> (file, name_span)`.
    person_names: HashMap<&'a str, (usize, Span)>,
    /// Checked `person` blocks, in source order.
    people: Vec<out::PersonDecl>,
    /// What the walk of [`Checker::prepared`] has found, kept across the
    /// root's reads ([`Prepared`]).
    prepared_walk: Prepared,
    /// The program's `routes` table, in a table program ([`router`]).
    table: Option<router::Table<'a>>,
    /// While a row of the stack is checked, the words it says how it is
    /// presented with ([`router::RowWords`]).
    row_words: Option<router::RowWords<'a>>,
    /// Whether a call of the router's `open` is written anywhere in the
    /// program ([`Checker::router_call`]), for [`Checker::nesting_unused`].
    calls_open: bool,
    /// How many expressions are being typed, one inside another: none
    /// when the next is a whole value of its place ([`Checker::used`]).
    typing: usize,
    /// The locals each `case some(v)` of a view's `match` declares, in
    /// reach in what its case shows, innermost last: a view's every part
    /// is checked in a context of its own ([`Checker::cx`]), which
    /// declares them.
    view_matched: Vec<(&'a str, scope::Matched<'a>)>,
    /// Depth of enclosing `select` elements while checking a view: `option` is
    /// allowed only when `in_select > 0`, and non-`option` elements are refused.
    in_select: usize,
    /// The enclosing `for` row items and indices in scope while checking an
    /// inline `for` body or children passed to a component used inside a `for`.
    view_rows: Vec<(scope::Row<'a>, Ty)>,
    /// Publish-time media candidate items for each enclosing `for` loop in
    /// `view_rows` (aligned 1-to-1 by index; `None` when the list is dynamic).
    view_row_media: Vec<Option<Vec<crate::media::MediaValue>>>,
    /// Checked iterable expressions for each enclosing `for` loop in
    /// `view_rows` (aligned 1-to-1 by index), retaining loop-source provenance
    /// for dynamic lists when `view_row_media` is `None` (`UNIV-8327`).
    view_row_sources: Vec<Option<out::Expr>>,
    /// One for each id [`Checker::matched_local`] has given, so the next
    /// is their count ([`out::Read::Matched`]): what a view's `match`
    /// matched, for an id one of its cases gives, and none for the rest
    /// ([`out::Checked::matched`]).
    matched: Vec<Option<out::Expr>>,
    matched_extract: Vec<Option<out::MatchedExtract>>,
    next_matched_group: usize,
    /// The rules on shapes' fields, and which shapes `valid` and
    /// `problem` read ([`rules`]).
    rules: rules::Rules,
    /// Each read of `nuxie/responses`'s `response` whose type was taken,
    /// in the order checked: whether a `submit` hands over its shape is
    /// judged once nothing else is refused ([`Checker::responses_unsubmitted`]).
    responses: Vec<ResponseRead>,
    /// Each experiment name read by `nuxie/experiments`'s `assigned`, so a
    /// duplicate read of the same experiment name in one Experience is refused.
    assigned_names: HashMap<String, Span>,
    /// Each `.luau` script file handed in, by its path (`"scripts/aurora.luau"`).
    script_files: HashMap<&'a str, usize>,
    /// Analyzed Luau scripts, cached by file index so each script is read and
    /// its own problems reported at most once, shared across canvases by `Rc`.
    analyzed_scripts: HashMap<usize, Option<std::rc::Rc<view::CachedCanvasScript>>>,
    /// Analyzed Luau `scene3d` scripts and their validated static asset lists,
    /// cached by file index so each script is read and its problems reported at
    /// most once, shared across `scene3d` elements by `Rc`.
    analyzed_scene3d_scripts: HashMap<usize, Option<std::rc::Rc<view::CachedScene3dScript>>>,
    /// Each `.wgsl` shader file handed in, by its path (`"shaders/aurora.wgsl"`).
    shader_files: HashMap<&'a str, usize>,
    /// Analyzed WGSL shaders, cached by file index so each shader is read and
    /// its own problems reported at most once, shared across shader tags by `Rc`.
    analyzed_shaders: HashMap<usize, Option<std::rc::Rc<crate::wgsl::WgslAnalysis>>>,
    /// The Experience's validated top-level goal, if one was declared.
    goal: Option<out::GoalDecl>,
    /// Whether to collect compiler-backed symbol defs/refs (`CheckOptions::collect_refs`).
    pub(super) collect_refs: bool,
    /// Accumulated symbol definitions, references, and aliases when `collect_refs` is true.
    pub(super) symbol_refs: Option<Box<crate::refs::SymbolCollector>>,
    /// Active non-production test/take ref kind override (`Some(StoryRef | TakeRef)`).
    pub(super) in_test_ref_kind: Option<crate::refs::RefKind>,
}

/// A read of `response` ([`crate::library::RESPONSE`]) that states an
/// optional of a shape: its file, its written type, the shape, and the
/// line as written up to its `=`, for `response.not_submitted`.
struct ResponseRead {
    file: usize,
    at: Span,
    shape: usize,
    line: String,
}

/// How a read of a source is written: a `resource` of the root, or a `let`
/// in steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadForm {
    Resource,
    Let,
}

impl ReadForm {
    /// The word its line starts with.
    fn word(self) -> &'static str {
        match self {
            Self::Resource => words::RESOURCE,
            Self::Let => words::LET,
        }
    }
}

/// A read of a source as written, for [`Checker::read_type`]: its form,
/// its name, the call after `=`, and the type written after the name.
#[derive(Clone, Copy)]
pub(super) struct ReadAt<'a> {
    pub form: ReadForm,
    pub name: &'a syn::Name,
    pub call: &'a syn::Expr,
    pub is: Option<&'a syn::Type>,
}

impl ReadAt<'_> {
    /// The source's name, as the call writes it.
    fn source_name(&self) -> &str {
        match &self.call.kind {
            syn::ExprKind::Call { name, .. } => &name.text,
            syn::ExprKind::Name(name) => name,
            _ => "",
        }
    }
}

/// Where a type is declared, which decides what it may be. Every declared
/// type is resolved by [`Checker::declared_type`], with its place, and
/// that is where the rules below are applied, once each.
///
/// Only a prop's own type is an action ([`types::may_hold_action`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypeAt {
    /// A prop of a component.
    Prop,
    /// A state written with its type.
    State,
    /// A shape's field.
    Field,
    /// What an action receives.
    Receives,
    /// What a send or a source answers, or what a mutation holds.
    Answer,
    /// A parameter of a send.
    Parameter,
    /// A function's parameter, or what it gives. Its body is written
    /// where it is called, so it may take and give what an action
    /// receives.
    Function,
    /// A resource.
    Resource,
}

impl TypeAt {
    /// What it holds, for a refusal.
    fn what(self) -> &'static str {
        match self {
            Self::Prop => "a prop",
            Self::State => "a state",
            Self::Field | Self::Receives | Self::Answer => "this field",
            Self::Parameter => "a parameter",
            Self::Function => "a function's parameters and what it gives",
            Self::Resource => "a resource",
        }
    }
}

/// What one level of a declared type may be, by where it stands: the one
/// description both [`Checker::declared`] and the names it suggests for a
/// name it finds no type for ([`Checker::type_names`]) read.
#[derive(Debug, Clone, Copy, Default)]
struct Allow {
    /// Whether this level starts the whole type, so that a refusal of
    /// what the whole holds (`action.held`) starts where it does.
    head: bool,
    /// Whether the whole type, started here, may be an action: a prop's
    /// own type, and what its `?` holds.
    action: bool,
    /// At a map's key, which is an enum.
    key: bool,
    /// Whether `Router` and `Entry` stand at this level, in a table
    /// program.
    handing: Handing,
    /// Whether `Location` stands at this level: the whole type of a prop,
    /// of what an action receives, and of what an action prop is run
    /// with.
    location: bool,
    /// Inside a map's key, where the key starts: nothing written here is
    /// a key.
    keyless: bool,
}

/// Where a level of a declared type stands, for `Router` and `Entry`:
/// a router is handed by itself, as a prop, a state, a value an action
/// receives, or what a function written where it is called takes and
/// gives, and an entry there, in a list or an optional there, or in a
/// shape's field; neither is held in a map or sent, and a router is held
/// in no shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Handing {
    /// The whole type of a prop, a state, what an action receives or an
    /// action prop is run with, or what a function with a body and no host
    /// takes and gives.
    Whole,
    /// Inside a list or an optional of such a type, or a shape's field.
    Inside,
    /// A map's value, or inside one.
    #[default]
    Held,
    /// What is sent to a host or answered by one: a send's or a source's
    /// parameters, a resource, an answer.
    Sent,
}

impl Allow {
    /// Whether this level takes a declaration of `class`: a shape anywhere
    /// but a map's key, and a `type` alias anywhere (including a map's key
    /// where an enum alias is valid); nothing inside a map's key where the
    /// key starts.
    fn takes(self, class: Class) -> bool {
        !self.keyless && (((class == Class::Shape || class == Class::TaggedEnum) && !self.key) || class == Class::TypeAlias)
    }

    /// Permissive top-level allow rules used while resolving a `type` alias
    /// definition; use sites re-validate placement rules against their own
    /// `Allow`.
    fn alias() -> Self {
        Self { head: true, action: true, key: false, handing: Handing::Whole, location: true, keyless: false }
    }

    /// Whether this level takes an `enum<…>`: anywhere but inside a map's
    /// key where the key starts.
    fn takes_enum(self) -> bool {
        !self.keyless
    }

    /// The top of a type written at `at`.
    fn at(at: TypeAt) -> Self {
        let handing = match at {
            TypeAt::Prop | TypeAt::State | TypeAt::Receives | TypeAt::Function => Handing::Whole,
            TypeAt::Field => Handing::Inside,
            TypeAt::Parameter | TypeAt::Resource | TypeAt::Answer => Handing::Sent,
        };
        let location = matches!(at, TypeAt::Prop | TypeAt::Receives);
        Self { head: true, action: at == TypeAt::Prop, handing, location, ..Self::default() }
    }

    /// What a list or a `?` holds, which starts where it does. A list
    /// holds no action; a `?` holds one where this level may.
    fn held(self, optional: bool) -> Self {
        let keyless = self.key || self.keyless;
        let handing = if self.handing == Handing::Whole { Handing::Inside } else { self.handing };
        Self { head: self.head, action: optional && self.action, keyless, handing, ..Self::default() }
    }

    /// What an action takes, or a map's value: inside the type, not at
    /// its start.
    fn within(self) -> Self {
        let handing = if self.handing == Handing::Sent { Handing::Sent } else { Handing::Held };
        Self { handing, ..Self::default() }
    }

    /// What an action prop is run with: handed on as a prop is.
    fn taken(self) -> Self {
        if self.action { Self { handing: Handing::Whole, location: true, ..self.within() } } else { self.within() }
    }

    /// A map's key: an enum.
    fn key(self) -> Self {
        Self { key: true, ..Self::default() }
    }
}

impl<'a> Checker<'a> {
    #[inline(never)]
    fn new(sources: &'a [Source], meter: &'a Meter, read_refused: bool, mode: CheckMode<'a>) -> Box<Self> {
        let files = meter
            .each(sources.iter())
            .map(|source| {
                // Reading the path, once: no refusal copies it ([`Raised`]).
                meter.charge(source.path.len());
                FileInfo {
                    path: source.path.as_str(),
                    shipped: source.shipped,
                    external: source.external,
                    package: source.package.as_deref(),
                    private_module: source.private_module,
                    script: source.script,
                    shader: source.shader,
                    test_file: source.test_file,
                    handed: source.handed,
                    unread: source.unread,
                    refused: &source.refused,
                    held: &source.held,
                    lost: false,
                    brings_broken: false,
                    syntax: &source.file,
                    text: &source.text,
                    lines: &source.lines,
                    declared: HashMap::new(),
                    declared_globals: HashSet::new(),
                    own_exports: HashMap::new(),
                    components: Vec::new(),
                    scope: HashMap::new(),
                }
            })
            .collect();
        Box::new(Self {
            files,
            enums: Vec::new(),
            interned: HashMap::new(),
            sets: Vec::new(),
            set_of: HashMap::new(),
            shapes: Vec::new(),
            tagged_enums: Vec::new(),
            type_aliases: Vec::new(),
            shape_entries: Vec::new(),
            tagged_enum_entries: Vec::new(),
            shape_tagged_enums: Vec::new(),
            shape_depths: Vec::new(),
            tagged_enum_depths: Vec::new(),
            resources: Vec::new(),
            externs: Vec::new(),
            sends: Vec::new(),
            events: Vec::new(),
            functions: Vec::new(),
            operations: Vec::new(),
            facts: Vec::new(),
            fact_order: Vec::new(),
            components: Vec::new(),
            styles: Vec::new(),
            tags: Vec::new(),
            placed_tags: Vec::new(),
            placed_shader_effects: Vec::new(),
            placed_shader_paints: Vec::new(),
            child_shader_effects: Vec::new(),
            child_shader_paint: None,
            in_conditional_branch: 0,
            holder_branch_depth: 0,
            placed_host_ids: Vec::new(),
            pending_host_targets: Vec::new(),
            pending_svgs: Vec::new(),
            view_holder: None,
            view_parents: Vec::new(),
            view_steps: Vec::new(),
            view_child_index: 0,
            uses: Vec::new(),
            inputs: false,
            tokens: Vec::new(),
            token_names: HashMap::new(),
            private_token_names: HashMap::new(),
            theme: None,
            theme_decls: Vec::new(),
            theme_imports: Vec::new(),
            theme_visible_files: HashSet::new(),
            theme_exported: false,
            theme_package_visible: false,
            library_package: mode.library_package,
            direct_deps: HashMap::new(),
            fonts: Vec::new(),
            font_names: HashMap::new(),
            keyframes: Vec::new(),
            keyframes_names: HashMap::new(),
            haptics: Vec::new(),
            haptic_names: HashMap::new(),
            deferred_headings: Vec::new(),
            deferred_failed: HashSet::new(),
            deferred_flat_blocks: Vec::new(),
            deferred_flat_failed: HashSet::new(),
            test_id_index: None,
            resolved_graphics_flat: HashSet::new(),
            resolved_graphics_headings: HashSet::new(),
            graphics_contracts: HashMap::new(),
            in_side: 0,
            paragraph: None,
            run_of: None,
            clocks: 0,
            in_frame: false,
            edits_off: false,
            root: 0,
            needs_server: false,
            catalog: mode.catalog,
            standalone: mode.catalog.is_standalone(),
            declared_capabilities: mode.declared_capabilities,
            in_non_production: false,
            current_fact: None,
            current_derive: None,
            resource_reads: Vec::new(),
            fact_reads: Vec::new(),
            derive_reads: Vec::new(),
            required_capabilities: Vec::new(),
            operation_unused_needs: Vec::new(),
            server_read_advisories: Vec::new(),
            collect_redundant_some: mode.collect_redundant_some,
            redundant_somes: Vec::new(),
            used_library_widgets: std::collections::BTreeSet::new(),
            budget: mode.budget,
            targets: meter.each(mode.targets).map(|t| (*t).to_owned()).collect(),
            allow_hatches: mode.allow_hatches,
            allow_host_modules: mode.allow_host_modules,
            host_modules: meter.each(mode.host_modules).copied().collect(),
            refusals: Vec::new(),
            ran_out_at: None,
            meter,
            lookups: Cell::new(0),
            reach_lookups: Cell::new(0),
            tops: lacks::Tops::default(),
            broken_tops: HashSet::new(),
            tops_lost: false,
            built_in: None,
            role: None,
            assets: &[],
            drawings: &[],
            resolved_media: &[],
            media_steps: Vec::new(),
            media_step_places: Vec::new(),
            view_resolved_media_steps: std::collections::BTreeMap::new(),
            used_media_steps: std::collections::BTreeSet::new(),
            media_summary: Vec::new(),
            media_only_steps: Vec::new(),
            media_props: std::collections::BTreeMap::new(),
            prod_media_props: std::collections::BTreeMap::new(),
            media_reachable_components: std::collections::BTreeSet::new(),
            media_prod_reachable_components: std::collections::BTreeSet::new(),
            fn_proj_summaries: std::cell::RefCell::new(std::collections::BTreeMap::new()),
            folder_pictures: HashMap::new(),
            folder_videos: HashMap::new(),
            folder_model3ds: HashMap::new(),
            folder_audios: HashMap::new(),
            prop_folder_pictures: std::collections::BTreeMap::new(),
            runtime_folder_picture_indices: HashSet::new(),
            runtime_folder_pictures: Vec::new(),
            runtime_folder_video_indices: HashSet::new(),
            runtime_folder_videos: Vec::new(),
            action_audio_asset_set: HashSet::new(),
            action_audio_assets: Vec::new(),
            runtime_video_poster_steps: std::collections::BTreeSet::new(),
            runtime_media_limits_checked: false,
            runtime_video_media_limits_checked: false,
            shown_bytes: 0,
            shown_paths: HashSet::new(),
            read_refused,
            bodies: Vec::new(),
            call_tests: Vec::new(),
            test_names: HashMap::new(),
            take_names: HashMap::new(),
            declared_takes: HashMap::new(),
            declared_take_list: Vec::new(),
            test_files: Vec::new(),
            take_files: Vec::new(),
            preview_files: Vec::new(),
            preview_names: HashMap::new(),
            previews: Vec::new(),
            person_files: Vec::new(),
            person_names: HashMap::new(),
            people: Vec::new(),
            prepared_walk: Prepared::default(),
            table: None,
            row_words: None,
            calls_open: false,
            typing: 0,
            view_matched: Vec::new(),
            in_select: 0,
            view_rows: Vec::new(),
            view_row_media: Vec::new(),
            view_row_sources: Vec::new(),
            matched: Vec::new(),
            matched_extract: Vec::new(),
            next_matched_group: 0,
            rules: rules::Rules::default(),
            responses: Vec::new(),
            assigned_names: HashMap::new(),
            script_files: {
                let mut scripts = HashMap::new();
                for (index, source) in meter.each(sources.iter()).enumerate() {
                    if source.script {
                        scripts.insert(source.path.as_str(), index);
                    }
                }
                scripts
            },
            analyzed_scripts: HashMap::new(),
            analyzed_scene3d_scripts: HashMap::new(),
            shader_files: {
                let mut shaders = HashMap::new();
                for (index, source) in meter.each(sources.iter()).enumerate() {
                    if source.shader {
                        shaders.insert(source.path.as_str(), index);
                    }
                }
                shaders
            },
            analyzed_shaders: HashMap::new(),
            goal: None,
            collect_refs: mode.collect_refs,
            symbol_refs: mode.collect_refs.then(|| Box::new(crate::refs::SymbolCollector::default())),
            in_test_ref_kind: None,
        })
    }

    fn item_to_symbol(&self, item: Item) -> Option<crate::refs::SymbolId> {
        use crate::refs::SymbolId;
        match item {
            Item::Shape(id) => Some(SymbolId::Shape(ShapeId(id))),
            Item::TaggedEnum(id) => Some(SymbolId::TaggedEnum(out::TaggedEnumId(id))),
            Item::TypeAlias(id) => Some(SymbolId::TypeAlias(id)),
            Item::Resource(id) => Some(SymbolId::HostResource(out::ResourceId(id))),
            Item::Extern(id) => Some(SymbolId::Extern(out::ExternId(id))),
            Item::Send(id) => Some(SymbolId::Send(out::SendId(id))),
            Item::Function(id) => Some(SymbolId::Function(out::FunctionId(id))),
            Item::Fact(id) => Some(SymbolId::Fact(FactId(id))),
            Item::Component(id) => Some(SymbolId::Component(ComponentId(id))),
            Item::Style(id) => Some(SymbolId::Style(id)),
            Item::Event(id) => Some(SymbolId::Event(id)),
            Item::Tag(_) | Item::Broken => None,
        }
    }

    fn member_to_symbol(&self, component: usize, member: Member) -> crate::refs::SymbolId {
        use crate::refs::SymbolId;
        let comp = ComponentId(component);
        match member {
            Member::Prop(index) => SymbolId::Prop { component: comp, index },
            Member::State(index) => SymbolId::State { component: comp, index },
            Member::Derive(index) => SymbolId::Derive { component: comp, index },
            Member::Action(index) => SymbolId::Action { component: comp, index },
            Member::Task(index) => SymbolId::Task { component: comp, index },
            Member::Mutation(index) => SymbolId::Mutation { component: comp, index },
            Member::Read(index) => SymbolId::Resource { component: comp, index },
        }
    }

    fn item_declared_name(&self, item: Item) -> Option<&str> {
        match item {
            Item::Shape(id) => self.shapes.get(id).map(|s| s.syntax.name.text.as_str()),
            Item::TaggedEnum(id) => self.tagged_enums.get(id).map(|e| e.syntax.name.text.as_str()),
            Item::TypeAlias(id) => self.type_aliases.get(id).map(|t| t.syntax.name.text.as_str()),
            Item::Resource(id) => self.resources.get(id).map(|r| r.syntax.name.text.as_str()),
            Item::Extern(id) => self.externs.get(id).map(|e| e.syntax.name.text.as_str()),
            Item::Send(id) => self.sends.get(id).map(|s| s.syntax.name.text.as_str()),
            Item::Function(id) => self.functions.get(id).map(|f| f.syntax.name.text.as_str()),
            Item::Fact(id) => self.facts.get(id).map(|f| f.syntax.name.text.as_str()),
            Item::Component(id) => self.components.get(id).map(|c| c.syntax.name.text.as_str()),
            Item::Style(id) => self.styles.get(id).map(|s| s.syntax.name.text.as_str()),
            Item::Event(id) => self.events.get(id).map(|e| e.syntax.name.text.as_str()),
            Item::Tag(_) | Item::Broken => None,
        }
    }

    #[inline(never)]
    pub(super) fn record_ref(
        &mut self,
        file: usize,
        span: Span,
        symbol: crate::refs::SymbolId,
        kind: crate::refs::RefKind,
        written: Option<&str>,
    ) {
        self.record_ref_in_scope(file, file, span, symbol, kind, written);
    }

    #[inline(never)]
    pub(super) fn record_ref_in_scope(
        &mut self,
        file: usize,
        scope_file: usize,
        span: Span,
        symbol: crate::refs::SymbolId,
        kind: crate::refs::RefKind,
        written: Option<&str>,
    ) {
        let Some(refs) = self.symbol_refs.as_mut() else {
            return;
        };
        let via_alias = written.is_some_and(|w| {
            refs.is_alias_in_file(scope_file, w, symbol)
                || (scope_file != file && refs.is_alias_in_file(file, w, symbol))
        });
        let effective_kind = match self.in_test_ref_kind {
            Some(test_kind)
                if !matches!(
                    kind,
                    crate::refs::RefKind::ShorthandProp
                        | crate::refs::RefKind::Import
                        | crate::refs::RefKind::AliasImport
                ) =>
            {
                test_kind
            }
            _ => kind,
        };
        refs.record_ref(file, span, symbol, effective_kind, via_alias, None, false);
    }

    #[inline(never)]
    pub(super) fn record_shorthand_prop(
        &mut self,
        file: usize,
        span: Span,
        symbol: crate::refs::SymbolId,
        prop_name: &str,
    ) {
        let Some(refs) = self.symbol_refs.as_mut() else {
            return;
        };
        refs.record_ref(
            file,
            span,
            symbol,
            crate::refs::RefKind::ShorthandProp,
            false,
            Some(prop_name.to_owned()),
            false,
        );
    }

    #[inline(never)]
    pub(super) fn record_quoted_ref(
        &mut self,
        file: usize,
        span: Span,
        symbol: crate::refs::SymbolId,
        kind: crate::refs::RefKind,
    ) {
        let Some(refs) = self.symbol_refs.as_mut() else {
            return;
        };
        let effective_kind = self.in_test_ref_kind.unwrap_or(kind);
        refs.record_ref(file, span, symbol, effective_kind, false, None, true);
    }

    #[inline(never)]
    fn record_tagged_enum_qualifier(&mut self, cx: &Cx<'a>, span: Span, written: &str) {
        if !self.collect_refs {
            return;
        }
        let sym = match self.find(cx, written, Space::Type) {
            Found::Item(Item::TaggedEnum(id)) => Some(crate::refs::SymbolId::TaggedEnum(out::TaggedEnumId(id))),
            Found::Item(Item::TypeAlias(alias)) => Some(crate::refs::SymbolId::TypeAlias(alias)),
            _ => None,
        };
        if let Some(sym) = sym {
            self.record_ref_in_scope(
                cx.file(),
                cx.names(),
                span,
                sym,
                crate::refs::RefKind::TypeRef,
                Some(written),
            );
        }
    }

    fn collect_symbol_defs(&mut self) {
        use crate::refs::{SymbolDef, SymbolId, SymbolKind};

        if !self.collect_refs {
            return;
        }
        let is_lib = |files: &[FileInfo<'_>], file: usize| files.get(file).is_some_and(FileInfo::is_library);
        let mut defs = Vec::new();

        for (index, comp) in self.meter.each(self.components.iter().enumerate()) {
            let cid = ComponentId(index);
            let cname = comp.syntax.name.text.clone();
            let lib = is_lib(&self.files, comp.file);
            defs.push(SymbolDef {
                id: SymbolId::Component(cid),
                kind: SymbolKind::Component,
                name: cname.clone(),
                qualified_name: cname.clone(),
                owner: None,
                file: FileId(comp.file),
                name_span: comp.syntax.name.span,
                decl_span: comp.syntax.span,
                is_library: lib,
                in_type_namespace: false,
                is_answered_send: false,
            });
            for (p_idx, prop) in self.meter.each(comp.prop_syntax.iter().enumerate()) {
                defs.push(SymbolDef {
                    id: SymbolId::Prop { component: cid, index: p_idx },
                    kind: SymbolKind::Prop,
                    name: prop.name.text.clone(),
                    qualified_name: format!("{cname}.{}", prop.name.text),
                    owner: Some(cname.clone()),
                    file: FileId(comp.file),
                    name_span: prop.name.span,
                    decl_span: prop.span,
                    is_library: lib,
                    in_type_namespace: false,
                    is_answered_send: false,
                });
            }
            for (s_idx, state) in self.meter.each(comp.state_syntax.iter().enumerate()) {
                defs.push(SymbolDef {
                    id: SymbolId::State { component: cid, index: s_idx },
                    kind: SymbolKind::State,
                    name: state.name.text.clone(),
                    qualified_name: format!("{cname}.{}", state.name.text),
                    owner: Some(cname.clone()),
                    file: FileId(comp.file),
                    name_span: state.name.span,
                    decl_span: state.span,
                    is_library: lib,
                    in_type_namespace: false,
                    is_answered_send: false,
                });
            }
            for (d_idx, derive) in self.meter.each(comp.derive_syntax.iter().enumerate()) {
                defs.push(SymbolDef {
                    id: SymbolId::Derive { component: cid, index: d_idx },
                    kind: SymbolKind::Derive,
                    name: derive.name.text.clone(),
                    qualified_name: format!("{cname}.{}", derive.name.text),
                    owner: Some(cname.clone()),
                    file: FileId(comp.file),
                    name_span: derive.name.span,
                    decl_span: derive.span,
                    is_library: lib,
                    in_type_namespace: false,
                    is_answered_send: false,
                });
            }
            for (a_idx, action) in self.meter.each(comp.action_syntax.iter().enumerate()) {
                defs.push(SymbolDef {
                    id: SymbolId::Action { component: cid, index: a_idx },
                    kind: SymbolKind::Action,
                    name: action.name.text.clone(),
                    qualified_name: format!("{cname}.{}", action.name.text),
                    owner: Some(cname.clone()),
                    file: FileId(comp.file),
                    name_span: action.name.span,
                    decl_span: action.span,
                    is_library: lib,
                    in_type_namespace: false,
                    is_answered_send: false,
                });
            }
            for (m_idx, mutation) in self.meter.each(comp.mutation_syntax.iter().enumerate()) {
                defs.push(SymbolDef {
                    id: SymbolId::Mutation { component: cid, index: m_idx },
                    kind: SymbolKind::Mutation,
                    name: mutation.name.text.clone(),
                    qualified_name: format!("{cname}.{}", mutation.name.text),
                    owner: Some(cname.clone()),
                    file: FileId(comp.file),
                    name_span: mutation.name.span,
                    decl_span: mutation.span,
                    is_library: lib,
                    in_type_namespace: false,
                    is_answered_send: false,
                });
            }
            for (r_idx, read) in self.meter.each(comp.read_syntax.iter().enumerate()) {
                defs.push(SymbolDef {
                    id: SymbolId::Resource { component: cid, index: r_idx },
                    kind: SymbolKind::Resource,
                    name: read.name.text.clone(),
                    qualified_name: format!("{cname}.{}", read.name.text),
                    owner: Some(cname.clone()),
                    file: FileId(comp.file),
                    name_span: read.name.span,
                    decl_span: read.span,
                    is_library: lib,
                    in_type_namespace: false,
                    is_answered_send: false,
                });
            }
            for (t_idx, task) in self.meter.each(comp.task_syntax.iter().enumerate()) {
                defs.push(SymbolDef {
                    id: SymbolId::Task { component: cid, index: t_idx },
                    kind: SymbolKind::Task,
                    name: task.name.text.clone(),
                    qualified_name: format!("{cname}.{}", task.name.text),
                    owner: Some(cname.clone()),
                    file: FileId(comp.file),
                    name_span: task.name.span,
                    decl_span: task.span,
                    is_library: lib,
                    in_type_namespace: false,
                    is_answered_send: false,
                });
            }
            if let Some(router) = &comp.router {
                for (rt_idx, route) in self.meter.each(router.routes.iter().enumerate()) {
                    defs.push(SymbolDef {
                        id: SymbolId::Route { component: cid, index: rt_idx },
                        kind: SymbolKind::Route,
                        name: route.name.text.clone(),
                        qualified_name: format!("{cname}.{}", route.name.text),
                        owner: Some(cname.clone()),
                        file: FileId(comp.file),
                        name_span: route.name.span,
                        decl_span: route.span,
                        is_library: lib,
                        in_type_namespace: false,
                        is_answered_send: false,
                    });
                }
            }
        }

        for (s_idx, shape) in self.meter.each(self.shapes.iter().enumerate()) {
            let sid = ShapeId(s_idx);
            let sname = shape.syntax.name.text.clone();
            let lib = is_lib(&self.files, shape.file);
            defs.push(SymbolDef {
                id: SymbolId::Shape(sid),
                kind: SymbolKind::Shape,
                name: sname.clone(),
                qualified_name: sname.clone(),
                owner: None,
                file: FileId(shape.file),
                name_span: shape.syntax.name.span,
                decl_span: shape.syntax.span,
                is_library: lib,
                in_type_namespace: true,
                is_answered_send: false,
            });
            for (f_idx, field) in self.meter.each(shape.syntax.fields.iter().enumerate()) {
                defs.push(SymbolDef {
                    id: SymbolId::ShapeField { shape: sid, index: f_idx },
                    kind: SymbolKind::ShapeField,
                    name: field.name.text.clone(),
                    qualified_name: format!("{sname}.{}", field.name.text),
                    owner: Some(sname.clone()),
                    file: FileId(shape.file),
                    name_span: field.name.span,
                    decl_span: field.span,
                    is_library: lib,
                    in_type_namespace: false,
                    is_answered_send: false,
                });
            }
        }

        for (e_idx, decl) in self.meter.each(self.tagged_enums.iter().enumerate()) {
            let tid = out::TaggedEnumId(e_idx);
            let ename = decl.syntax.name.text.clone();
            let lib = is_lib(&self.files, decl.file);
            defs.push(SymbolDef {
                id: SymbolId::TaggedEnum(tid),
                kind: SymbolKind::TaggedEnum,
                name: ename.clone(),
                qualified_name: ename.clone(),
                owner: None,
                file: FileId(decl.file),
                name_span: decl.syntax.name.span,
                decl_span: decl.syntax.span,
                is_library: lib,
                in_type_namespace: true,
                is_answered_send: false,
            });
            for (v_idx, variant) in self.meter.each(decl.syntax.variants.iter().enumerate()) {
                defs.push(SymbolDef {
                    id: SymbolId::EnumVariant { of: tid, index: v_idx },
                    kind: SymbolKind::EnumVariant,
                    name: variant.name.text.clone(),
                    qualified_name: format!("{ename}.{}", variant.name.text),
                    owner: Some(ename.clone()),
                    file: FileId(decl.file),
                    name_span: variant.name.span,
                    decl_span: variant.span,
                    is_library: lib,
                    in_type_namespace: false,
                    is_answered_send: false,
                });
            }
        }

        for (idx, alias) in self.meter.each(self.type_aliases.iter().enumerate()) {
            defs.push(SymbolDef {
                id: SymbolId::TypeAlias(idx),
                kind: SymbolKind::TypeAlias,
                name: alias.syntax.name.text.clone(),
                qualified_name: alias.syntax.name.text.clone(),
                owner: None,
                file: FileId(alias.file),
                name_span: alias.syntax.name.span,
                decl_span: alias.syntax.span,
                is_library: is_lib(&self.files, alias.file),
                in_type_namespace: true,
                is_answered_send: false,
            });
        }
        for (idx, func) in self.meter.each(self.functions.iter().enumerate()) {
            defs.push(SymbolDef {
                id: SymbolId::Function(out::FunctionId(idx)),
                kind: SymbolKind::Function,
                name: func.syntax.name.text.clone(),
                qualified_name: func.syntax.name.text.clone(),
                owner: None,
                file: FileId(func.file),
                name_span: func.syntax.name.span,
                decl_span: func.syntax.span,
                is_library: is_lib(&self.files, func.file),
                in_type_namespace: false,
                is_answered_send: false,
            });
        }
        for (idx, fact) in self.meter.each(self.facts.iter().enumerate()) {
            defs.push(SymbolDef {
                id: SymbolId::Fact(FactId(idx)),
                kind: SymbolKind::Fact,
                name: fact.syntax.name.text.clone(),
                qualified_name: fact.syntax.name.text.clone(),
                owner: None,
                file: FileId(fact.file),
                name_span: fact.syntax.name.span,
                decl_span: fact.syntax.span,
                is_library: is_lib(&self.files, fact.file),
                in_type_namespace: false,
                is_answered_send: false,
            });
        }
        for (idx, res) in self.meter.each(self.resources.iter().enumerate()) {
            defs.push(SymbolDef {
                id: SymbolId::HostResource(out::ResourceId(idx)),
                kind: SymbolKind::HostResource,
                name: res.syntax.name.text.clone(),
                qualified_name: res.syntax.name.text.clone(),
                owner: None,
                file: FileId(res.file),
                name_span: res.syntax.name.span,
                decl_span: res.syntax.span,
                is_library: is_lib(&self.files, res.file),
                in_type_namespace: false,
                is_answered_send: false,
            });
        }
        for (idx, ext) in self.meter.each(self.externs.iter().enumerate()) {
            defs.push(SymbolDef {
                id: SymbolId::Extern(out::ExternId(idx)),
                kind: SymbolKind::Extern,
                name: ext.syntax.name.text.clone(),
                qualified_name: ext.syntax.name.text.clone(),
                owner: None,
                file: FileId(ext.file),
                name_span: ext.syntax.name.span,
                decl_span: ext.syntax.span,
                is_library: is_lib(&self.files, ext.file),
                in_type_namespace: false,
                is_answered_send: !ext.source,
            });
        }
        for (idx, send) in self.meter.each(self.sends.iter().enumerate()) {
            defs.push(SymbolDef {
                id: SymbolId::Send(out::SendId(idx)),
                kind: SymbolKind::Send,
                name: send.syntax.name.text.clone(),
                qualified_name: send.syntax.name.text.clone(),
                owner: None,
                file: FileId(send.file),
                name_span: send.syntax.name.span,
                decl_span: send.syntax.span,
                is_library: is_lib(&self.files, send.file),
                in_type_namespace: false,
                is_answered_send: false,
            });
        }
        for (idx, ev) in self.meter.each(self.events.iter().enumerate()) {
            defs.push(SymbolDef {
                id: SymbolId::Event(idx),
                kind: SymbolKind::Event,
                name: ev.syntax.name.text.clone(),
                qualified_name: ev.syntax.name.text.clone(),
                owner: None,
                file: FileId(ev.file),
                name_span: ev.syntax.name.span,
                decl_span: ev.syntax.span,
                is_library: is_lib(&self.files, ev.file),
                in_type_namespace: false,
                is_answered_send: false,
            });
        }
        for (idx, style) in self.meter.each(self.styles.iter().enumerate()) {
            defs.push(SymbolDef {
                id: SymbolId::Style(idx),
                kind: SymbolKind::Style,
                name: style.syntax.name.text.clone(),
                qualified_name: style.syntax.name.text.clone(),
                owner: None,
                file: FileId(style.file),
                name_span: style.syntax.name.span,
                decl_span: style.syntax.span,
                is_library: is_lib(&self.files, style.file),
                in_type_namespace: false,
                is_answered_send: false,
            });
        }
        if let Some((theme_file, _)) = self.theme {
            let lib = is_lib(&self.files, theme_file);
            for (idx, tok) in self.meter.each(self.tokens.iter().enumerate()) {
                defs.push(SymbolDef {
                    id: SymbolId::ThemeToken(out::TokenId(idx)),
                    kind: SymbolKind::ThemeToken,
                    name: tok.syntax.name.text.clone(),
                    qualified_name: tok.syntax.name.text.clone(),
                    owner: None,
                    file: FileId(theme_file),
                    name_span: tok.syntax.name.span,
                    decl_span: tok.syntax.span,
                    is_library: lib,
                    in_type_namespace: false,
                    is_answered_send: false,
                });
            }
        }
        for (idx, op) in self.meter.each(self.operations.iter().enumerate()) {
            defs.push(SymbolDef {
                id: SymbolId::Operation(idx),
                kind: SymbolKind::Operation,
                name: op.syntax.name.text.clone(),
                qualified_name: op.syntax.name.text.clone(),
                owner: None,
                file: FileId(op.file),
                name_span: op.syntax.name.span,
                decl_span: op.syntax.span,
                is_library: is_lib(&self.files, op.file),
                in_type_namespace: false,
                is_answered_send: false,
            });
        }
        if let Some(refs) = self.symbol_refs.as_mut() {
            refs.index.defs = defs;
        }
    }

    /// Whether `importer_file` is allowed to import public exports from `provider_file`
    /// under catalog, package-privacy, and direct-dependency rules.
    pub(super) fn file_can_import(&self, importer_file: usize, provider_file: usize) -> bool {
        if importer_file == provider_file {
            return false;
        }
        let (Some(importer), Some(provider)) = (self.files.get(importer_file), self.files.get(provider_file)) else {
            return false;
        };
        if provider.shipped {
            return provider.path != BUILT_IN_PATH && self.catalog.admits_shipped_library(provider.path);
        }
        if provider.external {
            if !self.catalog.admits_external_library(provider.path) {
                return false;
            }
            let importer_pkg = importer.package.unwrap_or("");
            let provider_pkg = provider.package.unwrap_or("");
            if provider.private_module && importer_pkg != provider_pkg {
                return false;
            }
            if !self.direct_deps.is_empty()
                && importer_pkg != provider_pkg
                && !self
                    .direct_deps
                    .get(importer_pkg)
                    .is_some_and(|allowed| allowed.contains(provider_pkg))
            {
                return false;
            }
            return true;
        }
        !importer.external
    }

    fn same_external_package(&self, file_a: usize, file_b: usize) -> bool {
        matches!(
            (self.files.get(file_a).and_then(|f| f.package), self.files.get(file_b).and_then(|f| f.package)),
            (Some(a), Some(b)) if a == b
        )
    }

    /// Whether the program's effective `theme` tokens are visible in `file`.
    pub(super) fn theme_visible_in(&self, file: usize) -> bool {
        if !self.theme_visible_files.is_empty() {
            return self.theme_visible_files.contains(&file);
        }
        let Some((theme_file, _)) = self.theme else {
            return false;
        };
        self.theme_exported
            || theme_file == file
            || (self.theme_package_visible && self.same_external_package(theme_file, file))
    }

    /// Looks up a theme color token visible from `file`.
    /// Scoped private tokens (file-private first, then owning package-private)
    /// take precedence over the public merged table so a file/package's own
    /// private override is never shadowed by a public fallback token.
    pub(super) fn visible_token(&self, file: usize, word: &str) -> Option<(usize, &TokenInfo<'a>)> {
        if let Some(&id) = self.private_token_names.get(&(TokenVisibility::File(file), word))
            && let Some(info) = self.tokens.get(id)
        {
            return Some((id, info));
        }
        if let Some(pkg) = self.files.get(file).and_then(|f| f.package)
            && let Some(&id) = self.private_token_names.get(&(TokenVisibility::Package(pkg), word))
            && let Some(info) = self.tokens.get(id)
        {
            return Some((id, info));
        }
        if self.theme_visible_in(file)
            && let Some(&id) = self.token_names.get(word)
            && let Some(info) = self.tokens.get(id)
        {
            return Some((id, info));
        }
        None
    }

    /// Looks up a `keyframes` block visible from `file`.
    pub(super) fn visible_keyframes_id(&self, file: usize, name: &str) -> Option<usize> {
        let &id = self.keyframes_names.get(name)?;
        let info = self.keyframes.get(id)?;
        if info.exported
            || info.file == file
            || (info.package_visible && self.same_external_package(info.file, file))
        {
            Some(id)
        } else {
            None
        }
    }

    /// Looks up a top-level `haptic` declaration visible from `file`.
    pub(super) fn visible_haptic_id(&self, file: usize, name: &str) -> Option<usize> {
        let &id = self.haptic_names.get(name)?;
        let info = self.haptics.get(id)?;
        if info.exported
            || info.file == file
            || (info.package_visible && self.same_external_package(info.file, file))
        {
            Some(id)
        } else {
            None
        }
    }

    /// Refuses a program at a place, with what to do about it there. Each
    /// refusal charges the meter for what it holds, so many refusals, each
    /// naming something long, are paid for. It names its file by position:
    /// the path is not copied ([`Raised`]).
    fn refuse(&mut self, file: usize, at: Span, kind: Kind, message: String, fix: Remedy) {
        self.raise(Raised::new(file, at, kind, message, fix));
    }

    /// Refuses a form from another language at one of the checker's
    /// places, in place of the general answer the place would give, when
    /// `word` is a form of the table there: `look` is the place's lookup
    /// in [`crate::foreign`]. Whether it refused, so the caller gives its
    /// general answer only when it did not. The lookup is charged whether
    /// or not it finds a row; once the meter has run out it looks nothing
    /// up, and the check is already refused for that.
    fn foreign(&mut self, file: usize, word: &str, look: impl FnOnce() -> Option<crate::foreign::Met>) -> bool {
        if !self.meter.charge(crate::foreign::lookup_work(word)) {
            return true;
        }
        let Some(met) = look() else { return false };
        let message = met.row.message.to_string();
        self.raise(Raised { write: met.write, ..Raised::new(file, met.at, met.row.kind, message, met.fix) });
        true
    }

    /// Keeps a refusal that may carry an edit or other places, once the
    /// meter is charged for what it holds. The one place the checker says
    /// nothing inside what the reader refused or left incomplete
    /// ([`Self::silent`]).
    fn raise(&mut self, mut found: Raised) {
        if self.silent(found.file, found.at) || !self.meter.charge(found.allocated().saturating_add(1)) {
            return;
        }
        // Another place explains a refusal only from somewhere else.
        let (file, at) = (found.file, found.at);
        found.also.retain(|seen| (seen.file, seen.at) != (file, at)); // unmetered: what one refusal holds, charged above
        self.refusals.push(found);
    }

    /// Whether the reader refused a line within `span` of `file`, or one a
    /// block ending there may hold: the one mark of a declaration or block
    /// that is incomplete. What the checker would refuse inside an
    /// incomplete unit is held where it is raised ([`Self::raise`]); this
    /// is asked only by a check that concludes something about another
    /// unit (a row giving props to a component, a test of the root, a read
    /// of a shape's field), which says nothing when
    /// that one is incomplete: the line refused may have held what is
    /// missing. A lookup among the places the reader refused, which are
    /// few and in order.
    fn incomplete(&self, file: usize, span: Span) -> bool {
        self.files.get(file).is_some_and(|info| touches(info.refused, span))
    }

    /// Whether a refusal at `at` in `file` would say nothing ([`silent`]):
    /// two searches of what the reader refused, which is few and in order.
    fn silent(&self, file: usize, at: Span) -> bool {
        self.files.get(file).is_some_and(|info| silent(info.refused, info.held, at))
    }

    /// [`Self::incomplete`] for a shape, over its fields.
    fn incomplete_shape(&self, shape: usize) -> bool {
        self.shapes.get(shape).is_some_and(|info| self.incomplete(info.file, info.syntax.span))
    }

    /// [`Self::incomplete`] for a component, over its whole block.
    fn incomplete_component(&self, component: usize) -> bool {
        self.components.get(component).is_some_and(|info| self.incomplete(info.file, info.syntax.span))
    }

    // ---- Declaring --------------------------------------------------------

    /// Phase 2: every file's names and every component's members.
    #[inline(never)]
    fn declare(&mut self, sources: &'a [Source], root_file: usize) {
        self.find_table(sources, root_file);
        self.check_goals(sources, root_file);
        let mut root_found = false;
        for (file, source) in self.meter.each(sources.iter().enumerate()) {
            let check_as_lib = source.external || (self.library_package.is_some() && !source.shipped && file != root_file);
            if check_as_lib {
                self.check_external_file_blocks(file, source);
                if self.library_package.is_some() && !source.is_library() && !source.file.previews.is_empty() {
                    self.preview_files.push(file);
                }
            } else if source.test_file {
                self.test_file_holds(file, root_file);
            } else if !source.shipped {
                if !source.file.takes.is_empty() {
                    self.take_files.push(file);
                    for take in self.meter.each(&source.file.takes) {
                        if self.declared_takes.insert(take.name.text.as_str(), (file, take.name.span)).is_none() {
                            self.declared_take_list.push(take.name.text.as_str());
                        }
                    }
                }
                if !source.file.previews.is_empty() {
                    self.preview_files.push(file);
                }
                if !source.file.people.is_empty() {
                    self.person_files.push(file);
                }
            }
            let mut declared: HashMap<&'a str, Item> = HashMap::new();
            let mut declared_globals: HashSet<&'a str> = HashSet::new();
            let mut own_exports: HashMap<&'a str, Exported> = HashMap::new();
            let explicit_exports = source.file.has_explicit_exports();
            // Where each name was declared first, for a second declaration's
            // refusal to point back to.
            let mut first: HashMap<&'a str, Span> = HashMap::new();
            for (decl_idx, declaration) in self.meter.each(source.file.declarations.iter().enumerate()) {
                let is_exported = !explicit_exports || source.file.is_declaration_exported(decl_idx);
                let (name, item) = match declaration {
                    syn::Declaration::Component(component) => {
                        let root = file == root_file && !root_found;
                        root_found = root_found || root;
                        let explicitly_exported = source.file.is_declaration_exported(decl_idx);
                        let id = self.declare_component(file, component, root, explicitly_exported);
                        if root {
                            self.root = id;
                        }
                        if let Some(info) = self.files.get_mut(file) {
                            info.components.push(id);
                        }
                        (&component.name, Item::Component(id))
                    }
                    syn::Declaration::Shape(shape) => {
                        let id = self.shapes.len();
                        self.shapes.push(ShapeInfo { file, syntax: shape, label: None, fields: Vec::new(), defaults: Vec::new(), by_name: HashMap::new() });
                        (&shape.name, Item::Shape(id))
                    }
                    syn::Declaration::Enum(decl) => {
                        let id = self.tagged_enums.len();
                        self.tagged_enums.push(TaggedEnumInfo { file, syntax: decl, variants: Vec::new(), by_name: HashMap::new() });
                        (&decl.name, Item::TaggedEnum(id))
                    }
                    syn::Declaration::TypeAlias(alias) => {
                        let id = self.type_aliases.len();
                        self.type_aliases.push(TypeAliasInfo { file, syntax: alias, state: AliasState::Pending });
                        (&alias.name, Item::TypeAlias(id))
                    }
                    syn::Declaration::Resource(resource) => {
                        let side = self.resource_place(file, resource);
                        let place_span = resource
                            .place
                            .map(|p| p.span)
                            .or(resource.needs.span)
                            .unwrap_or(resource.name.span);
                        if check_as_lib && side == Side::Server {
                            let message = format!("`{}` is a `server` resource, and external library `{}` may declare only `client` declarations", resource.name.text, source.path);
                            self.refuse(file, place_span, ids::LIBRARY_DECLARATION, message, ids::LIBRARY_DECLARATION.remedy());
                            (&resource.name, Item::Broken)
                        } else {
                            if self.standalone
                                && !source.is_library()
                                && !source.test_file
                                && side == Side::Server
                            {
                                let message = format!("`{}` is a `server` resource, which requires Nuxie Cloud and is not available in standalone mode", resource.name.text);
                                self.refuse(file, place_span, ids::STANDALONE_SERVER_DECLARATION, message, ids::STANDALONE_SERVER_DECLARATION.remedy());
                            }
                            if side == Side::Client
                                && resource.name.text == crate::library::CONNECTION.1
                                && !(source.shipped && source.path == crate::library::CONNECTION.0)
                            {
                                let message = format!(
                                    "`{}` is reserved for `{}`'s built-in device resource; import `{}` from `{}` or rename this resource.",
                                    crate::library::CONNECTION.1,
                                    crate::library::CONNECTION.0,
                                    crate::library::CONNECTION.1,
                                    crate::library::CONNECTION.0,
                                );
                                self.refuse(file, resource.name.span, ids::NAME_RESERVED, message, ids::NAME_RESERVED.remedy());
                                (&resource.name, Item::Broken)
                            } else {
                                self.transient_handed_in(file, resource);
                                self.retry_handed_in(file, resource);
                                self.persist_not_state(file, &resource.persist, ids::PERSIST_RESOURCE, &resource.name.text);
                                let id = self.resources.len();
                                self.resources.push(ResourceInfo { file, syntax: resource, side, ty: None, needs: None });
                                (&resource.name, Item::Resource(id))
                            }
                        }
                    }
                    syn::Declaration::Send(send) => {
                        let place = self.place(file, send);
                        let place_span = send
                            .place
                            .map(|p| p.span)
                            .or(send.needs.span)
                            .unwrap_or(send.name.span);
                        if check_as_lib && place == Side::Server {
                            let word = words::sent_word(send.source);
                            let message = format!("`{}` is a `server` `{word}`, and external library `{}` may declare only `client` declarations", send.name.text, source.path);
                            self.refuse(file, place_span, ids::LIBRARY_DECLARATION, message, ids::LIBRARY_DECLARATION.remedy());
                            (&send.name, Item::Broken)
                        } else {
                            if self.standalone
                                && !source.is_library()
                                && !source.test_file
                                && place == Side::Server
                            {
                                let word = words::sent_word(send.source);
                                let message = format!("`{}` is a `server` `{word}`, which requires Nuxie Cloud and is not available in standalone mode", send.name.text);
                                self.refuse(file, place_span, ids::STANDALONE_SERVER_DECLARATION, message, ids::STANDALONE_SERVER_DECLARATION.remedy());
                            }
                            if send.answer.is_some() || send.source {
                                let id = self.externs.len();
                                let answer = send.answer.is_some().then(poison);
                                self.externs.push(ExternInfo { file, syntax: send, signature: Signature::empty(), place, answer, source: send.source, handed: out::Handed::default(), needs: None });
                                (&send.name, Item::Extern(id))
                            } else {
                                let id = self.sends.len();
                                self.sends.push(SendInfo { file, syntax: send, signature: Signature::empty(), place, handed: out::Handed::default(), needs: None });
                                (&send.name, Item::Send(id))
                            }
                        }
                    }
                    syn::Declaration::Function(function) => {
                        let id = self.functions.len();
                        self.functions.push(FunctionInfo {
                            file,
                            syntax: function,
                            signature: Signature::empty(),
                            returns: poison(),
                            body: None,
                        });
                        (&function.name, Item::Function(id))
                    }
                    syn::Declaration::Operation(operation) => {
                        let explicitly_exported = source.file.is_declaration_exported(decl_idx);
                        self.operations.push(operations::OperationInfo {
                            file,
                            exported: explicitly_exported,
                            syntax: operation,
                            signature: Signature::empty(),
                            returns: poison(),
                            needs: None,
                            inferred_draft: false,
                            mode: primer_plan::OperationMode::Read,
                            extern_calls: Vec::new(),
                            descriptor: None,
                            program: None,
                        });
                        continue;
                    }
                    syn::Declaration::Derive(derive) => {
                        self.persist_not_state(file, &derive.persist, ids::PERSIST_DERIVE, &derive.name.text);
                        let id = self.facts.len();
                        self.facts.push(FactInfo { file, syntax: derive, ty: None, value: None, server: false });
                        (&derive.name, Item::Fact(id))
                    }
                    syn::Declaration::Style(style) => {
                        let id = self.styles.len();
                        self.styles.push(StyleInfo {
                            file,
                            syntax: style,
                            look: Vec::new(),
                            disabled: Vec::new(),
                            checked: Vec::new(),
                            active: Vec::new(),
                            hover: Vec::new(),
                            focus_visible: Vec::new(),
                            base: None,
                            taken: Cell::new(false),
                            hinted: Cell::new(false),
                        });
                        (&style.name, Item::Style(id))
                    }
                    syn::Declaration::Event(event) => {
                        if check_as_lib
                            && let Some(place) = event.place
                            && place.side != Side::Client
                        {
                            let side_word = match place.side {
                                Side::Server => words::SERVER,
                                Side::Web => words::WEB,
                                Side::Client => words::CLIENT,
                            };
                            let message = format!("`{}` is a `{side_word}` event, and external library `{}` may declare only `client` declarations", event.name.text, source.path);
                            self.refuse(file, place.span, ids::LIBRARY_DECLARATION, message, ids::LIBRARY_DECLARATION.remedy());
                            (&event.name, Item::Broken)
                        } else {
                            if self.standalone
                                && !source.is_library()
                                && !source.test_file
                                && let Some(place) = event.place
                                && place.side == Side::Server
                            {
                                let message = format!("`{}` is a `server` event, which requires Nuxie Cloud and is not available in standalone mode", event.name.text);
                                self.refuse(file, place.span, ids::STANDALONE_SERVER_DECLARATION, message, ids::STANDALONE_SERVER_DECLARATION.remedy());
                            }
                            let place = self.event_place(file, event);
                            let id = self.events.len();
                            self.events.push(EventInfo { file, syntax: event, signature: Signature::empty(), place });
                            (&event.name, Item::Event(id))
                        }
                    }
                    syn::Declaration::Theme(theme) => {
                        self.declare_theme(file, theme, is_exported && !source.private_module, is_exported);
                        declared_globals.insert(words::THEME);
                        if is_exported {
                            own_exports.entry(words::THEME).or_insert(Exported::Theme(file));
                        }
                        continue;
                    }
                    syn::Declaration::Font(font) => {
                        self.declare_font(file, font);
                        continue;
                    }
                    syn::Declaration::Keyframes(keyframes) => {
                        let id = self.keyframes.len();
                        self.declare_keyframes(file, keyframes, is_exported && !source.private_module, is_exported);
                        declared_globals.insert(keyframes.name.text.as_str());
                        if is_exported {
                            own_exports
                                .entry(keyframes.name.text.as_str())
                                .or_insert(Exported::Keyframes(id));
                        }
                        continue;
                    }
                    syn::Declaration::Haptic(haptic) => {
                        let id = self.haptics.len();
                        self.declare_haptic(file, haptic, is_exported && !source.private_module, is_exported);
                        declared_globals.insert(haptic.name.text.as_str());
                        if is_exported {
                            own_exports
                                .entry(haptic.name.text.as_str())
                                .or_insert(Exported::Haptic(id));
                        }
                        continue;
                    }
                    syn::Declaration::Tag(tag) => (&tag.name, self.declare_tag(file, tag)),
                };
                let declares = Declares::of(item);
                self.not_reserved(file, name, declares);
                if let Some(&at) = first.get(name.text.as_str()) {
                    let message = format!("`{}` is declared twice in this file", name.text);
                    let twice = ids::NAME_DECLARED_TWICE;
                    let also = vec![Seen { file, at, note: format!("`{}` is declared here first", name.text) }];
                    let fix = Remedy::one_of(Written::TopTwice, "", &["give this declaration a name nothing else at the top of the file has".to_string(), "remove it".to_string()], ".");
                    self.raise(Raised { also, ..Raised::new(file, name.span, twice, message, fix) });
                } else {
                    declared.insert(name.text.as_str(), item);
                    if is_exported {
                        own_exports.insert(name.text.as_str(), Exported::Item(item));
                    }
                    first.insert(name.text.as_str(), name.span);
                }
            }
            // Each name a line the reader refused at the top of the file
            // declares is broken, where the file declares nothing else so
            // named: in reach, and never declared twice ([`syn::Broken`]).
            // A file refused as a whole may declare any name at its top,
            // which a read in another file may lack a `use` of.
            let mut lost = source.unread;
            self.tops_lost |= source.unread && !source.is_library();
            for refused in &source.file.broken { // unmetered: what the reader refused, which the reader bounds
                lost |= refused.more;
                self.tops_lost |= refused.more && !refused.brought;
                for name in &refused.names { // unmetered: as above
                    if !refused.brought {
                        self.broken_tops.insert(name.text.as_str());
                    }
                    declared.entry(name.text.as_str()).or_insert(Item::Broken);
                    if !explicit_exports {
                        own_exports.entry(name.text.as_str()).or_insert(Exported::Item(Item::Broken));
                    }
                }
            }
            if let Some(info) = self.files.get_mut(file) {
                info.scope = declared.clone();
                info.declared = declared;
                info.declared_globals = declared_globals;
                info.own_exports = own_exports;
                info.lost = lost;
            }
        }
        let built_in = sources.iter().position(|source| source.shipped && source.path == BUILT_IN_PATH); // unmetered: the files read, once
        let declared = built_in.and_then(|file| self.files.get(file)).map(|info| &info.declared);
        if let Some(&Item::Shape(shape)) = declared.and_then(|declared| declared.get(words::FAILURE_SHAPE)) {
            let code = self.enumeration(&words::FAILURE_CODES[..]);
            self.built_in = Some((shape, code));
        }
    }

    /// Refuses top-level Experience-only blocks (`routes`, `goal`, `test`,
    /// `take`, `preview`, `person`, test settings) inside external library files.
    fn check_external_file_blocks(&mut self, file: usize, source: &'a Source) {
        let path = source.path.as_str();
        for table in self.meter.each(&source.file.tables) {
            let message = format!("external library `{path}` cannot declare `{}`", words::ROUTES);
            self.refuse(file, Span::new(table.span.start, table.name.span.end), ids::LIBRARY_DECLARATION, message, ids::LIBRARY_DECLARATION.remedy());
        }
        for goal in self.meter.each(&source.file.goals) {
            let message = format!("external library `{path}` cannot declare `{}`", words::GOAL);
            self.refuse(file, goal.span, ids::LIBRARY_DECLARATION, message, ids::LIBRARY_DECLARATION.remedy());
        }
        for test in self.meter.each(&source.file.tests) {
            let message = format!("external library `{path}` cannot declare `{}`", words::TEST);
            self.refuse(file, Span::new(test.span.start, test.name.span.end), ids::LIBRARY_DECLARATION, message, ids::LIBRARY_DECLARATION.remedy());
        }
        for step in self.meter.each(&source.file.settings) {
            let message = format!("external library `{path}` cannot hold test settings");
            self.refuse(file, step.span, ids::LIBRARY_DECLARATION, message, ids::LIBRARY_DECLARATION.remedy());
        }
        for take in self.meter.each(&source.file.takes) {
            let message = format!("external library `{path}` cannot declare `{}`", words::TAKE);
            self.refuse(file, Span::new(take.span.start, take.name.span.end), ids::LIBRARY_DECLARATION, message, ids::LIBRARY_DECLARATION.remedy());
        }
        // `preview` blocks are permitted inside `[lib]` packages: ignored when
        // imported into a consuming `[app]` and typechecked/compiled when the
        // `[lib]` is checked directly (`library_root`).
        for person in self.meter.each(&source.file.people) {
            let message = format!("external library `{path}` cannot declare `{}`", words::PERSON);
            self.refuse(file, Span::new(person.span.start, person.name.span.end), ids::LIBRARY_DECLARATION, message, ids::LIBRARY_DECLARATION.remedy());
        }
    }

    /// The built-in `Failure` shape, as a type: what `failure(bought)`
    /// gives when it is not `none`.
    pub(super) fn failure_ty(&self) -> Ty {
        self.built_in.map_or_else(poison, |(shape, _)| Ty::Shape(out::ShapeId(shape)))
    }

    /// The class of a declaration at the top of a file: `None` for one
    /// that was refused.
    fn class(&self, item: Item) -> Option<Class> {
        Some(match item {
            Item::Shape(_) => Class::Shape,
            Item::TaggedEnum(_) => Class::TaggedEnum,
            Item::TypeAlias(_) => Class::TypeAlias,
            Item::Resource(_) => Class::Resource,
            Item::Extern(declared) if self.externs.get(declared).is_some_and(|info| info.source) => Class::Source,
            Item::Extern(_) => Class::Extern,
            Item::Send(_) => Class::Send,
            Item::Function(_) => Class::Function,
            Item::Fact(_) => Class::Fact,
            Item::Component(_) => Class::Component,
            Item::Style(_) => Class::Style,
            Item::Event(_) => Class::Event,
            Item::Tag(_) => Class::Tag,
            Item::Broken => return None,
        })
    }

    /// Where an event happens, written straight after `event`
    /// (`event.place`), and an answer type or lines beneath it refused
    /// (`event.answer`). One with no side is `client`, as a send with none
    /// is.
    fn event_place(&mut self, file: usize, event: &syn::Event) -> Side {
        if let Some(answer) = &event.answer {
            let message = format!("`{}` has an answer type, and an event has values and no answer", event.name.text);
            self.refuse(file, answer.span, ids::EVENT_ANSWER, message, ids::EVENT_ANSWER.remedy());
        }
        if let Some(beneath) = event.beneath {
            let message = format!("lines are written beneath `{}`, and nothing is written beneath an event", event.name.text);
            self.refuse(file, beneath, ids::EVENT_ANSWER, message, ids::EVENT_ANSWER.remedy());
        }
        match &event.place {
            Some(at) => at.side,
            None => {
                let message = format!("`{}` says nowhere it happens", event.name.text);
                self.refuse(file, event.name.span, ids::EVENT_PLACE, message, ids::EVENT_PLACE.remedy());
                Side::Client
            }
        }
    }

    /// Where a send or source runs, inferred from its `needs` clause
    /// (`needs server` => `server`, otherwise `client`). Legacy side-first
    /// placement (`send server` / `send client`) and missing `needs` are
    /// refused with `send.place`.
    fn place(&mut self, file: usize, send: &syn::Send) -> Side {
        match &send.place {
            Some(at) => {
                let side_word = match at.side {
                    Side::Server => words::SERVER,
                    Side::Client => words::CLIENT,
                    Side::Web => words::WEB,
                };
                let message = format!(
                    "`{}` writes `{side_word}` before its name: declare capabilities with `{} {side_word}` instead",
                    send.name.text,
                    words::NEEDS
                );
                self.refuse(file, at.span, ids::SEND_PLACE, message, ids::SEND_PLACE.remedy());
                at.side
            }
            None if !send.needs.is_empty() => {
                if crate::capabilities::clause_has_server(&send.needs) {
                    Side::Server
                } else {
                    Side::Client
                }
            }
            None => {
                let message = format!("`{}` says nowhere it runs", send.name.text);
                self.refuse(file, send.name.span, ids::SEND_PLACE, message, ids::SEND_PLACE.remedy());
                Side::Client
            }
        }
    }

    /// Whether `resource` is `nux/app`'s built-in `app` presence resource
    /// (`shape App { open: boolean }`), which lowers `app.open` directly to
    /// `Instr::AppOpen` and is readable on both client and server.
    pub(super) fn is_app_resource(&self, resource: usize) -> bool {
        self.resources.get(resource).is_some_and(|info| {
            info.syntax.name.text == crate::library::APP.1
                && self
                    .files
                    .get(info.file)
                    .is_some_and(|file| file.shipped && file.path == crate::library::APP.0)
        })
    }

    /// The side whose host hands a resource in, inferred from its `needs`
    /// clause (`needs server` => `server`, otherwise `client`). `nux/app`'s
    /// built-in `app` resource has no `needs` and is readable on both sides.
    /// Legacy side-first placement (`resource client` / `resource server`) and
    /// missing `needs` are refused with `resource.place`.
    fn resource_place(&mut self, file: usize, resource: &syn::Resource) -> Side {
        if resource.name.text == crate::library::APP.1
            && self
                .files
                .get(file)
                .is_some_and(|info| info.shipped && info.path == crate::library::APP.0)
        {
            return Side::Client;
        }
        match resource.place {
            Some(at) => {
                let side_word = match at.side {
                    Side::Server => words::SERVER,
                    Side::Client => words::CLIENT,
                    Side::Web => words::WEB,
                };
                let message = format!(
                    "`{}` writes `{side_word}` before its name: declare capabilities with `{} {side_word}` instead",
                    resource.name.text,
                    words::NEEDS
                );
                self.refuse(file, at.span, ids::RESOURCE_PLACE, message, ids::RESOURCE_PLACE.remedy());
                at.side
            }
            None if !resource.needs.is_empty() => {
                if crate::capabilities::clause_has_server(&resource.needs) {
                    Side::Server
                } else {
                    Side::Client
                }
            }
            None => {
                let message = format!("`{}` says no capability that provides it", resource.name.text);
                self.refuse(file, resource.name.span, ids::RESOURCE_PLACE, message, ids::RESOURCE_PLACE.remedy());
                Side::Client
            }
        }
    }

    /// `transient` on a resource a host hands in, which is never asked, so
    /// has no answer to keep (`transient.handed_in`).
    fn transient_handed_in(&mut self, file: usize, resource: &syn::Resource) {
        if let Some(at) = resource.transient {
            let message = format!("`{}` is handed in by a host, not asked of a source, so `{}` keeps nothing", resource.name.text, words::TRANSIENT);
            self.refuse(file, at, ids::TRANSIENT_HANDED_IN, message, ids::TRANSIENT_HANDED_IN.remedy());
        }
    }

    /// `retry=` on a resource a host hands in, which is never asked
    /// (`resource.retry`).
    fn retry_handed_in(&mut self, file: usize, resource: &syn::Resource) {
        if let Some(retry) = &resource.retry {
            let message = format!(
                "`{}` is handed in by a host, not asked of a source, so `{}=` cannot retry it",
                resource.name.text,
                words::RETRY
            );
            self.refuse(file, retry.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
        }
    }

    /// `persist` on a line that is no state's, a `derive`'s (`persist.derive`)
    /// or a `resource`'s (`persist.resource`): refused at the first, which
    /// says what the line is.
    fn persist_not_state(&mut self, file: usize, persist: &[Span], kind: Kind, name: &str) {
        if let Some(&at) = persist.first() {
            let line = if kind.id == ids::PERSIST_DERIVE.id { words::DERIVE } else { words::RESOURCE };
            let message = format!("`{name}` is a `{line}`, and `{}` marks a `{}`", words::PERSIST, words::STATE);
            self.refuse(file, at, kind, message, kind.remedy());
        }
    }

    /// `persist` on a state: on one of a component that is not the root
    /// (`persist.root`), refused at the first; each after the first is
    /// written twice (`persist.twice`).
    fn persist_state(&mut self, file: usize, state: &syn::State, root: bool, component: &str) {
        // An unmarked state costs nothing here.
        let [first, rest @ ..] = state.persist.as_slice() else { return };
        if !root {
            let message = format!("`{}` is a state of `{component}`, not of the root, so `{}` saves nothing", state.name.text, words::PERSIST);
            self.refuse(file, *first, ids::PERSIST_ROOT, message, ids::PERSIST_ROOT.remedy());
        }
        for &at in self.meter.each(rest) {
            let message = format!("`{}` is written more than once on `{}`'s line", words::PERSIST, state.name.text);
            self.refuse(file, at, ids::PERSIST_TWICE, message, ids::PERSIST_TWICE.remedy());
        }
    }

    /// The text written at `at` in `file`, on one line, as the author
    /// wrote it: none when it runs over more than one line or the file's
    /// text is not at hand. Charges the meter for it.
    fn written_at(&self, file: usize, at: Span) -> Option<&'a str> {
        let info = self.files.get(file)?;
        if at.start.line != at.end.line {
            return None;
        }
        let from = *info.lines.get(usize::try_from(at.start.line).ok()?.checked_sub(1)?)?;
        let line = info.text.get(from..)?.split('\n').next()?;
        let start = usize::try_from(at.start.column).ok()?.checked_sub(1)?;
        let count = usize::try_from(at.end.column).ok()?.checked_sub(1)?.checked_sub(start)?;
        let begin = line.char_indices().nth(start).map(|(byte, _)| byte)?; // unmetered: charged below, at most its line
        let end = line.get(begin..)?.char_indices().nth(count).map_or(line.len(), |(byte, _)| begin.saturating_add(byte)); // unmetered: as above
        let written = line.get(begin..end)?;
        self.meter.charge(end);
        Some(written)
    }

    /// Line `line` of `file`, as written, and the byte at which each of
    /// its characters starts: read once and charged once for its length,
    /// so that many spans on it are sliced from it ([`sliced`]) in work
    /// linear in the line.
    fn line_at(&self, file: usize, line: u32) -> Option<(&'a str, Vec<usize>)> {
        let info = self.files.get(file)?;
        let from = *info.lines.get(usize::try_from(line).ok()?.checked_sub(1)?)?;
        let text = info.text.get(from..)?.split('\n').next()?;
        self.meter.charge(text.len().saturating_mul(2));
        let starts = text.char_indices().map(|(byte, _)| byte).collect(); // unmetered: charged above, once
        Some((text, starts))
    }

    fn declare_component(&mut self, file: usize, component: &'a syn::Component, root: bool, explicitly_exported: bool) -> usize {
        let id = self.components.len();
        let recording = !root && self.writes_recording_device(component);
        let mut info = ComponentInfo {
            file,
            syntax: component,
            root,
            explicitly_exported,
            members: HashMap::new(),
            broken: HashSet::new(),
            lost: false,
            prop_syntax: Vec::new(),
            props: Vec::new(),
            prop_defaults: Vec::new(),
            props_span: None,
            slot: None,
            slots: Vec::new(),
            named_slots: HashMap::new(),
            uses_has_slot: false,
            state_syntax: Vec::new(),
            state_declared: Vec::new(),
            state_types: Vec::new(),
            state_values: Vec::new(),
            derive_syntax: Vec::new(),
            derive_types: Vec::new(),
            derive_values: Vec::new(),
            derive_server: Vec::new(),
            value_order: Vec::new(),
            action_syntax: Vec::new(),
            receives: Vec::new(),
            actions: Vec::new(),
            route_components: Vec::new(),
            hearing_syntax: Vec::new(),
            hearings: Vec::new(),
            task_syntax: Vec::new(),
            tasks: Vec::new(),
            task_phone: Vec::new(),
            mutation_syntax: Vec::new(),
            mutations: Vec::new(),
            read_syntax: Vec::new(),
            read_sources: Vec::new(),
            read_types: Vec::new(),
            read_server: Vec::new(),
            read_checked: Vec::new(),
            read_decls: Vec::new(),
            reads: Vec::new(),
            view_syntax: None,
            view: Vec::new(),
            router: None,
            ids: HashMap::new(),
            tests: Vec::new(),
            animator_syntax: None,
            animator: None,
            host_tags: Vec::new(),
            recording_syntax: recording,
            host_tag_meta: Vec::new(),
            library_widget_uses: Vec::new(),
            recording: None,
        };
        if root {
            self.declare_router_state(file, &mut info);
        }
        let mut props_seen = false;
        for member in self.meter.each(&component.members) {
            match member {
                syn::Member::Props { span, fields, comments: _ } => {
                    if props_seen {
                        self.twice(file, *span, words::PROPS);
                    } else {
                        info.props_span = Some(syn::along(span.start, syn::count(words::PROPS)));
                    }
                    props_seen = true;
                    for field in self.meter.each(fields) {
                        let index = info.prop_syntax.len();
                        if self.member(file, &mut info, &field.name, Member::Prop(index)) {
                            info.prop_syntax.push(field);
                        }
                    }
                }
                syn::Member::State(state) => {
                    self.persist_state(file, state, root, &component.name.text);
                    let index = info.state_syntax.len();
                    if self.member(file, &mut info, &state.name, Member::State(index)) {
                        info.state_syntax.push(state);
                    }
                }
                syn::Member::Derive(derive) => {
                    self.persist_not_state(file, &derive.persist, ids::PERSIST_DERIVE, &derive.name.text);
                    let index = info.derive_syntax.len();
                    if self.member(file, &mut info, &derive.name, Member::Derive(index)) {
                        info.derive_syntax.push(derive);
                    }
                }
                syn::Member::Action(action) => {
                    let index = info.action_syntax.len();
                    if self.member(file, &mut info, &action.name, Member::Action(index)) {
                        info.action_syntax.push(action);
                    }
                }
                syn::Member::Slot { span, name, comments: _ } => {
                    if root {
                        let message = format!("the root declares no `{}`: nothing uses the root in a view", words::SLOT);
                        self.refuse(file, *span, ids::SLOT_ROOT, message, ids::SLOT_ROOT.remedy());
                    } else if let Some(slot_name) = name {
                        self.not_reserved(file, slot_name, Declares::Value);
                        if !slot_name.text.as_bytes().first().is_some_and(|b| b.is_ascii_lowercase()) {
                            let message = format!("a `{}` name starts with a lowercase letter, and `{}` does not", words::SLOT, slot_name.text);
                            self.refuse(file, slot_name.span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                        } else if let Some(&first_at) = info.named_slots.get(slot_name.text.as_str()) {
                            let message = format!("`{} {}` is declared twice in `{}`", words::SLOT, slot_name.text, component.name.text);
                            let also = vec![Seen { file, at: first_at, note: format!("the first `{} {}` is here", words::SLOT, slot_name.text) }];
                            self.raise(Raised { also, ..Raised::new(file, *span, ids::SLOT_TWICE, message, ids::SLOT_TWICE.remedy()) });
                        } else {
                            if component.transferable.is_some() {
                                let message = format!(
                                    "`{}` is `{}`, so it can't declare named `{} {}`",
                                    component.name.text,
                                    words::TRANSFERABLE,
                                    words::SLOT,
                                    slot_name.text
                                );
                                self.refuse(file, *span, ids::TRANSFERABLE_SLOT, message, ids::TRANSFERABLE_SLOT.remedy());
                            }
                            info.named_slots.insert(slot_name.text.as_str(), *span);
                            info.slots.push(out::SlotDecl {
                                name: Some(slot_name.text.clone()),
                                span: *span,
                                has_fallback: false,
                            });
                        }
                    } else if let Some(first_at) = info.slot {
                        let message = format!("the unnamed `{}` is declared twice in `{}`", words::SLOT, component.name.text);
                        let also = vec![Seen { file, at: first_at, note: format!("the first `{}` is here", words::SLOT) }];
                        self.raise(Raised { also, ..Raised::new(file, *span, ids::SLOT_TWICE, message, ids::SLOT_TWICE.remedy()) });
                    } else {
                        info.slot = Some(*span);
                        info.slots.push(out::SlotDecl {
                            name: None,
                            span: *span,
                            has_fallback: false,
                        });
                    }
                }
                syn::Member::View { span, nodes, comments: _ } if root && self.table.is_some() => {
                        if self.table.as_ref().is_some_and(|table| table.view.is_some()) {
                            self.twice(file, *span, words::VIEW);
                        } else if let Some(table) = self.table.as_mut() {
                            table.view = Some(nodes.as_slice());
                        }
                    }
                syn::Member::View { span, nodes, comments: _ } => {
                    if root {
                        // A line the reader refused may have been the table
                        // this view lists.
                        if !self.table_unsure_in(file) {
                            let message = format!("the root's `{}` draws the stack, and this file has no `{}`", words::VIEW, words::ROUTES);
                            self.refuse(file, *span, ids::ROOT_VIEW_WITHOUT_ROUTES, message, ids::ROOT_VIEW_WITHOUT_ROUTES.remedy());
                        }
                    } else if info.view_syntax.is_some() {
                        self.twice(file, *span, words::VIEW);
                    } else {
                        info.view_syntax = Some(nodes.as_slice());
                    }
                }
                syn::Member::Animator(animator) => {
                    if info.animator_syntax.is_some() {
                        let message = format!("`{}` has an `{}` already: a component has one, with a `{}` for each part that plays apart", component.name.text, words::ANIMATOR, words::LAYER);
                        self.refuse(file, animator.word, ids::ANIMATOR_TWICE, message, ids::ANIMATOR_TWICE.remedy());
                    } else {
                        info.animator_syntax = Some(animator);
                    }
                }
                syn::Member::Table(table) => self.table_in_component(file, table, &component.name.text),
                syn::Member::Goal(goal) => {
                    let message = format!(
                        "a `{}` line belongs at the top of the root file, not inside `{}`",
                        words::GOAL,
                        component.name.text
                    );
                    let fix = Remedy::written(
                        Written::GoalPlaceComponent,
                        format!(
                            "Move the `{}` line to the top of the root file, at the left edge, above `{} {}`.",
                            words::GOAL,
                            words::COMPONENT,
                            component.name.text
                        ),
                    );
                    self.refuse(file, goal.span, ids::GOAL_PLACE, message, fix);
                }
                syn::Member::Hearing(hearing) => {
                    if !root && !recording {
                        let message = format!(
                            "`{} {}` is written in `{}`, and only the root, where every Experience starts, hears an event",
                            words::ON,
                            hearing.event.text,
                            component.name.text
                        );
                        let at = Span::new(hearing.span.start, hearing.event.span.end);
                        self.refuse(file, at, ids::ON_PLACE, message, ids::ON_PLACE.remedy());
                    } else {
                        info.hearing_syntax.push(hearing);
                    }
                }
                syn::Member::Task(task) => {
                    if !root && !recording {
                        self.root_only(file, task.span, words::TASK);
                    } else {
                        let index = info.task_syntax.len();
                        if self.member(file, &mut info, &task.name, Member::Task(index)) {
                            info.task_syntax.push(task);
                        }
                    }
                }
                syn::Member::Mutation(mutation) => {
                    if !root {
                        let message = format!("a mutation holds what a send of the root brings back, so only the root declares one, and `{}` is not the root", component.name.text);
                        self.refuse(file, mutation.span, ids::MUTATION_NOT_ROOT, message, ids::MUTATION_NOT_ROOT.remedy());
                    } else {
                        let index = info.mutation_syntax.len();
                        if self.member(file, &mut info, &mutation.name, Member::Mutation(index)) {
                            info.mutation_syntax.push(mutation);
                        }
                    }
                }
                syn::Member::Asked(asked) => {
                    self.persist_not_state(file, &asked.persist, ids::PERSIST_RESOURCE, &asked.name.text);
                    if !root {
                        let message = format!(
                            "a resource that asks a source is asked and held by the root, so only the root declares one, and `{}` is not the root",
                            component.name.text
                        );
                        self.refuse(file, asked.span, ids::RESOURCE_NOT_ROOT, message, ids::RESOURCE_NOT_ROOT.remedy());
                    } else {
                        let index = info.read_syntax.len();
                        if self.member(file, &mut info, &asked.name, Member::Read(index)) {
                            info.read_syntax.push(asked);
                        }
                    }
                }
                syn::Member::Test(test) => {
                    let message = format!("a test is written in a test file, not inside `{}`", component.name.text);
                    self.refuse(file, Span::new(test.span.start, test.name.span.end), ids::TEST_FILE, message, ids::TEST_FILE.remedy());
                }
                syn::Member::Resource(resource) => {
                    self.persist_not_state(file, &resource.persist, ids::PERSIST_RESOURCE, &resource.name.text);
                    self.in_component(file, resource.span, words::RESOURCE);
                }
                syn::Member::Send(send) => self.in_component(file, send.span, words::SEND),
            }
        }
        // Check that no named `slot <name>` collides with a prop, state,
        // derive, action, task, mutation, or resource of this component.
        for slot_decl in self.meter.each(&info.slots) {
            let Some(slot_name) = slot_decl.name.as_deref() else { continue };
            let Some(&present) = info.members.get(slot_name) else { continue };
            let first = match present {
                Member::Prop(index) => info.prop_syntax.get(index).map(|field| field.name.span),
                Member::State(index) => info.state_syntax.get(index).map(|state| state.name.span),
                Member::Derive(index) => info.derive_syntax.get(index).map(|derive| derive.name.span),
                Member::Action(index) => info.action_syntax.get(index).map(|action| action.name.span),
                Member::Task(index) => info.task_syntax.get(index).map(|task| task.name.span),
                Member::Mutation(index) => info.mutation_syntax.get(index).map(|mutation| mutation.name.span),
                Member::Read(index) => info.read_syntax.get(index).map(|asked| asked.name.span),
            };
            let message = format!(
                "`{} {slot_name}` shares its name with another member of `{}`",
                words::SLOT,
                component.name.text
            );
            let also: Vec<Seen> = first.map_or_else(Vec::new, |at| {
                vec![Seen { file, at, note: format!("`{slot_name}` is declared here") }]
            });
            let name_span = self
                .meter
                .each(&component.members)
                .find_map(|m| match m {
                    syn::Member::Slot { span, name: Some(n), .. } if *span == slot_decl.span => Some(n.span),
                    _ => None,
                })
                .unwrap_or(slot_decl.span);
            self.raise(Raised { also, ..Raised::new(file, name_span, ids::SLOT_NAME_CONFLICT, message, ids::SLOT_NAME_CONFLICT.remedy()) });
        }
        // Each name a member line the reader refused declares is broken,
        // where no member read is named so ([`syn::Broken`]).
        for refused in &component.broken { // unmetered: what the reader refused, which the reader bounds
            info.lost |= refused.more;
            for name in &refused.names { // unmetered: as above
                if !info.members.contains_key(name.text.as_str()) {
                    info.broken.insert(name.text.as_str());
                }
            }
        }
        self.components.push(info);
        id
    }

    /// Whether `component`'s first `view` member writes a `recording-device`
    /// element anywhere beneath it, regardless of member order.
    fn writes_recording_device(&self, component: &'a syn::Component) -> bool {
        let mut stack: Vec<&'a syn::Node> = Vec::new();
        for member in self.meter.each(&component.members) {
            if let syn::Member::View { nodes, .. } = member {
                stack.extend(self.meter.each(nodes));
                break;
            }
        }
        while let Some(node) = stack.pop() {
            if !self.meter.charge(1) {
                return false;
            }
            match node {
                syn::Node::Element(element) => {
                    if element.tag.text == crate::library::RECORDING_DEVICE {
                        return true;
                    }
                    stack.extend(self.meter.each(&element.children));
                }
                syn::Node::If { then, otherwise, .. } | syn::Node::IfCase { then, otherwise, .. } => {
                    stack.extend(self.meter.each(then));
                    if let Some(otherwise) = otherwise {
                        stack.extend(self.meter.each(&otherwise.nodes));
                    }
                }
                syn::Node::For { body, .. } => {
                    stack.extend(self.meter.each(body));
                }
                syn::Node::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        stack.extend(self.meter.each(&case.nodes));
                    }
                }
            }
        }
        false
    }

    /// The enum whose members are `written`, in this order: the one every
    /// place that writes them so names, made the first time, of the set of
    /// its members, made the first time any order of them is met, in this
    /// order. Its members' text is charged as it is looked up, and again
    /// as it is kept.
    pub(super) fn enumeration<S: AsRef<str>>(&mut self, written: &[S]) -> EnumId {
        let bytes = self.meter.each(written).map(|member| member.as_ref().len()).fold(written.len(), usize::saturating_add);
        self.meter.charge(bytes);
        let members: Vec<String> = written.iter().map(|member| member.as_ref().to_string()).collect(); // unmetered: charged above
        if let Some(&found) = self.interned.get(&members) {
            let set = self.enums.get(found).map_or(0, |info| info.set);
            return EnumId { set, written: found };
        }
        self.meter.charge(bytes);
        let set = self.set(&members);
        let enumeration = self.enums.len();
        self.interned.insert(members.clone(), enumeration);
        self.enums.push(EnumInfo { members, set });
        EnumId { set, written: enumeration }
    }

    /// The set of `members`, made in their order when no list of it was
    /// met before. A set that shares its key is the one only when each
    /// holds every member of the other: each looked up charged.
    fn set(&mut self, members: &[String]) -> usize {
        let key = set_key(&self.meter, members);
        let same = |set: &SetInfo| {
            let mine: HashSet<&str> = self.meter.each(members).map(String::as_str).collect();
            let holds = |one: &[String], other: &dyn Fn(&str) -> bool| {
                self.meter.each(one).all(|member| {
                    self.meter.charge(member.len());
                    other(member)
                })
            };
            holds(members, &|member| set.values.contains_key(member)) && holds(&set.members, &|member| mine.contains(member))
        };
        let found = self.set_of.get(&key).and_then(|sets| self.meter.each(sets).copied().find(|&set| self.sets.get(set).is_some_and(same)));
        if let Some(found) = found {
            return found;
        }
        let set = self.sets.len();
        let mut values: HashMap<String, usize> = HashMap::new();
        for (index, member) in self.meter.each(members.iter().enumerate()) {
            values.entry(member.clone()).or_insert(index);
        }
        self.set_of.entry(key).or_default().push(set);
        self.sets.push(SetInfo { members: members.to_vec(), values }); // unmetered: charged by the caller as it is kept
        set
    }

    /// The members of an enum as the place that holds it writes them.
    pub(super) fn written_members(&self, enumeration: EnumId) -> &[String] {
        self.enums.get(enumeration.written).map_or(&[], |info| info.members.as_slice())
    }

    /// The member of an enum at `position` in its set: the text of a value.
    pub(super) fn member_at(&self, enumeration: EnumId, position: usize) -> Option<&String> {
        self.sets.get(enumeration.set).and_then(|set| set.members.get(position))
    }

    /// The field of a map keyed by the enum that holds the value of its
    /// member at `position`: the member's rank in the text order of the
    /// set's members ([`primer_plan::text_order`]), each member charged.
    pub(super) fn key_field(&self, enumeration: EnumId, position: usize) -> Option<usize> {
        let set = self.sets.get(enumeration.set)?;
        let bytes = self.meter.each(&set.members).map(String::len).fold(set.members.len(), usize::saturating_add);
        let steps = usize::try_from(set.members.len().max(1).ilog2()).unwrap_or(usize::MAX).saturating_add(1);
        self.meter.charge(bytes.saturating_mul(steps));
        primer_plan::text_order(&set.members).get(position).copied()
    }

    /// The position of `member` in the enum's set, if it is one of its
    /// members, its text charged as it is looked up: a value of the enum,
    /// the same in every order its members are written in.
    pub(super) fn member_of(&self, enumeration: EnumId, member: &str) -> Option<usize> {
        self.meter.charge(member.len());
        self.sets.get(enumeration.set).and_then(|set| set.values.get(member)).copied()
    }

    /// Whether the enum `wide` holds every member of `narrow`, each
    /// member looked up charged ([`types::fits_by`]).
    pub(super) fn holds(&self, wide: EnumId, narrow: EnumId) -> bool {
        if wide == narrow {
            return true;
        }
        let (Some(wide), Some(narrow)) = (self.sets.get(wide.set), self.sets.get(narrow.set)) else { return false };
        self.meter.each(&narrow.members).all(|member| {
            self.meter.charge(member.len());
            wide.values.contains_key(member.as_str())
        })
    }

    /// Whether a value of `have` stands where `want` is needed, turned to
    /// it as it is handed ([`types::fits_by`]).
    pub(super) fn fits_value(&self, want: &Ty, have: &Ty) -> types::Fit {
        types::fits_by(want, have, Some(&|wide, narrow| self.holds(wide, narrow)))
    }

    /// The one type two values that must agree give, each turned to it
    /// ([`types::join_by`]); two enums neither of which holds the other's
    /// members give their union: the first's members in order, then each
    /// of the second's the first lacks ([`Self::union`]).
    pub(super) fn join_value(&mut self, one: &Ty, other: &Ty) -> Option<Ty> {
        if let Some(joined) = types::join_by(one, other, Some(&|wide, narrow| self.holds(wide, narrow))) {
            return Some(joined);
        }
        let (first, second, maybe) = types::enums_of(one, other)?;
        let union = Ty::Enum(self.union(first, second));
        Some(if maybe { optional(union) } else { union })
    }

    /// The enum of the members of `first`, in the order written, then
    /// each member of `second` that `first` lacks, in the order written.
    fn union(&mut self, first: EnumId, second: EnumId) -> EnumId {
        let held = self.sets.get(first.set).map(|set| &set.values);
        let (written, more) = (self.written_members(first), self.written_members(second));
        self.meter.charge(written.len().saturating_add(more.len()));
        let lacks = self.meter.each(more).filter(|member| {
            self.meter.charge(member.len());
            held.is_none_or(|held| !held.contains_key(member.as_str()))
        });
        let members: Vec<String> = written.iter().chain(lacks).cloned().collect(); // unmetered: charged above, and each member again as it is kept
        self.enumeration(&members)
    }

    /// Declares a member's name. Gives whether it was new.
    fn member(&mut self, file: usize, info: &mut ComponentInfo<'a>, name: &'a syn::Name, member: Member) -> bool {
        self.not_reserved(file, name, Declares::Value);
        let Some(&present) = info.members.get(name.text.as_str()) else {
            info.members.insert(name.text.as_str(), member);
            return true;
        };
        let first = match present {
            Member::Prop(index) => info.prop_syntax.get(index).map(|field| field.name.span),
            Member::State(index) => info.state_syntax.get(index).map(|state| state.name.span),
            Member::Derive(index) => info.derive_syntax.get(index).map(|derive| derive.name.span),
            Member::Action(index) => info.action_syntax.get(index).map(|action| action.name.span),
            Member::Task(index) => info.task_syntax.get(index).map(|task| task.name.span),
            Member::Mutation(index) => info.mutation_syntax.get(index).map(|mutation| mutation.name.span),
            Member::Read(index) => info.read_syntax.get(index).map(|asked| asked.name.span),
        };
        let message = format!("`{}` is declared twice in this component", name.text);
        let fix = Remedy::one_of(Written::MemberTwice, "", &["give this member a name no other member of the component has".to_string(), "remove it".to_string()], ".");
        self.declared_twice(file, name, message, first, fix);
        false
    }

    /// Refuses a name declared a second time: `first` is where the first
    /// is, which explains it, and `fix` is the place's own way out.
    fn declared_twice(&mut self, file: usize, name: &syn::Name, message: String, first: Option<Span>, fix: Remedy) {
        let twice = ids::NAME_DECLARED_TWICE;
        let also = first.map(|at| Seen { file, at, note: format!("the first `{}` is here", name.text) }).into_iter().collect(); // unmetered: at most one
        self.raise(Raised { also, ..Raised::new(file, name.span, twice, message, fix) });
    }

    fn root_only(&mut self, file: usize, at: Span, word: &str) {
        let message = format!("only the root holds `{word}`, and this component is not the root");
        self.refuse(file, at, ids::ROOT_ONLY, message, ids::ROOT_ONLY.remedy());
    }

    fn twice(&mut self, file: usize, at: Span, word: &str) {
        let message = format!("a component holds one `{word}`, and this is a second");
        self.refuse(file, at, ids::SYNTAX_TWICE, message, ids::SYNTAX_TWICE.remedy());
    }

    fn in_component(&mut self, file: usize, at: Span, word: &str) {
        let message = format!("a `{word}` is declared at the top of a file, never in a component");
        self.refuse(file, at, ids::DECLARATION_IN_COMPONENT, message, ids::DECLARATION_IN_COMPONENT.remedy());
    }

    // ---- Bringing names in ------------------------------------------------

    /// Files may not bring names in from each other in a circle of any length,
    /// a file that brings in from itself among them (`use.circle`). The files
    /// and their `use`s are one graph, walked once; each `use` that closes a
    /// circle is refused at its path. Returns topological dependency order
    /// (targets before importers) so `export use` re-exports resolve in one pass.
    fn circles(&mut self, index: &ModuleIndex) -> Vec<usize> {
        let mut edges: Vec<Vec<Edge>> = Vec::new();
        for (file, info) in self.meter.each(self.files.iter().enumerate()) {
            let out = self
                .meter
                .each(info.syntax.uses.iter().enumerate())
                .filter_map(|(use_idx, used)| match index.resolved(file, use_idx) {
                    UseResolution::File(to) => Some(Edge { to: *to, at: used.from.span }),
                    _ => None,
                })
                .collect();
            edges.push(out);
        }
        let walked = graph::walk(&edges, self.meter);
        for (from, edge) in self.meter.each(walked.loops) {
            let path = |file: usize| self.files.get(file).map_or("", |info| info.path);
            let message = if from == edge.to {
                format!("`{}` brings names in from itself", path(from))
            } else {
                format!("`{}` brings names in from `{}`, which brings names in from `{0}`, in a circle", path(from), path(edge.to))
            };
            self.refuse(from, edge.at, ids::USE_CIRCLE, message, ids::USE_CIRCLE.remedy());
        }
        walked.order
    }

    /// Phase 3: each file's `use`s and `export use` re-exports, resolved in
    /// topological dependency order.
    #[inline(never)]
    fn bring_in(&mut self, index: &ModuleIndex) {
        self.direct_deps = index.direct_deps.clone();
        let order = self.circles(index);
        let mut exports: Vec<HashMap<&'a str, Exported>> = Vec::new();
        for file in self.meter.each(0..self.files.len()) {
            let given = self.files.get(file).map(|info| info.own_exports.clone()).unwrap_or_default();
            exports.push(given);
        }
        for file in self.meter.each(order) {
            let Some(syntax) = self.files.get(file).map(|info| info.syntax) else { continue };
            let mut scope = self.files.get(file).map(|info| info.scope.clone()).unwrap_or_default();
            let mut file_exports = exports.get(file).cloned().unwrap_or_default();
            let mut brings_broken = false;
            let in_test_file = self.files.get(file).is_some_and(|info| info.test_file);
            let in_shipped = self.files.get(file).is_some_and(|info| info.shipped);
            let here_path = self.files.get(file).map_or("", |info| info.path);
            for (use_idx, used) in self.meter.each(syntax.uses.iter().enumerate()) {
                // A test file gives nothing, known by the path's ending
                // whether or not it is handed in: what the line names is
                // broken. A test file's own `use` line is refused as what
                // a test file does not hold ([`Self::test_file_holds`]).
                let of_test_file = words::is_test_file(&used.from.text);
                if of_test_file && !in_test_file {
                    let message = format!("`{}` is a test file, and nothing is used from one", used.from.text);
                    self.refuse(file, used.from.span, ids::USE_TEST_FILE, message, ids::USE_TEST_FILE.remedy());
                }
                brings_broken |= of_test_file;
                let resolution = if of_test_file {
                    &UseResolution::NotFound
                } else {
                    index.resolved(file, use_idx)
                };
                let from = match resolution {
                    UseResolution::File(to) => Some(*to),
                    _ => None,
                };
                // A file the reader refused as a whole gives every name
                // brought in from it broken, and is refused nothing more.
                let unread = from.and_then(|from| self.files.get(from)).is_some_and(|info| info.unread);
                // A file whose refused lines may have declared what it does
                // not give gives it broken.
                let lost = from.and_then(|from| self.files.get(from)).is_some_and(|info| info.lost);
                let given = from.filter(|_| !unread).and_then(|from| exports.get(from));
                brings_broken |= unread;
                let from_meta = from
                    .and_then(|to| self.files.get(to))
                    .map(|info| (info.shipped, info.external, info.path));
                let mut library_disallowed = false;
                let mut library_catalog_refused = false;
                if given.is_some()
                    && !in_shipped
                    && !in_test_file
                    && let Some((from_shipped, from_external, from_path)) = from_meta
                {
                    if from_shipped && !self.catalog.admits_shipped_library(from_path) {
                        library_catalog_refused = true;
                        if self.standalone
                            && from_path.starts_with(crate::library::NUXIE_NAMESPACE_PREFIX)
                            && self.catalog.name == "standalone"
                        {
                            let message = format!(
                                "`{}` is a Nuxie Cloud platform library and cannot be imported in standalone mode",
                                used.from.text
                            );
                            self.refuse(file, used.from.span, ids::STANDALONE_PLATFORM_LIBRARY, message, ids::STANDALONE_PLATFORM_LIBRARY.remedy());
                        } else {
                            let message = format!(
                                "`{}` is not available in the `{}` catalog",
                                used.from.text, self.catalog.name
                            );
                            self.refuse(file, used.from.span, ids::CATALOG_LIBRARY_DISALLOWED, message, ids::CATALOG_LIBRARY_DISALLOWED.remedy());
                            library_disallowed = true;
                        }
                    } else if from_external && !self.catalog.admits_external_library(from_path) {
                        library_catalog_refused = true;
                        let message = format!(
                            "`{}` is not available in the `{}` catalog",
                            used.from.text, self.catalog.name
                        );
                        self.refuse(file, used.from.span, ids::CATALOG_LIBRARY_DISALLOWED, message, ids::CATALOG_LIBRARY_DISALLOWED.remedy());
                        library_disallowed = true;
                    }
                }
                if given.is_none() && !unread && !of_test_file {
                    match resolution {
                        UseResolution::BlockedLocal => {
                            let message = format!("external library `{here_path}` cannot import Experience file `{}`", used.from.text);
                            self.refuse(file, used.from.span, ids::USE_NOT_FOUND, message, ids::USE_NOT_FOUND.remedy());
                        }
                        UseResolution::PrivateModule(pkg) => {
                            let message = format!(
                                "`{}` is a private module of package `{pkg}` and is not exported in its `nux.toml` `[exports]`",
                                used.from.text
                            );
                            self.refuse(file, used.from.span, ids::USE_NOT_FOUND, message, ids::USE_NOT_FOUND.remedy());
                        }
                        UseResolution::NotDirectDependency { importer, target } => {
                            let message = format!(
                                "package `{target}` is not a direct dependency of {importer}; add `{target}` under `[dependencies]` in `nux.toml`"
                            );
                            self.refuse(file, used.from.span, ids::USE_NOT_FOUND, message, ids::USE_NOT_FOUND.remedy());
                        }
                        UseResolution::Ambiguous { first_package, second_package } => {
                            let message = format!(
                                "`{}` is ambiguous: exported by both `{first_package}` and `{second_package}`",
                                used.from.text
                            );
                            self.refuse(file, used.from.span, ids::USE_NOT_FOUND, message, ids::USE_NOT_FOUND.remedy());
                        }
                        _ if used.from.text == crate::library::REMOVED_GOALS => {
                            let message = format!(
                                "`{}` was removed: an Experience's goal is one line at the top of the root file, `{} \"$purchase_completed\" {} 14d`",
                                crate::library::REMOVED_GOALS,
                                words::GOAL,
                                words::WITHIN
                            );
                            self.refuse(file, used.from.span, ids::GOAL_REMOVED, message, ids::GOAL_REMOVED.remedy());
                        }
                        _ => {
                            let message = format!("no file handed in, and no library the compiler ships, is `{}`", used.from.text);
                            self.refuse(file, used.from.span, ids::USE_NOT_FOUND, message, ids::USE_NOT_FOUND.remedy());
                        }
                    }
                }
                for use_name in self.meter.each(&used.names) {
                    let imported = &use_name.name;
                    let local = use_name.local();
                    if library_disallowed {
                        brings_broken = true;
                        let item = Item::Broken;
                        let declares = Declares::of(item);
                        self.not_reserved(file, local, declares);
                        scope.entry(local.text.as_str()).or_insert(item);
                        if used.exported {
                            file_exports.entry(local.text.as_str()).or_insert(Exported::Item(item));
                        }
                        continue;
                    }
                    let resolved_export = match given {
                        None => Some(Exported::Item(Item::Broken)),
                        Some(given) => match given.get(imported.text.as_str()).copied() {
                            Some(Exported::Item(item)) => {
                                if !library_catalog_refused
                                    && !in_shipped
                                    && !in_test_file
                                    && let Some((true, _, from_path)) = from_meta
                                    && !self.catalog.admits_shipped_item(from_path, &imported.text)
                                {
                                    let message = format!(
                                        "`{}` from `{}` is not available in the `{}` catalog",
                                        imported.text, used.from.text, self.catalog.name
                                    );
                                    self.refuse(file, imported.span, ids::CATALOG_LIBRARY_DISALLOWED, message, ids::CATALOG_LIBRARY_DISALLOWED.remedy());
                                    brings_broken = true;
                                    Some(Exported::Item(Item::Broken))
                                } else {
                                    brings_broken |= item == Item::Broken;
                                    Some(Exported::Item(item))
                                }
                            }
                            Some(global @ (Exported::Theme(_) | Exported::Keyframes(_) | Exported::Haptic(_))) => {
                                if let Some(alias) = &use_name.alias {
                                    let message = format!(
                                        "`{}` is a program-global declaration and cannot be renamed with `as {}`",
                                        imported.text, alias.text
                                    );
                                    self.refuse(file, alias.span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                                }
                                if let Exported::Theme(origin_file) = global
                                    && !used.exported
                                {
                                    self.theme_imports.push((file, origin_file, imported.span));
                                }
                                if used.exported {
                                    file_exports.entry(imported.text.as_str()).or_insert(global);
                                    let reexporter_public = self.files.get(file).is_some_and(|info| !info.private_module);
                                    if reexporter_public {
                                        match global {
                                            Exported::Theme(_) => self.theme_exported = true,
                                            Exported::Keyframes(id) => {
                                                if let Some(info) = self.keyframes.get_mut(id) {
                                                    info.exported = true;
                                                }
                                            }
                                            Exported::Haptic(id) => {
                                                if let Some(info) = self.haptics.get_mut(id) {
                                                    info.exported = true;
                                                }
                                            }
                                            Exported::Item(_) => {}
                                        }
                                    }
                                }
                                None
                            }
                            None if lost => {
                                brings_broken = true;
                                Some(Exported::Item(Item::Broken))
                            }
                            None => {
                                let is_private_decl = from
                                    .and_then(|to| self.files.get(to))
                                    .is_some_and(|info| {
                                        info.declared.contains_key(imported.text.as_str())
                                            || info.declared_globals.contains(imported.text.as_str())
                                    });
                                if is_private_decl {
                                    let message = format!(
                                        "`{}` is declared in `{}` without `export`, so other files cannot bring it in",
                                        imported.text, used.from.text
                                    );
                                    self.refuse(file, imported.span, ids::USE_NOT_EXPORTED, message, ids::USE_NOT_EXPORTED.remedy());
                                } else {
                                    let message = format!("`{}` declares nothing named `{}`", used.from.text, imported.text);
                                    let mut ways = Vec::new();
                                    if !given.is_empty() {
                                        ways.push("bring in a name the file declares at its top".to_string());
                                    }
                                    if !from.and_then(|from| self.files.get(from)).is_some_and(FileInfo::is_library) {
                                        ways.push("declare this one at the top of that file".to_string());
                                    }
                                    let fix = Remedy::one_of(Written::UseNothing, "", &ways, ".");
                                    self.refuse(file, imported.span, ids::NAME_UNKNOWN, message, fix);
                                }
                                Some(Exported::Item(Item::Broken))
                            }
                        },
                    };
                    let Some(Exported::Item(item)) = resolved_export else {
                        continue;
                    };
                    if self.collect_refs
                        && let Some(sym) = self.item_to_symbol(item)
                    {
                        let declared_name = self.item_declared_name(item);
                        let imported_differs = declared_name.is_some_and(|dn| dn != imported.text);
                        let ref_kind = if use_name.alias.is_some() {
                            crate::refs::RefKind::AliasImport
                        } else {
                            crate::refs::RefKind::Import
                        };
                        if let Some(refs) = self.symbol_refs.as_mut() {
                            refs.record_ref(
                                file,
                                imported.span,
                                sym,
                                ref_kind,
                                imported_differs,
                                None,
                                false,
                            );
                            if let Some(alias) = &use_name.alias {
                                refs.record_alias(file, alias.text.clone(), alias.span, sym);
                            } else if imported_differs {
                                refs.record_alias(file, imported.text.clone(), imported.span, sym);
                            }
                        }
                    }
                    let declares = Declares::of(item);
                    self.not_reserved(file, local, declares);
                    match scope.get(local.text.as_str()) {
                        // A broken name never collides: what is read wins,
                        // whichever comes first.
                        Some(Item::Broken) => {
                            scope.insert(local.text.as_str(), item);
                        }
                        Some(_) if item == Item::Broken => {}
                        Some(&present) if present != item => {
                            let message = format!("`{}` already names something in this file", local.text);
                            let twice = ids::NAME_DECLARED_TWICE;
                            let fix = Remedy::here(Written::UseTwice, "Leave the name out of this `use`: in this file it names what the other declaration declares.");
                            let also = self
                                .declared_at(present)
                                .map(|(at, first)| Seen { file: at, at: first.span, note: format!("`{}` is declared here", first.text) })
                                .into_iter() // unmetered: at most one
                                .collect();
                            self.raise(Raised { also, ..Raised::new(file, local.span, twice, message, fix) });
                        }
                        Some(_) => {}
                        None => {
                            scope.insert(local.text.as_str(), item);
                        }
                    }
                    if used.exported {
                        file_exports.entry(local.text.as_str()).or_insert(Exported::Item(item));
                        if let Item::Component(comp_id) = item
                            && let Some(comp) = self.components.get_mut(comp_id)
                        {
                            comp.explicitly_exported = true;
                        }
                    }
                }
            }
            // The built-in `Failure`, where the file names nothing so.
            if let Some((shape, _)) = self.built_in {
                scope.entry(words::FAILURE_SHAPE).or_insert(Item::Shape(shape));
            }
            if let Some(slot) = exports.get_mut(file) {
                *slot = file_exports;
            }
            if let Some(info) = self.files.get_mut(file) {
                info.scope = scope;
                info.brings_broken = brings_broken;
            }
        }
        self.resolve_themes(index, &exports);
        self.index_tops(exports);
    }

    // ---- Declared types ---------------------------------------------------

    /// Phase 4: every declared type, then the loops among shapes.
    fn resolve(&mut self) {
        self.resolve_type_aliases();
        for shape in self.meter.each(0..self.shapes.len()) {
            let Some((file, syntax)) = self.shapes.get(shape).map(|info| (info.file, info.syntax)) else { continue };
            let (fields, by_name) = self.fields(Site::File(file), &syntax.fields, TypeAt::Field);
            if let Some(info) = self.shapes.get_mut(shape) {
                info.fields = fields;
                info.by_name = by_name;
            }
            self.shape_rules(shape);
        }
        self.resolve_tagged_enums();
        self.judge_shapes();
        self.shape_loops();
        self.shape_entries();
        self.shape_depths();
        self.resolve_library_widgets();
        self.resolve_operations();
        for resource in self.meter.each(0..self.resources.len()) {
            let Some((file, syntax)) = self.resources.get(resource).map(|info| (info.file, info.syntax)) else {
                continue;
            };
            let ty = self.declared_type(Site::File(file), &syntax.is, TypeAt::Resource);
            if let Some(info) = self.resources.get_mut(resource) {
                info.ty = ty;
            }
        }
        for declared in self.meter.each(0..self.externs.len()) {
            let Some((file, syntax)) = self.externs.get(declared).map(|info| (info.file, info.syntax)) else { continue };
            let signature = self.signature(file, &syntax.parameters, TypeAt::Parameter, Untyped::of_send(syntax));
            let answer = match &syntax.answer {
                Some(is) => Some(self.answer_type(file, &syntax.name, syntax.source, is)),
                None if syntax.source => None,
                None => Some(poison()),
            };
            if let Some(info) = self.externs.get_mut(declared) {
                info.signature = signature;
                info.answer = answer;
            }
        }
        for send in self.meter.each(0..self.sends.len()) {
            let Some((file, syntax)) = self.sends.get(send).map(|info| (info.file, info.syntax)) else { continue };
            let signature = self.signature(file, &syntax.parameters, TypeAt::Parameter, Untyped::of_send(syntax));
            if let Some(info) = self.sends.get_mut(send) {
                info.signature = signature;
            }
        }
        for event in self.meter.each(0..self.events.len()) {
            let Some((file, syntax, place)) = self.events.get(event).map(|info| (info.file, info.syntax, info.place)) else { continue };
            let signature = self.signature(file, &syntax.parameters, TypeAt::Parameter, Untyped::Refused(syntax.span.start));
            if place == Side::Web {
                for field in self.meter.each(&signature.parameters) {
                    if is_poison(&field.ty) {
                        continue;
                    }
                    let ok = matches!(&field.ty, Ty::Optional(inner) if matches!(inner.as_ref(), Ty::Text));
                    if !ok {
                        let type_span = self
                            .meter
                            .each(&syntax.parameters)
                            .find(|p| p.span == field.span)
                            .and_then(|p| p.is.as_ref().map(|t| t.span))
                            .unwrap_or(field.span);
                        let message = format!(
                            "parameter `{}` on `{} {} {}` has type `{}`, and every `{} {}` parameter must be `option<string>`",
                            field.name.text,
                            words::EVENT,
                            words::WEB,
                            syntax.name.text,
                            self.show(&field.ty),
                            words::EVENT,
                            words::WEB
                        );
                        self.refuse(file, type_span, ids::EVENT_WEB_PARAMETER, message, ids::EVENT_WEB_PARAMETER.remedy());
                    }
                }
            }
            if let Some(info) = self.events.get_mut(event) {
                info.signature = signature;
            }
        }
        for function in self.meter.each(0..self.functions.len()) {
            let Some((file, syntax)) = self.functions.get(function).map(|info| (info.file, info.syntax)) else {
                continue;
            };
            // A function is written where it is called, so what it takes
            // and gives is never sent.
            let at = TypeAt::Function;
            let signature = self.signature(file, &syntax.parameters, at, Untyped::Refused(syntax.span.start));
            let returns = self.declared_type(Site::File(file), &syntax.returns, at).unwrap_or_else(poison);
            if let Some(info) = self.functions.get_mut(function) {
                info.signature = signature;
                info.returns = returns;
            }
        }
        for component in self.meter.each(0..self.components.len()) {
            self.resolve_component(component);
        }
        self.resolve_shape_defaults();
        self.resolve_prop_defaults();
    }

    /// Resolves compile-time fixed default expressions (`= <expr>`) declared
    /// on `shape` fields in fine-grained field-default dependency order,
    /// tracking only omitted fields with defaults (including cycles routed
    /// through top-level functions) while allowing non-cyclic references that
    /// supply fields explicitly.
    #[inline(never)]
    fn resolve_shape_defaults(&mut self) {
        let count = self.shapes.len();
        let has_any = self.meter.each(&self.shapes).any(|info| {
            self.meter.each(&info.syntax.fields).any(|field| field.default.is_some())
        });
        if !has_any {
            return;
        }
        let mut field_nodes: Vec<(usize, usize)> = Vec::new();
        let mut shape_field_nodes: Vec<Vec<Option<usize>>> = Vec::new();
        for shape in self.meter.each(0..count) {
            let Some(syntax) = self.shapes.get(shape).map(|info| info.syntax) else {
                shape_field_nodes.push(Vec::new());
                continue;
            };
            let mut row = Vec::new();
            for (field_idx, field) in self.meter.each(syntax.fields.iter().enumerate()) {
                if field.default.is_some() {
                    let id = field_nodes.len();
                    field_nodes.push((shape, field_idx));
                    row.push(Some(id));
                } else {
                    row.push(None);
                }
            }
            shape_field_nodes.push(row);
        }
        if field_nodes.is_empty() || self.meter.out() {
            return;
        }
        let fn_offset = field_nodes.len();
        let fn_count = self.functions.len();
        let total = fn_offset.saturating_add(fn_count);
        if !self.meter.charge(total) {
            return;
        }
        let mut edges: Vec<Vec<Edge>> = vec![Vec::new(); total]; // unmetered: charged above, one slot per field or function node
        for (node, &(shape, field_idx)) in self.meter.each(field_nodes.iter().enumerate()) {
            let Some((file, default_expr)) = self
                .shapes
                .get(shape)
                .and_then(|info| Some((info.file, info.syntax.fields.get(field_idx)?.default.as_ref()?)))
            else {
                continue;
            };
            let cx = self.cx(Site::File(file));
            let mut out = Vec::new();
            self.collect_default_dep_edges(&cx, default_expr, &shape_field_nodes, fn_offset, &mut out);
            if let Some(slot) = edges.get_mut(node) {
                *slot = out;
            }
        }
        for func in self.meter.each(0..fn_count) {
            let Some(body) = self.functions.get(func).map(|info| &info.syntax.body) else { continue };
            let cx = self.function_cx(func);
            let mut out = Vec::new();
            self.collect_default_dep_edges(&cx, body, &shape_field_nodes, fn_offset, &mut out);
            if let Some(slot) = edges.get_mut(fn_offset.saturating_add(func)) {
                *slot = out;
            }
        }
        let walked = graph::walk(&edges, self.meter);
        if !self.meter.charge(total) {
            return;
        }
        let mut rev_edges: Vec<Vec<usize>> = vec![Vec::new(); total]; // unmetered: charged above, one slot per node
        for (from, out_edges) in self.meter.each(edges.iter().enumerate()) {
            for edge in self.meter.each(out_edges) {
                if let Some(slot) = rev_edges.get_mut(edge.to) {
                    slot.push(from);
                }
            }
        }
        if !self.meter.charge(total.saturating_mul(3)) {
            return;
        }
        let mut visited = vec![false; total]; // unmetered: charged above, one slot per node
        let mut in_scc = vec![false; total]; // unmetered: charged above, reused scratch buffer
        let mut cyclic = vec![false; fn_offset]; // unmetered: charged above, one slot per field node
        for &start in self.meter.each(walked.order.iter().rev()) {
            if visited.get(start) != Some(&false) {
                continue;
            }
            if let Some(slot) = visited.get_mut(start) {
                *slot = true;
            }
            let mut stack = vec![start];
            let mut comp = Vec::new();
            while let Some(node) = stack.pop() {
                if !self.meter.charge(1) {
                    return;
                }
                comp.push(node);
                let incoming = rev_edges.get(node).map(Vec::as_slice).unwrap_or(&[]);
                for &prev in self.meter.each(incoming) {
                    if visited.get(prev) == Some(&false) {
                        if let Some(slot) = visited.get_mut(prev) {
                            *slot = true;
                        }
                        stack.push(prev);
                    }
                }
            }
            let has_field = self.meter.each(&comp).any(|&n| n < fn_offset);
            if !has_field {
                continue;
            }
            let is_cycle = comp.len() > 1
                || comp.first().is_some_and(|&only| {
                    let outgoing = edges.get(only).map(Vec::as_slice).unwrap_or(&[]);
                    self.meter.each(outgoing).any(|edge| edge.to == only)
                });
            if !is_cycle {
                continue;
            }
            for &node in self.meter.each(&comp) {
                if let Some(slot) = in_scc.get_mut(node) {
                    *slot = true;
                }
            }
            for &node in self.meter.each(&comp) {
                if node >= fn_offset {
                    continue;
                }
                if let Some(slot) = cyclic.get_mut(node) {
                    *slot = true;
                }
                let Some(&(shape, field_idx)) = field_nodes.get(node) else { continue };
                let Some((file, name, field_span)) = self.shapes.get(shape).and_then(|info| {
                    let f = info.syntax.fields.get(field_idx)?;
                    Some((info.file, info.syntax.name.text.clone(), f.span))
                }) else {
                    continue;
                };
                let outgoing = edges.get(node).map(Vec::as_slice).unwrap_or(&[]);
                let at = self
                    .meter
                    .each(outgoing)
                    .find(|edge| in_scc.get(edge.to) == Some(&true))
                    .map_or(field_span, |edge| edge.at);
                let message = format!("`{name}` default refers to itself through a default cycle");
                self.refuse(file, at, ids::TYPE_RECURSIVE_SHAPE, message, ids::TYPE_RECURSIVE_SHAPE.remedy());
            }
            for &node in self.meter.each(&comp) {
                if let Some(slot) = in_scc.get_mut(node) {
                    *slot = false;
                }
            }
        }
        // Pre-size defaults slots for shapes that declare at least one field
        // default, and poison cyclic defaults so callers do not cascade into
        // spurious missing-field refusals.
        for shape in self.meter.each(0..count) {
            let has_default = shape_field_nodes
                .get(shape)
                .is_some_and(|row| self.meter.each(row).any(Option::is_some));
            if !has_default {
                continue;
            }
            let len = self.shapes.get(shape).map_or(0, |info| info.fields.len());
            if !self.meter.charge(len) {
                return;
            }
            if let Some(info) = self.shapes.get_mut(shape) {
                info.defaults = vec![None; len]; // unmetered: charged above, one slot per field
            }
        }
        for (node, &(shape, field_idx)) in self.meter.each(field_nodes.iter().enumerate()) {
            if cyclic.get(node) != Some(&true) {
                continue;
            }
            let Some(field_span) = self
                .shapes
                .get(shape)
                .and_then(|info| info.syntax.fields.get(field_idx))
                .map(|f| f.span)
            else {
                continue;
            };
            if let Some(slot) = self.shapes.get_mut(shape).and_then(|info| info.defaults.get_mut(field_idx)) {
                *slot = Some(std::rc::Rc::new(poisoned(field_span)));
            }
        }
        for node in self.meter.each(walked.order) {
            if node >= fn_offset || cyclic.get(node) == Some(&true) {
                continue;
            }
            let Some(&(shape, field_idx)) = field_nodes.get(node) else { continue };
            let Some((file, syntax, field_syn, ty)) = self.shapes.get(shape).and_then(|info| {
                let field_syn = info.syntax.fields.get(field_idx)?;
                let field_decl = info.fields.get(field_idx)?;
                Some((info.file, info.syntax, field_syn, field_decl.ty.clone()))
            }) else {
                continue;
            };
            let Some(default_syn) = field_syn.default.as_ref() else { continue };
            if is_poison(&ty) {
                continue;
            }
            let mut cx = self.cx(Site::File(file));
            let set = expected::Set::Field { shape: &syntax.name.text };
            let value = self.value(&mut cx, default_syn, &ty, expected::Expected::declared(set, file, &field_syn.name));
            if let Some(at) = self.unfixed(&value, false) {
                let message = "a shape field default starts from what is fixed when the plan is made, and this reads something that changes".to_string();
                self.refuse(file, at, ids::STATE_START_NOT_FIXED, message, ids::STATE_START_NOT_FIXED.remedy());
                continue;
            }
            let stored = if expr_depth_exceeds(self.meter, &value, crate::limits::MAX_DEPTH) {
                let message = format!(
                    "an expression or a type nests at most {} levels deep, and this one goes deeper",
                    crate::limits::MAX_DEPTH
                );
                self.refuse(file, default_syn.span, ids::LIMIT_DEPTH, message, ids::LIMIT_DEPTH.remedy());
                poisoned(field_syn.span)
            } else {
                value
            };
            if let Some(slot) = self.shapes.get_mut(shape).and_then(|info| info.defaults.get_mut(field_idx)) {
                *slot = Some(std::rc::Rc::new(stored));
            }
        }
    }

    /// Walks `expr` iteratively to collect default dependency edges from a
    /// shape field default or function body to omitted shape field defaults
    /// (`0..fn_offset`) and called top-level functions (`fn_offset..`).
    fn collect_default_dep_edges(
        &self,
        cx: &Cx<'a>,
        expr: &'a syn::Expr,
        shape_field_nodes: &[Vec<Option<usize>>],
        fn_offset: usize,
        out: &mut Vec<Edge>,
    ) {
        enum Work<'a> {
            Expr(&'a syn::Expr),
            PushShadow(&'a str),
            PopShadow,
        }
        let mut work: Vec<Work<'a>> = vec![Work::Expr(expr)];
        let mut shadowed: Vec<&'a str> = Vec::new();
        while let Some(item) = work.pop() {
            if !self.meter.charge(1) {
                return;
            }
            match item {
                Work::PushShadow(name) => {
                    shadowed.push(name);
                }
                Work::PopShadow => {
                    shadowed.pop();
                }
                Work::Expr(cur) => match &cur.kind {
                    syn::ExprKind::Call { name, arguments } => {
                        let is_shadowed = self.meter.each(&shadowed).any(|&s| s == name.text.as_str());
                        if !is_shadowed {
                            match self.find(cx, name.text.as_str(), Space::Value) {
                                Found::Item(Item::Shape(to_shape)) => {
                                    if let (Some(decl), Some(to_nodes)) = (self.shapes.get(to_shape), shape_field_nodes.get(to_shape)) {
                                        let mut supplied: HashSet<&'a str> = HashSet::new();
                                        for arg in self.meter.each(arguments) {
                                            if let Some(arg_name) = arg.name.as_ref() {
                                                supplied.insert(arg_name.text.as_str());
                                            } else if let syn::ExprKind::Name(bare) = &arg.value.kind {
                                                supplied.insert(bare.as_str());
                                            }
                                        }
                                        for (f_idx, node_opt) in self.meter.each(to_nodes.iter().enumerate()) {
                                            if let Some(to_node) = *node_opt
                                                && let Some(field) = decl.fields.get(f_idx)
                                                && !supplied.contains(field.name.text.as_str())
                                            {
                                                out.push(Edge { to: to_node, at: cur.span });
                                            }
                                        }
                                    }
                                }
                                Found::Item(Item::Function(to_fn)) => {
                                    out.push(Edge { to: fn_offset.saturating_add(to_fn), at: cur.span });
                                }
                                _ => {}
                            }
                        }
                        for arg in self.meter.each(arguments) {
                            work.push(Work::Expr(&arg.value));
                        }
                    }
                    syn::ExprKind::Template(parts) => {
                        for part in self.meter.each(parts) {
                            if let syn::TemplatePart::Value(v) = part {
                                work.push(Work::Expr(v));
                            }
                        }
                    }
                    syn::ExprKind::List(items) => {
                        for elem in self.meter.each(items) {
                            work.push(Work::Expr(elem));
                        }
                    }
                    syn::ExprKind::Field { of, .. }
                    | syn::ExprKind::Is { value: of, .. }
                    | syn::ExprKind::Not(of)
                    | syn::ExprKind::Negative(of) => work.push(Work::Expr(of)),
                    syn::ExprKind::QualifiedCall { target, arguments, .. } => {
                        for arg in self.meter.each(arguments) {
                            work.push(Work::Expr(&arg.value));
                        }
                        work.push(Work::Expr(target));
                    }
                    syn::ExprKind::Index { of, index, .. } => {
                        work.push(Work::Expr(index));
                        work.push(Work::Expr(of));
                    }
                    syn::ExprKind::Lambda { receives, value } => {
                        work.push(Work::PopShadow);
                        work.push(Work::Expr(value));
                        work.push(Work::PushShadow(receives.text.as_str()));
                    }
                    syn::ExprKind::Binary { left, right, .. } => {
                        work.push(Work::Expr(right));
                        work.push(Work::Expr(left));
                    }
                    syn::ExprKind::If { condition, then, otherwise } => {
                        work.push(Work::Expr(otherwise));
                        work.push(Work::Expr(then));
                        work.push(Work::Expr(condition));
                    }
                    syn::ExprKind::Match { value, cases, .. } => {
                        for case in self.meter.each(cases.iter().rev()) {
                            let mut bound_names: Vec<&'a str> = Vec::new();
                            collect_pattern_binders(self.meter, &case.pattern, &mut bound_names);
                            for _ in self.meter.each(0..bound_names.len()) {
                                work.push(Work::PopShadow);
                            }
                            work.push(Work::Expr(&case.value));
                            for name in self.meter.each(bound_names.into_iter().rev()) {
                                work.push(Work::PushShadow(name));
                            }
                        }
                        work.push(Work::Expr(value));
                    }
                    syn::ExprKind::Name(_)
                    | syn::ExprKind::Number(_)
                    | syn::ExprKind::Percent(_)
                    | syn::ExprKind::Rem(_)
                    | syn::ExprKind::Duration { .. }
                    | syn::ExprKind::Time { .. }
                    | syn::ExprKind::TimeOfDay { .. }
                    | syn::ExprKind::Text(_)
                    | syn::ExprKind::Color(_)
                    | syn::ExprKind::Boolean(_)
                    | syn::ExprKind::None => {}
                },
            }
        }
    }

    /// Resolves compile-time fixed default expressions (`= <expr>`) declared
    /// on component `props` lines.
    #[inline(never)]
    fn resolve_prop_defaults(&mut self) {
        let count = self.components.len();
        let has_any = self.meter.each(&self.components).any(|info| {
            self.meter.each(&info.prop_syntax).any(|field| field.default.is_some())
        });
        if !has_any {
            return;
        }
        for component in self.meter.each(0..count) {
            let Some((file, syntax, prop_syntax, prop_tys)) = self.components.get(component).map(|info| {
                let tys: Vec<Ty> = self.meter.each(&info.props).map(|p| p.ty.clone()).collect();
                (info.file, info.syntax, info.prop_syntax.clone(), tys)
            }) else {
                continue;
            };
            if !self.meter.each(&prop_syntax).any(|field| field.default.is_some()) {
                continue;
            }
            if !self.meter.charge(prop_tys.len()) {
                return;
            }
            let mut defaults: Vec<Option<std::rc::Rc<out::Expr>>> = vec![None; prop_tys.len()]; // unmetered: one per prop, charged above
            for (index, (field_syn, ty)) in self.meter.each(prop_syntax.iter().zip(prop_tys.iter()).enumerate()) {
                let Some(default_syn) = field_syn.default.as_ref() else { continue };
                if is_poison(ty) {
                    continue;
                }
                if matches!(types::bare(ty), Ty::Action(_)) {
                    let message = format!("an `{}` prop cannot declare a default value", words::ACTION);
                    self.refuse(file, default_syn.span, ids::ACTION_HELD, message, ids::ACTION_HELD.remedy());
                    continue;
                }
                let mut cx = self.cx(Site::File(file));
                let set = expected::Set::Prop { component: &syntax.name.text };
                let value = self.value(&mut cx, default_syn, ty, expected::Expected::declared(set, file, &field_syn.name));
                if let Some(at) = self.unfixed(&value, false) {
                    let message = "a prop default starts from what is fixed when the plan is made, and this reads something that changes".to_string();
                    self.refuse(file, at, ids::STATE_START_NOT_FIXED, message, ids::STATE_START_NOT_FIXED.remedy());
                    continue;
                }
                let stored = if expr_depth_exceeds(self.meter, &value, crate::limits::MAX_DEPTH) {
                    let message = format!(
                        "an expression or a type nests at most {} levels deep, and this one goes deeper",
                        crate::limits::MAX_DEPTH
                    );
                    self.refuse(file, default_syn.span, ids::LIMIT_DEPTH, message, ids::LIMIT_DEPTH.remedy());
                    poisoned(field_syn.span)
                } else {
                    value
                };
                if let Some(slot) = defaults.get_mut(index) {
                    *slot = Some(std::rc::Rc::new(stored));
                }
            }
            if let Some(info) = self.components.get_mut(component) {
                info.prop_defaults = defaults;
            }
        }
    }

    /// Clones a checked compile-time default expression iteratively for a
    /// call/constructor site at `span`, rewriting spans to the site and
    /// allocating fresh internal `Read::Matched` / `item_id` binder IDs so
    /// repeated instantiations never collide in the emitter. Charges all
    /// copied text and vectors to the meter before cloning and enforces
    /// `self.typing + depth <= MAX_DEPTH` without consuming call-stack frames.
    pub(super) fn instantiate_default_expr(&mut self, file: usize, expr: &out::Expr, span: Span) -> out::Expr {
        let remaining = crate::limits::MAX_DEPTH.saturating_sub(self.typing);
        if expr_depth_exceeds(self.meter, expr, remaining) {
            let message = format!(
                "an expression or a type nests at most {} levels deep, and this one goes deeper",
                crate::limits::MAX_DEPTH
            );
            self.refuse(file, span, ids::LIMIT_DEPTH, message, ids::LIMIT_DEPTH.remedy());
            return poisoned(span);
        }
        if self.meter.out() {
            return poisoned(span);
        }
        self.instantiate_default_iter(expr, span).unwrap_or_else(|| poisoned(span))
    }

    fn instantiate_default_iter(&mut self, root: &out::Expr, span: Span) -> Option<out::Expr> {
        enum Step<'e> {
            Visit(&'e out::Expr),
            PushBinder { old_id: usize, new_id: usize },
            PopBinder,
            Template { ty: Ty, parts: Vec<Option<String>> },
            List { ty: Ty, len: usize },
            Field { ty: Ty, field: out::Field },
            Index { ty: Ty },
            Unwrap { ty: Ty },
            Not { ty: Ty },
            Negative { ty: Ty },
            As { ty: Ty },
            Given { ty: Ty, equal: bool },
            IsVariant { ty: Ty, of: out::TaggedEnumId, variant: usize },
            Binary { ty: Ty, operator: syn::Operator },
            If { ty: Ty },
            Match { ty: Ty, cases: Vec<(out::Pattern, Option<usize>, Vec<(usize, Ty)>)> },
            FnCall { ty: Ty, function: out::FunctionId, tos: Vec<out::To> },
            ShapeCall { ty: Ty, shape: out::ShapeId, has_spread: bool, fields: Vec<Option<(out::ShapeId, usize, String)>> },
            TaggedVariantCall { ty: Ty, of: out::TaggedEnumId, variant: usize, len: usize },
            Valid { ty: Ty, shape: out::ShapeId },
            Problem { ty: Ty, shape: out::ShapeId, field: usize },
            Since { ty: Ty },
            BuiltinLength { ty: Ty },
            BuiltinAbs { ty: Ty },
            BuiltinParseDigits { ty: Ty },
            BuiltinParseInt { ty: Ty },
            BuiltinParseNumber { ty: Ty },
            BuiltinRound { ty: Ty, digits: Option<u8> },
            BuiltinSum { ty: Ty, field: Option<String> },
            BuiltinSortBy { ty: Ty, field: String, desc: bool },
            BuiltinMap { ty: Ty, item_id: usize },
            BuiltinFilter { ty: Ty, item_id: usize },
            BuiltinFind { ty: Ty, item_id: usize },
            BuiltinAny { ty: Ty, item_id: usize },
            BuiltinAll { ty: Ty, item_id: usize },
            BuiltinCount { ty: Ty, item_id: usize },
            BuiltinContains { ty: Ty },
            BuiltinRemove { ty: Ty },
            BuiltinAppend { ty: Ty },
            BuiltinToggle { ty: Ty },
            RouterPath { ty: Ty, route: usize, len: usize },
            RouterChange { ty: Ty, change: out::Change, has_place: bool },
            RouterTop { ty: Ty },
            RouterDepth { ty: Ty },
            RouterQuery { ty: Ty, name: String },
        }

        let mut work: Vec<Step<'_>> = vec![Step::Visit(root)];
        let mut vals: Vec<out::Expr> = Vec::new();
        let mut remap: HashMap<usize, usize> = HashMap::new();
        let mut saved_remaps: Vec<(usize, Option<usize>)> = Vec::new();

        while let Some(step) = work.pop() {
            if !self.meter.charge(1) {
                return None;
            }
            match step {
                Step::PushBinder { old_id, new_id } => {
                    let prev = remap.insert(old_id, new_id);
                    saved_remaps.push((old_id, prev));
                }
                Step::PopBinder => {
                    if let Some((old_id, prev)) = saved_remaps.pop() {
                        match prev {
                            Some(old_mapped) => {
                                remap.insert(old_id, old_mapped);
                            }
                            None => {
                                remap.remove(&old_id);
                            }
                        }
                    }
                }
                Step::Visit(expr) => {
                    let ty = expr.ty.clone();
                    match &expr.kind {
                        out::ExprKind::Number(n) => vals.push(out::Expr { span, ty, kind: out::ExprKind::Number(*n) }),
                        out::ExprKind::Boolean(b) => vals.push(out::Expr { span, ty, kind: out::ExprKind::Boolean(*b) }),
                        out::ExprKind::Text(s) => {
                            if !self.meter.charge(s.len().max(1)) {
                                return None;
                            }
                            vals.push(out::Expr { span, ty, kind: out::ExprKind::Text(s.clone()) });
                        }
                        out::ExprKind::None => vals.push(out::Expr { span, ty, kind: out::ExprKind::None }),
                        out::ExprKind::Duration(d) => vals.push(out::Expr {
                            span,
                            ty,
                            kind: out::ExprKind::Duration(syn::Duration { span, count: d.count, unit: d.unit }),
                        }),
                        out::ExprKind::Refused => vals.push(out::Expr { span, ty, kind: out::ExprKind::Refused }),
                        out::ExprKind::Read(read) => {
                            let kind = out::ExprKind::Read(match read {
                                out::Read::Matched(id) => out::Read::Matched(remap.get(id).copied().unwrap_or(*id)),
                                other => other.clone(),
                            });
                            vals.push(out::Expr { span, ty, kind });
                        }
                        out::ExprKind::Template(parts) => {
                            let mut kinds = Vec::new();
                            let mut exprs = Vec::new();
                            for part in self.meter.each(parts) {
                                match part {
                                    out::Part::Text(s) => {
                                        if !self.meter.charge(s.len().max(1)) {
                                            return None;
                                        }
                                        kinds.push(Some(s.clone()));
                                    }
                                    out::Part::Value(v) => {
                                        kinds.push(None);
                                        exprs.push(v);
                                    }
                                }
                            }
                            if self.meter.out() {
                                return None;
                            }
                            work.push(Step::Template { ty, parts: kinds });
                            for v in self.meter.each(exprs.into_iter().rev()) {
                                work.push(Step::Visit(v));
                            }
                        }
                        out::ExprKind::List(items) => {
                            work.push(Step::List { ty, len: items.len() });
                            for item in self.meter.each(items.iter().rev()) {
                                work.push(Step::Visit(item));
                            }
                        }
                        out::ExprKind::Field { of, field } => {
                            if let out::Field::Entry(out::EntryField::Param { name, at }) = field
                                && !self.meter.charge(name.len().saturating_add(at.len()).max(1))
                            {
                                return None;
                            }
                            work.push(Step::Field { ty, field: field.clone() });
                            work.push(Step::Visit(of));
                        }
                        out::ExprKind::Index { of, index } => {
                            work.push(Step::Index { ty });
                            work.push(Step::Visit(index));
                            work.push(Step::Visit(of));
                        }
                        out::ExprKind::Unwrap(of) => {
                            work.push(Step::Unwrap { ty });
                            work.push(Step::Visit(of));
                        }
                        out::ExprKind::Not(of) => {
                            work.push(Step::Not { ty });
                            work.push(Step::Visit(of));
                        }
                        out::ExprKind::Negative(of) => {
                            work.push(Step::Negative { ty });
                            work.push(Step::Visit(of));
                        }
                        out::ExprKind::As(of) => {
                            work.push(Step::As { ty });
                            work.push(Step::Visit(of));
                        }
                        out::ExprKind::Given { value, equal } => {
                            work.push(Step::Given { ty, equal: *equal });
                            work.push(Step::Visit(value));
                        }
                        out::ExprKind::IsVariant { value, of, variant } => {
                            work.push(Step::IsVariant { ty, of: *of, variant: *variant });
                            work.push(Step::Visit(value));
                        }
                        out::ExprKind::Binary { operator, left, right } => {
                            work.push(Step::Binary { ty, operator: *operator });
                            work.push(Step::Visit(right));
                            work.push(Step::Visit(left));
                        }
                        out::ExprKind::If { condition, then, otherwise } => {
                            work.push(Step::If { ty });
                            work.push(Step::Visit(otherwise));
                            work.push(Step::Visit(then));
                            work.push(Step::Visit(condition));
                        }
                        out::ExprKind::Match { value, cases } => {
                            let mut case_meta = Vec::new();
                            let mut binders: Vec<Vec<(usize, usize)>> = Vec::new();
                            for case in self.meter.each(cases) {
                                match &case.pattern {
                                    out::Pattern::Enum { values, .. } => {
                                        if !self.meter.charge(values.len().max(1)) {
                                            return None;
                                        }
                                    }
                                    out::Pattern::TaggedVariant { alts, .. } => {
                                        if !self.meter.charge(alts.len().max(1)) {
                                            return None;
                                        }
                                    }
                                    out::Pattern::Text(values) => {
                                        for value in self.meter.each(values) {
                                            if !self.meter.charge(value.len().max(1)) {
                                                return None;
                                            }
                                        }
                                    }
                                    out::Pattern::Number(values) => {
                                        if !self.meter.charge(values.len().max(1)) {
                                            return None;
                                        }
                                    }
                                    out::Pattern::None | out::Pattern::NotGiven | out::Pattern::Else => {}
                                }
                                let mut arm_remaps = Vec::new();
                                let new_declares = case.declares.map(|old_id| {
                                    let new_id = self.alloc_matched(None, None);
                                    arm_remaps.push((old_id, new_id));
                                    new_id
                                });
                                let mut new_bindings = Vec::new();
                                for (old_id, bind_ty) in self.meter.each(&case.bindings) {
                                    let new_id = self.alloc_matched(None, None);
                                    arm_remaps.push((*old_id, new_id));
                                    new_bindings.push((new_id, bind_ty.clone()));
                                }
                                case_meta.push((case.pattern.clone(), new_declares, new_bindings));
                                binders.push(arm_remaps);
                            }
                            if self.meter.out() {
                                return None;
                            }
                            work.push(Step::Match { ty, cases: case_meta });
                            for (case, arm_remaps) in self.meter.each(cases.iter().zip(binders).rev()) {
                                for _ in self.meter.each(0..arm_remaps.len()) {
                                    work.push(Step::PopBinder);
                                }
                                work.push(Step::Visit(&case.value));
                                for (old_id, new_id) in self.meter.each(arm_remaps.into_iter().rev()) {
                                    work.push(Step::PushBinder { old_id, new_id });
                                }
                            }
                            work.push(Step::Visit(value));
                        }
                        out::ExprKind::Call(call) => match call {
                            out::Call::Function { function, arguments } => {
                                let mut tos = Vec::new();
                                for arg in self.meter.each(arguments) {
                                    tos.push(arg.to.clone());
                                }
                                if self.meter.out() {
                                    return None;
                                }
                                work.push(Step::FnCall { ty, function: *function, tos });
                                for arg in self.meter.each(arguments.iter().rev()) {
                                    work.push(Step::Visit(&arg.value));
                                }
                            }
                            out::Call::Shape { shape, spread, fields } => {
                                let mut field_meta = Vec::new();
                                for f in self.meter.each(fields) {
                                    match f {
                                        out::ShapeField::Explicit(_) => field_meta.push(None),
                                        out::ShapeField::Copied { src_shape, src_index, field_name } => {
                                            if !self.meter.charge(field_name.len().max(1)) {
                                                return None;
                                            }
                                            field_meta.push(Some((*src_shape, *src_index, field_name.clone())));
                                        }
                                    }
                                }
                                if self.meter.out() {
                                    return None;
                                }
                                work.push(Step::ShapeCall { ty, shape: *shape, has_spread: spread.is_some(), fields: field_meta });
                                for f in self.meter.each(fields.iter().rev()) {
                                    if let out::ShapeField::Explicit(expr) = f {
                                        work.push(Step::Visit(expr));
                                    }
                                }
                                if let Some(base) = spread.as_deref() {
                                    work.push(Step::Visit(base));
                                }
                            }
                            out::Call::TaggedVariant { of, variant, arguments } => {
                                work.push(Step::TaggedVariantCall { ty, of: *of, variant: *variant, len: arguments.len() });
                                for arg in self.meter.each(arguments.iter().rev()) {
                                    work.push(Step::Visit(arg));
                                }
                            }
                            out::Call::Valid { shape, of } => {
                                work.push(Step::Valid { ty, shape: *shape });
                                work.push(Step::Visit(of));
                            }
                            out::Call::Problem { shape, field, of } => {
                                work.push(Step::Problem { ty, shape: *shape, field: *field });
                                work.push(Step::Visit(of));
                            }
                            out::Call::Since(of) => {
                                work.push(Step::Since { ty });
                                work.push(Step::Visit(of));
                            }
                            out::Call::BuiltinLength(of) => {
                                work.push(Step::BuiltinLength { ty });
                                work.push(Step::Visit(of));
                            }
                            out::Call::BuiltinAbs(of) => {
                                work.push(Step::BuiltinAbs { ty });
                                work.push(Step::Visit(of));
                            }
                            out::Call::BuiltinParseDigits { text, width } => {
                                work.push(Step::BuiltinParseDigits { ty });
                                work.push(Step::Visit(width));
                                work.push(Step::Visit(text));
                            }
                            out::Call::BuiltinParseInt(of) => {
                                work.push(Step::BuiltinParseInt { ty });
                                work.push(Step::Visit(of));
                            }
                            out::Call::BuiltinParseNumber(of) => {
                                work.push(Step::BuiltinParseNumber { ty });
                                work.push(Step::Visit(of));
                            }
                            out::Call::BuiltinRound { value, digits } => {
                                work.push(Step::BuiltinRound { ty, digits: *digits });
                                work.push(Step::Visit(value));
                            }
                            out::Call::BuiltinSum { list, field } => {
                                if let Some(f) = field.as_ref()
                                    && !self.meter.charge(f.len().max(1))
                                {
                                    return None;
                                }
                                work.push(Step::BuiltinSum { ty, field: field.clone() });
                                work.push(Step::Visit(list));
                            }
                            out::Call::BuiltinSortBy { list, field, desc } => {
                                if !self.meter.charge(field.len().max(1)) {
                                    return None;
                                }
                                work.push(Step::BuiltinSortBy { ty, field: field.clone(), desc: *desc });
                                work.push(Step::Visit(list));
                            }
                            out::Call::BuiltinMap { list, item_id, body } => {
                                let new_id = self.matched.len();
                                self.matched.push(None);
                                work.push(Step::BuiltinMap { ty, item_id: new_id });
                                work.push(Step::PopBinder);
                                work.push(Step::Visit(body));
                                work.push(Step::PushBinder { old_id: *item_id, new_id });
                                work.push(Step::Visit(list));
                            }
                            out::Call::BuiltinFilter { list, item_id, body } => {
                                let new_id = self.matched.len();
                                self.matched.push(None);
                                work.push(Step::BuiltinFilter { ty, item_id: new_id });
                                work.push(Step::PopBinder);
                                work.push(Step::Visit(body));
                                work.push(Step::PushBinder { old_id: *item_id, new_id });
                                work.push(Step::Visit(list));
                            }
                            out::Call::BuiltinFind { list, item_id, body } => {
                                let new_id = self.matched.len();
                                self.matched.push(None);
                                work.push(Step::BuiltinFind { ty, item_id: new_id });
                                work.push(Step::PopBinder);
                                work.push(Step::Visit(body));
                                work.push(Step::PushBinder { old_id: *item_id, new_id });
                                work.push(Step::Visit(list));
                            }
                            out::Call::BuiltinAny { list, item_id, body } => {
                                let new_id = self.matched.len();
                                self.matched.push(None);
                                work.push(Step::BuiltinAny { ty, item_id: new_id });
                                work.push(Step::PopBinder);
                                work.push(Step::Visit(body));
                                work.push(Step::PushBinder { old_id: *item_id, new_id });
                                work.push(Step::Visit(list));
                            }
                            out::Call::BuiltinAll { list, item_id, body } => {
                                let new_id = self.matched.len();
                                self.matched.push(None);
                                work.push(Step::BuiltinAll { ty, item_id: new_id });
                                work.push(Step::PopBinder);
                                work.push(Step::Visit(body));
                                work.push(Step::PushBinder { old_id: *item_id, new_id });
                                work.push(Step::Visit(list));
                            }
                            out::Call::BuiltinCount { list, item_id, body } => {
                                let new_id = self.matched.len();
                                self.matched.push(None);
                                work.push(Step::BuiltinCount { ty, item_id: new_id });
                                work.push(Step::PopBinder);
                                work.push(Step::Visit(body));
                                work.push(Step::PushBinder { old_id: *item_id, new_id });
                                work.push(Step::Visit(list));
                            }
                            out::Call::BuiltinContains { list, value } => {
                                work.push(Step::BuiltinContains { ty });
                                work.push(Step::Visit(value));
                                work.push(Step::Visit(list));
                            }
                            out::Call::BuiltinRemove { list, value } => {
                                work.push(Step::BuiltinRemove { ty });
                                work.push(Step::Visit(value));
                                work.push(Step::Visit(list));
                            }
                            out::Call::BuiltinAppend { list, value } => {
                                work.push(Step::BuiltinAppend { ty });
                                work.push(Step::Visit(value));
                                work.push(Step::Visit(list));
                            }
                            out::Call::BuiltinToggle { list, value } => {
                                work.push(Step::BuiltinToggle { ty });
                                work.push(Step::Visit(value));
                                work.push(Step::Visit(list));
                            }
                            out::Call::Router(out::RouterCall::Path { route, values }) => {
                                work.push(Step::RouterPath { ty, route: *route, len: values.len() });
                                for v in self.meter.each(values.iter().rev()) {
                                    work.push(Step::Visit(v));
                                }
                            }
                            out::Call::Router(out::RouterCall::Change { change, router, place }) => {
                                work.push(Step::RouterChange { ty, change: *change, has_place: place.is_some() });
                                if let Some(p) = place.as_deref() {
                                    work.push(Step::Visit(p));
                                }
                                work.push(Step::Visit(router));
                            }
                            out::Call::Router(out::RouterCall::Top { router }) => {
                                work.push(Step::RouterTop { ty });
                                work.push(Step::Visit(router));
                            }
                            out::Call::Router(out::RouterCall::Depth { router }) => {
                                work.push(Step::RouterDepth { ty });
                                work.push(Step::Visit(router));
                            }
                            out::Call::Router(out::RouterCall::Query { entry, name }) => {
                                if !self.meter.charge(name.len().max(1)) {
                                    return None;
                                }
                                work.push(Step::RouterQuery { ty, name: name.clone() });
                                work.push(Step::Visit(entry));
                            }
                            other => vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(other.clone()) }),
                        },
                    }
                }
                Step::Template { ty, parts } => {
                    let val_count = self.meter.each(&parts).filter(|p| p.is_none()).count();
                    let start = vals.len().checked_sub(val_count)?;
                    let mut val_iter = vals.drain(start..); // unmetered: drained slice bounded by val_count already charged on Visit
                    let mut out_parts = Vec::new();
                    for part in self.meter.each(parts) {
                        out_parts.push(match part {
                            Some(s) => out::Part::Text(s),
                            None => out::Part::Value(val_iter.next()?),
                        });
                    }
                    drop(val_iter);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Template(out_parts) });
                }
                Step::List { ty, len } => {
                    let start = vals.len().checked_sub(len)?;
                    let items: Vec<out::Expr> = vals.drain(start..).collect(); // unmetered: drained slice bounded by len already charged on Visit
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::List(items) });
                }
                Step::Field { ty, field } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Field { of, field } });
                }
                Step::Index { ty } => {
                    let index = Box::new(vals.pop()?);
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Index { of, index } });
                }
                Step::Unwrap { ty } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Unwrap(of) });
                }
                Step::Not { ty } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Not(of) });
                }
                Step::Negative { ty } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Negative(of) });
                }
                Step::As { ty } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::As(of) });
                }
                Step::Given { ty, equal } => {
                    let value = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Given { value, equal } });
                }
                Step::IsVariant { ty, of, variant } => {
                    let value = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::IsVariant { value, of, variant } });
                }
                Step::Binary { ty, operator } => {
                    let right = Box::new(vals.pop()?);
                    let left = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Binary { operator, left, right } });
                }
                Step::If { ty } => {
                    let otherwise = Box::new(vals.pop()?);
                    let then = Box::new(vals.pop()?);
                    let condition = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::If { condition, then, otherwise } });
                }
                Step::Match { ty, cases } => {
                    let start = vals.len().checked_sub(cases.len())?;
                    let case_vals: Vec<out::Expr> = vals.drain(start..).collect(); // unmetered: drained slice bounded by cases.len() already charged on Visit
                    let subject = Box::new(vals.pop()?);
                    let mut out_cases = Vec::new();
                    for ((pattern, declares, bindings), value) in self.meter.each(cases.into_iter().zip(case_vals)) {
                        out_cases.push(out::Case { span, pattern, value, declares, bindings });
                    }
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Match { value: subject, cases: out_cases } });
                }
                Step::FnCall { ty, function, tos } => {
                    let start = vals.len().checked_sub(tos.len())?;
                    let arg_vals: Vec<out::Expr> = vals.drain(start..).collect(); // unmetered: drained slice bounded by tos.len() already charged on Visit
                    let mut out_args = Vec::new();
                    for (to, value) in self.meter.each(tos.into_iter().zip(arg_vals)) {
                        out_args.push(out::Argument { span, to, value });
                    }
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::Function { function, arguments: out_args }) });
                }
                Step::ShapeCall { ty, shape, has_spread, fields } => {
                    let explicit_count = self.meter.each(&fields).filter(|f| f.is_none()).count();
                    let start = vals.len().checked_sub(explicit_count)?;
                    let mut exp_iter = vals.drain(start..); // unmetered: drained slice bounded by explicit_count already charged on Visit
                    let mut out_fields = Vec::new();
                    for meta in self.meter.each(fields) {
                        out_fields.push(match meta {
                            None => out::ShapeField::Explicit(exp_iter.next()?),
                            Some((src_shape, src_index, field_name)) => out::ShapeField::Copied { src_shape, src_index, field_name },
                        });
                    }
                    drop(exp_iter);
                    let spread = if has_spread { Some(Box::new(vals.pop()?)) } else { None };
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::Shape { shape, spread, fields: out_fields }) });
                }
                Step::TaggedVariantCall { ty, of, variant, len } => {
                    let start = vals.len().checked_sub(len)?;
                    let arguments: Vec<out::Expr> = vals.drain(start..).collect(); // unmetered: drained slice bounded by len already charged on Visit
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::TaggedVariant { of, variant, arguments }) });
                }
                Step::Valid { ty, shape } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::Valid { shape, of }) });
                }
                Step::Problem { ty, shape, field } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::Problem { shape, field, of }) });
                }
                Step::Since { ty } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::Since(of)) });
                }
                Step::BuiltinLength { ty } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinLength(of)) });
                }
                Step::BuiltinAbs { ty } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinAbs(of)) });
                }
                Step::BuiltinParseDigits { ty } => {
                    let width = Box::new(vals.pop()?);
                    let text = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinParseDigits { text, width }) });
                }
                Step::BuiltinParseInt { ty } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinParseInt(of)) });
                }
                Step::BuiltinParseNumber { ty } => {
                    let of = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinParseNumber(of)) });
                }
                Step::BuiltinRound { ty, digits } => {
                    let value = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinRound { value, digits }) });
                }
                Step::BuiltinSum { ty, field } => {
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinSum { list, field }) });
                }
                Step::BuiltinSortBy { ty, field, desc } => {
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinSortBy { list, field, desc }) });
                }
                Step::BuiltinMap { ty, item_id } => {
                    let body = Box::new(vals.pop()?);
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinMap { list, item_id, body }) });
                }
                Step::BuiltinFilter { ty, item_id } => {
                    let body = Box::new(vals.pop()?);
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinFilter { list, item_id, body }) });
                }
                Step::BuiltinFind { ty, item_id } => {
                    let body = Box::new(vals.pop()?);
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinFind { list, item_id, body }) });
                }
                Step::BuiltinAny { ty, item_id } => {
                    let body = Box::new(vals.pop()?);
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinAny { list, item_id, body }) });
                }
                Step::BuiltinAll { ty, item_id } => {
                    let body = Box::new(vals.pop()?);
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinAll { list, item_id, body }) });
                }
                Step::BuiltinCount { ty, item_id } => {
                    let body = Box::new(vals.pop()?);
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinCount { list, item_id, body }) });
                }
                Step::BuiltinContains { ty } => {
                    let value = Box::new(vals.pop()?);
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinContains { list, value }) });
                }
                Step::BuiltinRemove { ty } => {
                    let value = Box::new(vals.pop()?);
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinRemove { list, value }) });
                }
                Step::BuiltinAppend { ty } => {
                    let value = Box::new(vals.pop()?);
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinAppend { list, value }) });
                }
                Step::BuiltinToggle { ty } => {
                    let value = Box::new(vals.pop()?);
                    let list = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::BuiltinToggle { list, value }) });
                }
                Step::RouterPath { ty, route, len } => {
                    let start = vals.len().checked_sub(len)?;
                    let values: Vec<out::Expr> = vals.drain(start..).collect(); // unmetered: drained slice bounded by len already charged on Visit
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::Router(out::RouterCall::Path { route, values })) });
                }
                Step::RouterChange { ty, change, has_place } => {
                    let place = if has_place { Some(Box::new(vals.pop()?)) } else { None };
                    let router = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::Router(out::RouterCall::Change { change, router, place })) });
                }
                Step::RouterTop { ty } => {
                    let router = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::Router(out::RouterCall::Top { router })) });
                }
                Step::RouterDepth { ty } => {
                    let router = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::Router(out::RouterCall::Depth { router })) });
                }
                Step::RouterQuery { ty, name } => {
                    let entry = Box::new(vals.pop()?);
                    vals.push(out::Expr { span, ty, kind: out::ExprKind::Call(out::Call::Router(out::RouterCall::Query { entry, name })) });
                }
            }
        }
        vals.pop()
    }

    /// The answer type of a send or a source. A source answers any type a
    /// host may give ([`TypeAt::Answer`]); a send answers a shape
    /// (`send.answer_type`), even for one value, and a plain value is
    /// refused with the one-field shape to write in its place. Poison where
    /// it is refused.
    fn answer_type(&mut self, file: usize, name: &syn::Name, source: bool, is: &'a syn::Type) -> Ty {
        let ty = self.declared_type(Site::File(file), is, TypeAt::Answer).unwrap_or_else(poison);
        if source {
            return ty;
        }
        if is_poison(&ty) || matches!(ty, Ty::Shape(_)) {
            return ty;
        }
        let shown = self.show(&ty);
        let shape = shape_named_for(&name.text, &[]);
        {
            let message = format!("`{}` answers {shown}, and a send answers a shape, even for one value: the mutation it lands in holds the shape's fields", name.text);
            let fix = Remedy::written(
                Written::SendAnswerShape,
                format!("Declare a shape of one field, `shape {shape}` with the line `value: {shown}` beneath it, write `: {shape}` in place of `: {shown}`, and read `.value` of the mutation it lands in; name the shape and its field for what they say."),
            );
            self.refuse(file, is.span, ids::SEND_ANSWER_TYPE, message, fix);
        }
        poison()
    }

    /// The mutations of the root: each holds a shape a send answers, and
    /// its `then` is a root action that takes nothing, never with
    /// `parallel`.
    fn mutations(&mut self, component: usize) {
        let Some(info) = self.components.get(component) else { return };
        let file = info.file;
        let site = Site::Component(component);
        let syntaxes = info.mutation_syntax.clone();
        let mut mutations = Vec::new();
        for mutation in self.meter.each(syntaxes) {
            let ty = self.declared_type(site, &mutation.is, TypeAt::Answer).unwrap_or_else(poison);
            let ty = if is_poison(&ty) || matches!(ty, Ty::Shape(_)) {
                ty
            } else {
                let message = format!("`{}` holds {}, and a mutation holds the shape a send answers", mutation.name.text, self.show(&ty));
                self.refuse(file, mutation.is.span, ids::MUTATION_TYPE, message, ids::MUTATION_TYPE.remedy());
                poison()
            };
            let mode = mutation.mode.map(|mode| mode.mode);
            if let Some(retry) = &mutation.retry {
                let message = format!(
                    "`{}` is a `{}` and may cause side effects, so `{}=` is not allowed here",
                    mutation.name.text,
                    words::MUTATION,
                    words::RETRY
                );
                self.refuse(file, retry.span, ids::MUTATION_RETRY, message, ids::MUTATION_RETRY.remedy());
            }
            let (then, then_takes_value) = match mutation.then.as_ref().and_then(|then| self.mutation_then(component, mutation, &ty, then)) {
                Some((action, takes_value)) => (Some(action), takes_value),
                None => (None, false),
            };
            let (else_action, else_takes_failure) = match mutation.else_action.as_ref().and_then(|else_at| self.mutation_else(component, mutation, else_at)) {
                Some((action, takes_failure)) => (Some(action), takes_failure),
                None => (None, false),
            };
            let cx = self.cx(site);
            let mut refreshes: Vec<usize> = self.meter.each(&mutation.refreshes).filter_map(|name| self.asked_named(&cx, name, words::REFRESHES)).collect();
            self.meter.charge(refreshes.len());
            refreshes.sort_unstable();
            refreshes.dedup();
            mutations.push(out::MutationDecl {
                span: mutation.span,
                name: mutation.name.clone(),
                ty,
                mode,
                then,
                then_takes_value,
                else_action,
                else_takes_failure,
                refreshes,
            });
        }
        if let Some(info) = self.components.get_mut(component) {
            info.mutations = mutations;
        }
    }

    /// The action a mutation's `then` runs: a root action that takes 0 params
    /// or 1 param matching `mutation_ty`, on a mutation that is not `parallel`.
    fn mutation_then(&mut self, component: usize, mutation: &'a syn::Mutation, mutation_ty: &Ty, then: &'a syn::ThenAt) -> Option<(usize, bool)> {
        let file = self.components.get(component)?.file;
        if mutation.mode.is_some_and(|mode| mode.mode == syn::Mode::Parallel) {
            let message = format!("`{}` is `{}`, so its answers land in no order, and a `then` runs for one answer at a time", mutation.name.text, words::PARALLEL);
            self.refuse(file, then.span, ids::MUTATION_THEN_PARALLEL, message, ids::MUTATION_THEN_PARALLEL.remedy());
            return None;
        }
        let cx = self.cx(Site::Component(component));
        let name = then.action.text.as_str();
        let at = then.action.span;
        let held = mutation.name.text.as_str();
        let found = self.find(&cx, name, Space::Value);
        if self.refuse_verdict(&cx, at, name, found, self.then_verdict(component, at, name, found, held, mutation_ty)) {
            return None;
        }
        match found {
            Found::Member(Member::Action(action)) => {
                self.record_ref(
                    file,
                    at,
                    crate::refs::SymbolId::Action { component: ComponentId(component), index: action },
                    crate::refs::RefKind::Call,
                    Some(name),
                );
                let takes_value = self.receive_count(Some(component), action) == 1;
                Some((action, takes_value))
            }
            Found::Nothing => {
                let answer = |checker: &mut Self| {
                    if checker.foreign(file, name, || crate::foreign::name(name, at, None)) {
                        return near::Unknown::Answered;
                    }
                    near::Unknown::Near(format!("nothing in reach is named `{name}`"), checker.unknown_remedy(&cx, near::Takes::Action, name))
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| checker.then_verdict(component, at, near, found, held, mutation_ty);
                self.unknown_name(&cx, at, name, &[near::Reads::Name(near::Takes::Action)], answer, verdict, |_| None);
                None
            }
            _ => None,
        }
    }

    /// What the `then` of the mutation `held` (of shape `mutation_ty`) gives
    /// `name`: an action of the root taking 0 params or 1 param matching
    /// `mutation_ty` is accepted; any other signature is `mutation.then_params`.
    fn then_verdict(&self, component: usize, at: Span, name: &str, found: Found, held: &str, mutation_ty: &Ty) -> near::Verdict {
        match found {
            Found::Member(Member::Action(action)) => {
                let receives = self.components.get(component).and_then(|info| info.receives.get(action)).map_or(&[][..], Vec::as_slice);
                match receives {
                    [] => near::Verdict::Takes,
                    [param] if is_poison(mutation_ty) || is_poison(&param.ty) || param.ty == *mutation_ty => near::Verdict::Takes,
                    [param] => near::Verdict::Refused(near::Said {
                        at,
                        kind: ids::MUTATION_THEN_PARAMS,
                        message: format!(
                            "`{name}` takes `{}`, and `{held}`'s `then` hands it nothing or `{}`",
                            self.show(&param.ty),
                            self.show(mutation_ty)
                        ),
                        fix: ids::MUTATION_THEN_PARAMS.remedy(),
                    }),
                    _ => near::Verdict::Refused(near::Said {
                        at,
                        kind: ids::MUTATION_THEN_PARAMS,
                        message: format!(
                            "`{name}` takes {} values, and `{held}`'s `then` takes 0 or 1 (`{}`)",
                            receives.len(),
                            self.show(mutation_ty)
                        ),
                        fix: ids::MUTATION_THEN_PARAMS.remedy(),
                    }),
                }
            }
            Found::Nothing | Found::Item(Item::Broken) => near::Verdict::Takes,
            _ => near::Verdict::Role(near::Role {
                kind: ids::NAME_WRONG_ROLE,
                does: format!(", and a mutation's `{}` runs an action of the root", words::THEN),
                fix: Remedy::written(Written::MutationThenRole, format!("Name an action of the root after `{}`, taking 0 parameters or 1 of the mutation's shape.", words::THEN)),
            }),
        }
    }

    /// The action a mutation's `else` runs: a root action that takes 0 params
    /// or 1 param of type `Failure`, on a mutation that is not `parallel`.
    fn mutation_else(&mut self, component: usize, mutation: &'a syn::Mutation, else_at: &'a syn::ThenAt) -> Option<(usize, bool)> {
        let file = self.components.get(component)?.file;
        if mutation.mode.is_some_and(|mode| mode.mode == syn::Mode::Parallel) {
            let message = format!("`{}` is `{}`, so its sends go out at once, and `{}` runs for one failure at a time", mutation.name.text, words::PARALLEL, words::ELSE);
            self.refuse(file, else_at.span, ids::MUTATION_PARALLEL_ELSE, message, ids::MUTATION_PARALLEL_ELSE.remedy());
            return None;
        }
        let cx = self.cx(Site::Component(component));
        let name = else_at.action.text.as_str();
        let at = else_at.action.span;
        let held = mutation.name.text.as_str();
        let found = self.find(&cx, name, Space::Value);
        if self.refuse_verdict(&cx, at, name, found, self.else_verdict(component, at, name, found, held)) {
            return None;
        }
        match found {
            Found::Member(Member::Action(action)) => {
                self.record_ref(
                    file,
                    at,
                    crate::refs::SymbolId::Action { component: ComponentId(component), index: action },
                    crate::refs::RefKind::Call,
                    Some(name),
                );
                let takes_failure = self.receive_count(Some(component), action) == 1;
                Some((action, takes_failure))
            }
            Found::Nothing => {
                let answer = |checker: &mut Self| {
                    if checker.foreign(file, name, || crate::foreign::name(name, at, None)) {
                        return near::Unknown::Answered;
                    }
                    near::Unknown::Near(format!("nothing in reach is named `{name}`"), checker.unknown_remedy(&cx, near::Takes::Action, name))
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| checker.else_verdict(component, at, near, found, held);
                self.unknown_name(&cx, at, name, &[near::Reads::Name(near::Takes::Action)], answer, verdict, |_| None);
                None
            }
            _ => None,
        }
    }

    /// What the `else` of mutation `held` gives `name`: a root action taking
    /// 0 params or 1 param of type `Failure` is accepted; any other signature
    /// is `mutation.else_params`.
    fn else_verdict(&self, component: usize, at: Span, name: &str, found: Found, held: &str) -> near::Verdict {
        match found {
            Found::Member(Member::Action(action)) => {
                let receives = self.components.get(component).and_then(|info| info.receives.get(action)).map_or(&[][..], Vec::as_slice);
                let is_failure_ty = |ty: &Ty| is_poison(ty) || self.built_in.is_some_and(|(shape, _)| *ty == Ty::Shape(out::ShapeId(shape)));
                match receives {
                    [] => near::Verdict::Takes,
                    [param] if is_failure_ty(&param.ty) => near::Verdict::Takes,
                    [param] => near::Verdict::Refused(near::Said {
                        at,
                        kind: ids::MUTATION_ELSE_PARAMS,
                        message: format!(
                            "`{name}` takes `{}`, and `{held}`'s `else` hands it nothing or `{}`",
                            self.show(&param.ty),
                            words::FAILURE_SHAPE
                        ),
                        fix: ids::MUTATION_ELSE_PARAMS.remedy(),
                    }),
                    _ => near::Verdict::Refused(near::Said {
                        at,
                        kind: ids::MUTATION_ELSE_PARAMS,
                        message: format!(
                            "`{name}` takes {} values, and `{held}`'s `else` takes 0 or 1 (`{}`)",
                            receives.len(),
                            words::FAILURE_SHAPE
                        ),
                        fix: ids::MUTATION_ELSE_PARAMS.remedy(),
                    }),
                }
            }
            Found::Nothing | Found::Item(Item::Broken) => near::Verdict::Takes,
            _ => near::Verdict::Role(near::Role {
                kind: ids::NAME_WRONG_ROLE,
                does: format!(", and a mutation's `{}` runs an action of the root", words::ELSE),
                fix: Remedy::written(Written::MutationElseRole, format!("Name an action of the root after `{}`, taking 0 parameters or 1 of type `{}`.", words::ELSE, words::FAILURE_SHAPE)),
            }),
        }
    }

    fn resolve_component(&mut self, component: usize) {
        let Some(info) = self.components.get(component) else { return };
        let site = Site::Component(component);
        let prop_syntax = info.prop_syntax.clone();
        let state_syntax = info.state_syntax.clone();
        let action_syntax = info.action_syntax.clone();
        let mut props = Vec::new();
        for field in self.meter.each(prop_syntax) {
            let ty = self.declared_type(site, &field.is, TypeAt::Prop).unwrap_or_else(poison);
            props.push(FieldDecl { span: field.span, name: field.name.clone(), ty, label: None, rules: Vec::new() });
        }
        let mut state_declared = Vec::new();
        for (index, state) in self.meter.each(state_syntax.iter().enumerate()) {
            let ty = if self.is_router_state(component, index) {
                Some(Ty::Router)
            } else {
                state.is.as_ref().map(|is| self.declared_type(site, is, TypeAt::State).unwrap_or_else(poison))
            };
            state_declared.push(ty);
        }
        let mut receives = Vec::new();
        let file = self.site_file(site);
        for action in self.meter.each(&action_syntax) {
            for field in self.meter.each(&action.receives) {
                self.not_reserved(file, &field.name, Declares::Value);
            }
            if !action.untyped.is_empty() {
                let written = self.meter.each(action.receives.iter().map(|field| field.span.end).chain(action.untyped.iter().map(|parameter| parameter.span.end)));
                let last = written.max().unwrap_or(action.name.span.end);
                for parameter in self.meter.each(&action.untyped) {
                    self.type_missing(file, action.span.start, parameter, last);
                }
            }
            let (mut fields, _) = self.fields(site, &action.receives, TypeAt::Receives);
            // A parameter refused for its missing type still takes its
            // place, of no type, so what hands the action a value or reads
            // the parameter is not refused for it a second time.
            for parameter in self.meter.each(&action.untyped) {
                fields.push(FieldDecl { span: parameter.span, name: parameter.name.clone(), ty: poison(), label: None, rules: Vec::new() });
            }
            fields.sort_by_key(|field| field.span.start); // unmetered: the action's own parameters, charged above
            receives.push(fields);
        }
        if let Some(info) = self.components.get_mut(component) {
            info.props = props;
            info.state_types = state_declared.clone();
            info.state_declared = state_declared;
            info.receives = receives;
        }
        // The sources first, so a mutation's `refreshes` knows a count.
        self.read_sources(component);
        self.mutations(component);
    }

    /// The source each resource of the root asks, and the type it reads
    /// as: a `source` in reach, never a `send` (`send.read`).
    fn read_sources(&mut self, component: usize) {
        let Some(info) = self.components.get(component) else { return };
        let syntaxes = info.read_syntax.clone();
        let cx = self.cx(Site::Component(component));
        let mut sources = Vec::new();
        let mut types = Vec::new();
        let mut unchecked = Vec::new();
        for asked in self.meter.each(syntaxes) {
            let source = self.source_named(&cx, asked);
            if let Some(source_id) = source {
                let (src_name, src_span) = match &asked.call.kind {
                    syn::ExprKind::Call { name, .. } => (name.text.as_str(), name.span),
                    syn::ExprKind::Name(name) => (name.as_str(), asked.call.span),
                    _ => ("", asked.call.span),
                };
                self.record_ref(
                    cx.file(),
                    src_span,
                    crate::refs::SymbolId::Extern(out::ExternId(source_id)),
                    crate::refs::RefKind::Call,
                    Some(src_name),
                );
            }
            let ty = match source {
                Some(source) => {
                    let read = ReadAt { form: ReadForm::Resource, name: &asked.name, call: &asked.call, is: asked.is.as_ref() };
                    self.read_type(cx.file(), Site::Component(component), source, read)
                }
                None => poison(),
            };
            sources.push(source);
            types.push(ty);
            unchecked.push(false);
        }
        if let Some(info) = self.components.get_mut(component) {
            info.read_sources = sources;
            info.read_types = types;
            info.read_server.clone_from(&unchecked);
            info.read_checked = unchecked;
            info.read_decls = info.read_checked.iter().map(|_| None).collect(); // unmetered: one for each resource, charged by the loop above
        }
    }

    /// The type of the answer a read of `source` holds, written at `read`
    /// in `file` and resolved at `site`: the one place this is decided, for
    /// a `resource` of the root and a `let` in steps. A source that says
    /// what it answers gives its type, and a type written at the read is
    /// that one, which the read keeps as written, or is refused
    /// (`resource.shape_differs`); one that does not
    /// is given its type by the read, which must write it
    /// (`resource.shape_missing`). A written type is held to what a source
    /// may answer ([`TypeAt::Answer`]), as a declared one is. Poison where
    /// it is refused.
    pub(in crate::check) fn read_type(&mut self, file: usize, site: Site, source: usize, read: ReadAt<'a>) -> Ty {
        let Some(declared) = self.externs.get(source).map(|info| info.answer.clone()) else { return poison() };
        let written = read.is.map(|is| self.declared_type(site, is, TypeAt::Answer).unwrap_or_else(poison));
        if self.is_response(source) {
            return self.response_type(file, read, written);
        }
        if self.is_records_singular(source) {
            return self.records_type(file, read, written, false);
        }
        if self.is_records_plural(source) {
            return self.records_type(file, read, written, true);
        }
        if self.is_assigned(source) {
            return self.assigned_type(file, read, written);
        }
        match (declared, written) {
            (Some(answer), None) => answer,
            (None, Some(ty)) => ty,
            (None, None) => {
                self.shape_missing(file, read);
                poison()
            }
            (Some(answer), Some(ty)) if is_poison(&answer) || is_poison(&ty) => answer,
            // The read keeps the type it writes: an enum's values listed
            // in another order than the source's are one type, and the
            // first value written at the read is its empty value.
            (Some(answer), Some(ty)) if answer == ty => ty,
            (Some(answer), Some(_)) => {
                self.shape_differs(file, read, &answer);
                answer
            }
        }
    }

    /// `resource.shape_missing`: a read of a source that does not say what
    /// it answers, and writes no type.
    fn shape_missing(&mut self, file: usize, read: ReadAt<'a>) {
        let name = &read.name.text;
        let source = read.source_name();
        let call = self.written_at(file, read.call.span).map_or_else(|| format!("{source}(…)"), str::to_string);
        let ty = shape_named_for(name, &[]);
        let word = read.form.word();
        let message = format!(
            "`{word} {name} = {call}`: `{source}` does not say what it answers, so say it here, after the name: a shape declared for it, `{shape} {ty}` with its fields and `{word} {name}: {ty} = {call}`, or the values it holds, each quoted, `{word} {name}: {enum_}{open}\"a\", \"b\"{close} = {call}`.",
            shape = words::SHAPE,
            enum_ = words::ENUM,
            open = words::ENUM_OPEN,
            close = words::ENUM_CLOSE,
        );
        self.refuse(file, read.name.span, ids::RESOURCE_SHAPE_MISSING, message, ids::RESOURCE_SHAPE_MISSING.remedy());
    }

    /// Whether the source declared at `source` is `nuxie/person`'s
    /// `count` ([`crate::library::COUNT`]), and no source of the program's
    /// own of that name. The one test of whether a read is a count: a
    /// read of it is kept as a fact her device and the server work out as
    /// she tracks, and nothing asks it ([`out::ReadDecl::count`]).
    pub(in crate::check) fn is_count(&self, source: usize) -> bool {
        let (path, name) = crate::library::COUNT;
        self.externs
            .get(source)
            .is_some_and(|info| info.source && info.syntax.name.text == name && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path))
    }

    /// Whether resource `index` of `component` reads `nuxie/person`'s
    /// `count` ([`Self::is_count`]).
    pub(in crate::check) fn is_count_read(&self, component: usize, index: usize) -> bool {
        self.components.get(component).and_then(|info| info.read_sources.get(index)).copied().flatten().is_some_and(|source| self.is_count(source))
    }

    /// Whether the source declared at `source` is `nuxie/responses`'s
    /// `response` ([`crate::library::RESPONSE`]), and no source of the
    /// program's own of that name.
    fn is_response(&self, source: usize) -> bool {
        let (path, name) = crate::library::RESPONSE;
        self.externs
            .get(source)
            .is_some_and(|info| info.source && info.syntax.name.text == name && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path))
    }

    /// Whether the source declared at `source` is one of `nuxie/records`'s
    /// singular lookups (`publicRecord` or `customerRecord`).
    fn is_records_singular(&self, source: usize) -> bool {
        let (path, pub_name) = crate::library::PUBLIC_RECORD;
        let (_, cust_name) = crate::library::CUSTOMER_RECORD;
        self.externs.get(source).is_some_and(|info| {
            info.source
                && (info.syntax.name.text == pub_name || info.syntax.name.text == cust_name)
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path)
        })
    }

    /// Whether the source declared at `source` is one of `nuxie/records`'s
    /// plural lookups (`publicRecords` or `customerRecords`).
    fn is_records_plural(&self, source: usize) -> bool {
        let (path, pub_name) = crate::library::PUBLIC_RECORDS;
        let (_, cust_name) = crate::library::CUSTOMER_RECORDS;
        self.externs.get(source).is_some_and(|info| {
            info.source
                && (info.syntax.name.text == pub_name || info.syntax.name.text == cust_name)
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path)
        })
    }

    /// The type of a read of `nuxie/records`: `option<Shape>` for singular
    /// (`publicRecord`/`customerRecord`) and `Shape[]` for plural
    /// (`publicRecords`/`customerRecords`).
    fn records_type(&mut self, file: usize, read: ReadAt<'a>, written: Option<Ty>, plural: bool) -> Ty {
        let name = &read.name.text;
        let word = read.form.word();
        let call = self.written_at(file, read.call.span).map_or_else(|| format!("{}(…)", read.source_name()), str::to_string);
        let optional = |inner: &str| format!("{}{}{inner}{}", words::OPTION, words::ENUM_OPEN, words::ENUM_CLOSE);
        let list_of = |inner: &str| format!("{inner}{}{}", words::OPEN_LIST, words::CLOSE_LIST);
        let Some(ty) = written else {
            let example = self.example_shape(name);
            let target = if plural { list_of(&example) } else { optional(&example) };
            let message = format!(
                "`{word} {name} = {call}`: say the record shape as its type: `{word} {name}: {target} = {call}`."
            );
            self.refuse(file, read.name.span, ids::RESOURCE_SHAPE_MISSING, message, ids::RESOURCE_SHAPE_MISSING.remedy());
            return poison();
        };
        let Some(is) = read.is else { return poison() };
        if is_poison(&ty) {
            return ty;
        }
        let shown = self.written_at(file, is.span).map_or_else(|| self.show(&ty), str::to_string);
        if plural {
            match ty {
                Ty::List(inner) if matches!(*inner, Ty::Shape(_)) => Ty::List(inner),
                Ty::Shape(shape) => {
                    let shape_name = self.shapes.get(shape.0).map_or_else(|| shown.clone(), |info| info.syntax.name.text.clone());
                    let read_ty = list_of(&shape_name);
                    let message = format!(
                        "`{word} {name}: {shown} = {call}`: `{}` returns a list of `{shape_name}` records. Write `{word} {name}: {read_ty} = {call}`.",
                        read.source_name(),
                    );
                    let write = Some(ids::Edit { at: is.span, text: list_of(&shown) });
                    self.raise(Raised { write, ..Raised::new(file, is.span, ids::RECORDS_SHAPE, message, ids::RECORDS_SHAPE.remedy()) });
                    poison()
                }
                _ => {
                    let example = self.example_shape(name);
                    let message = format!(
                        "`{word} {name}: {shown} = {call}`: `{}` returns a list of a declared shape, such as `{}`.",
                        read.source_name(),
                        list_of(&example),
                    );
                    self.refuse(file, is.span, ids::RECORDS_SHAPE, message, ids::RECORDS_SHAPE.remedy());
                    poison()
                }
            }
        } else {
            match ty {
                Ty::Optional(inner) if matches!(*inner, Ty::Shape(_)) => Ty::Optional(inner),
                Ty::Shape(shape) => {
                    let shape_name = self.shapes.get(shape.0).map_or_else(|| shown.clone(), |info| info.syntax.name.text.clone());
                    let a = a_or_an(&shape_name);
                    let read_ty = optional(&shape_name);
                    let message = format!(
                        "`{word} {name}: {shown} = {call}`: no matching `{shape_name}` record may exist, so `{}` returns an `{read_ty}` rather than {a} `{shape_name}`. Write `{word} {name}: {read_ty} = {call}`.",
                        read.source_name(),
                    );
                    let write = Some(ids::Edit { at: is.span, text: optional(&shown) });
                    self.raise(Raised { write, ..Raised::new(file, is.span, ids::RECORDS_SHAPE, message, ids::RECORDS_SHAPE.remedy()) });
                    poison()
                }
                _ => {
                    let example = self.example_shape(name);
                    let message = format!(
                        "`{word} {name}: {shown} = {call}`: `{}` returns an optional of a declared shape, such as `{}`.",
                        read.source_name(),
                        optional(&example),
                    );
                    self.refuse(file, is.span, ids::RECORDS_SHAPE, message, ids::RECORDS_SHAPE.remedy());
                    poison()
                }
            }
        }
    }

    /// Whether the source declared at `source` is `nuxie/experiments`'s
    /// `assigned` ([`crate::library::ASSIGNED`]), and no source of the
    /// program's own of that name.
    pub(in crate::check) fn is_assigned(&self, source: usize) -> bool {
        let (path, name) = crate::library::ASSIGNED;
        self.externs
            .get(source)
            .is_some_and(|info| info.source && info.syntax.name.text == name && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path))
    }

    /// The type of a read of `assigned`, written at `read` in `file`, as
    /// `written` resolved its type: an enum of at least two versions, or an
    /// optional of such an enum (`assigned.type`), and with no type at all
    /// `resource.shape_missing`.
    fn assigned_type(&mut self, file: usize, read: ReadAt<'a>, written: Option<Ty>) -> Ty {
        let Some(ty) = written else {
            self.shape_missing(file, read);
            return poison();
        };
        let Some(is) = read.is else { return poison() };
        if is_poison(&ty) {
            return ty;
        }
        let enumeration = match &ty {
            Ty::Enum(enumeration) => Some(*enumeration),
            Ty::Optional(inner) => match &**inner {
                Ty::Enum(enumeration) => Some(*enumeration),
                _ => None,
            },
            _ => None,
        };
        let name = &read.name.text;
        let word = read.form.word();
        let shown = self.written_at(file, is.span).map_or_else(|| self.show(&ty), str::to_string);
        let call = self.written_at(file, read.call.span).map_or_else(|| format!("{}(…)", read.source_name()), str::to_string);
        match enumeration {
            Some(enumeration) => {
                let count = self.written_members(enumeration).len();
                if count < 2 {
                    let message = format!(
                        "`{word} {name}: {shown} = {call}`: an experiment needs at least two versions, such as `{enum_}{open}\"calm\", \"sleep\"{close}`.",
                        enum_ = words::ENUM,
                        open = words::ENUM_OPEN,
                        close = words::ENUM_CLOSE,
                    );
                    self.refuse(file, is.span, ids::ASSIGNED_TYPE, message, ids::ASSIGNED_TYPE.remedy());
                    return poison();
                }
                let mut has_empty = false;
                let mut has_holdout = false;
                let members = self.enums.get(enumeration.written).map_or(&[][..], |info| info.members.as_slice());
                for member in self.meter.each(members) {
                    if member.trim().is_empty() {
                        has_empty = true;
                    } else if member == "$holdout" {
                        has_holdout = true;
                    }
                }
                if has_empty {
                    let message = format!(
                        "`{word} {name}: {shown} = {call}`: experiment version names cannot be empty.",
                    );
                    self.refuse(file, is.span, ids::ASSIGNED_TYPE, message, ids::ASSIGNED_TYPE.remedy());
                    return poison();
                }
                if has_holdout {
                    let message = format!(
                        "`{word} {name}: {shown} = {call}`: `\"$holdout\"` is reserved for holdout traffic; pass `{}=` instead.",
                        crate::library::ASSIGNED_HOLDOUT,
                    );
                    self.refuse(file, is.span, ids::ASSIGNED_TYPE, message, ids::ASSIGNED_TYPE.remedy());
                    return poison();
                }
                ty
            }
            None => {
                let message = format!(
                    "`{word} {name}: {shown} = {call}`: `{}` states its versions as an `{enum_}{open}…{close}` of at least two quoted names, or `{option}{open}{enum_}{open}…{close}{close}` with a holdout.",
                    read.source_name(),
                    enum_ = words::ENUM,
                    option = words::OPTION,
                    open = words::ENUM_OPEN,
                    close = words::ENUM_CLOSE,
                );
                self.refuse(file, is.span, ids::ASSIGNED_TYPE, message, ids::ASSIGNED_TYPE.remedy());
                poison()
            }
        }
    }

    /// The type of a read of `response`, written at `read` in `file`, as
    /// `written` resolved its type: it states the form as an optional of a
    /// declared shape (`response.shape`), and with no type at all it is
    /// `resource.shape_missing`, with a message that writes the read out.
    /// A read taken is kept, so whether a `submit` hands over its shape is
    /// judged at the end ([`Self::responses_unsubmitted`]). Poison where it
    /// is refused, or where its type was itself refused.
    fn response_type(&mut self, file: usize, read: ReadAt<'a>, written: Option<Ty>) -> Ty {
        let name = &read.name.text;
        let word = read.form.word();
        let call = self.written_at(file, read.call.span).map_or_else(|| format!("{}()", read.source_name()), str::to_string);
        let Some(ty) = written else {
            let example = self.example_shape(name);
            let message = format!(
                "`{word} {name} = {call}`: say which form by its shape, as an option: `{word} {name}: {}{}{example}{} = {call}`.",
                words::OPTION,
                words::ENUM_OPEN,
                words::ENUM_CLOSE
            );
            self.refuse(file, read.name.span, ids::RESOURCE_SHAPE_MISSING, message, ids::RESOURCE_SHAPE_MISSING.remedy());
            return poison();
        };
        let Some(is) = read.is else { return poison() };
        if is_poison(&ty) {
            return ty;
        }
        let shown = self.written_at(file, is.span).map_or_else(|| self.show(&ty), str::to_string);
        match ty {
            Ty::Optional(inner) if matches!(*inner, Ty::Shape(_)) => {
                if let Ty::Shape(shape) = *inner {
                    self.responses.push(ResponseRead { file, at: is.span, shape: shape.0, line: format!("{word} {name}: {shown} = {call}") });
                }
                Ty::Optional(inner)
            }
            Ty::Shape(shape) => {
                let shape_name = self.shapes.get(shape.0).map_or_else(|| shown.clone(), |info| info.syntax.name.text.clone());
                let a = a_or_an(&shape_name);
                let optional = |inner: &str| format!("{}{}{inner}{}", words::OPTION, words::ENUM_OPEN, words::ENUM_CLOSE);
                let message = format!(
                    "`{word} {name}: {shown} = {call}`: the person may not have submitted {a} `{shape_name}` yet, so the read is an `{read}`. Write `{word} {name}: {read} = {call}`.",
                    read = optional(&shape_name)
                );
                let write = Some(ids::Edit { at: is.span, text: optional(&shown) });
                self.raise(Raised { write, ..Raised::new(file, is.span, ids::RESPONSE_SHAPE, message, ids::RESPONSE_SHAPE.remedy()) });
                poison()
            }
            _ => {
                let example = self.example_shape(name);
                let message = format!(
                    "`{word} {name}: {shown} = {call}`: `{}` reads back a form, so its type is an option of a shape you declare, such as `{}{}{example}{}`.",
                    read.source_name(),
                    words::OPTION,
                    words::ENUM_OPEN,
                    words::ENUM_CLOSE
                );
                self.refuse(file, is.span, ids::RESPONSE_SHAPE, message, ids::RESPONSE_SHAPE.remedy());
                poison()
            }
        }
    }

    /// A shape to name in a message about a read of `response` named
    /// `name` that states none: the first shape the program's own files
    /// declare, or one named for the read.
    fn example_shape(&self, name: &str) -> String {
        let built_in = self.built_in.map(|(shape, _)| shape);
        self.meter
            .each(self.shapes.iter().enumerate())
            .find(|(at, info)| Some(*at) != built_in && self.files.get(info.file).is_some_and(|file| !file.is_library() && !file.test_file))
            .map_or_else(|| shape_named_for(name, &[]), |(_, info)| info.syntax.name.text.clone())
    }

    /// The last phase, when nothing else was refused: each read of
    /// `response` whose shape no `submit` in the program hands over is
    /// refused (`response.not_submitted`). A refusal may have left a
    /// `submit` unread, so it is said only of a program nothing else is
    /// refused in.
    fn responses_unsubmitted(&mut self) {
        if self.responses.is_empty() {
            return;
        }
        let submit = self.meter.each(0..self.sends.len()).find(|&send| self.is_submit(send));
        let handed: HashSet<usize> = submit
            .and_then(|send| self.sends.get(send))
            .map(|info| self.meter.each(info.handed.of(0)).map(|shape| shape.0).collect())
            .unwrap_or_default();
        let (_, submit_name) = crate::library::SUBMIT;
        let reads = std::mem::take(&mut self.responses);
        for read in self.meter.each(&reads) {
            if handed.contains(&read.shape) {
                continue;
            }
            let shape_name = self.shapes.get(read.shape).map_or_else(String::new, |info| info.syntax.name.text.clone());
            let a = a_or_an(&shape_name);
            let message = format!(
                "`{}`: nothing in this Experience submits {a} `{shape_name}`, so there is nothing to read back. Write `{submit_name}(answers)` for {a} `{shape_name}` in this Experience, or state the shape it does submit.",
                read.line
            );
            self.refuse(read.file, read.at, ids::RESPONSE_NOT_SUBMITTED, message, ids::RESPONSE_NOT_SUBMITTED.remedy());
        }
        self.responses = reads;
    }

    /// Whether the send declared at `send` is `nuxie/responses`'s
    /// `submit` ([`crate::library::SUBMIT`]).
    fn is_submit(&self, send: usize) -> bool {
        let (path, name) = crate::library::SUBMIT;
        self.sends.get(send).is_some_and(|info| info.syntax.name.text == name && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path))
    }

    /// `resource.shape_differs`: a type written on a read of a source that
    /// declares another; the edit takes the written type off.
    fn shape_differs(&mut self, file: usize, read: ReadAt<'a>, answer: &Ty) {
        let Some(is) = read.is else { return };
        let name = &read.name.text;
        let source = read.source_name();
        let call = if matches!(&read.call.kind, syn::ExprKind::Call { arguments, .. } if !arguments.is_empty()) { format!("{source}(…)") } else { format!("{source}()") };
        let written = self.written_at(file, is.span).unwrap_or("…");
        let shown = self.show(answer);
        let word = read.form.word();
        let message = format!("`{word} {name}: {written} = {call}`: `{source}` answers `{shown}`. Write `{word} {name} = {call}`.");
        let write = Some(ids::Edit { at: Span::new(read.name.span.end, is.span.end), text: String::new() });
        self.raise(Raised { write, ..Raised::new(file, is.span, ids::RESOURCE_SHAPE_DIFFERS, message, ids::RESOURCE_SHAPE_DIFFERS.remedy()) });
    }

    /// The source a resource asks: what its call names, refusing anything
    /// but a source.
    fn source_named(&mut self, cx: &Cx<'a>, asked: &'a syn::Asked) -> Option<usize> {
        let file = cx.file();
        let (name, name_span, arguments): (&'a str, Span, &'a [syn::Argument]) = match &asked.call.kind {
            syn::ExprKind::Name(name) => (name.as_str(), asked.call.span, &[]),
            syn::ExprKind::Call { name, arguments } => (name.text.as_str(), name.span, arguments.as_slice()),
            _ => return None,
        };
        let call_at = asked.call.span;
        let read = asked.name.text.as_str();
        let found = self.find(cx, name, Space::Value);
        if self.refuse_verdict(cx, name_span, name, found, self.source_verdict(call_at, name, found, read)) {
            return None;
        }
        match found {
            Found::Item(Item::Extern(declared)) => Some(declared),
            Found::Nothing => {
                let answer = |checker: &mut Self| {
                    if checker.foreign(file, name, || crate::foreign::name(name, name_span, expr::first_name(arguments))) {
                        return near::Unknown::Answered;
                    }
                    near::Unknown::Near(format!("nothing in reach is named `{name}`"), checker.unknown_remedy(cx, near::Takes::Source, name))
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| checker.source_verdict(call_at, near, found, read);
                self.unknown_name(cx, name_span, name, &[near::Reads::Name(near::Takes::Source)], answer, verdict, |_| None);
                None
            }
            _ => None,
        }
    }

    /// What a resource that asks a source, `resource read = name(…)`, the
    /// call at `at`, gives `name`, where the resolver finds `found`
    /// ([`near::Verdict`]): a source is asked; a send, which makes
    /// something happen, is `send.read`; a name of another kind is refused
    /// for what it is.
    fn source_verdict(&self, at: Span, name: &str, found: Found, read: &str) -> near::Verdict {
        match found {
            Found::Item(Item::Extern(declared)) if self.externs.get(declared).is_some_and(|info| info.source) => near::Verdict::Takes,
            Found::Nothing | Found::Item(Item::Broken) => near::Verdict::Takes,
            Found::Item(Item::Extern(_) | Item::Send(_)) => near::Verdict::Refused(near::Said {
                at,
                kind: ids::SEND_READ,
                message: format!(
                    "`{name}` is {}, which makes something happen, and a `{}` asks a `{}`, which answers without changing anything",
                    self.denotes(found),
                    words::RESOURCE,
                    words::SOURCE
                ),
                fix: ids::SEND_READ.remedy(),
            }),
            _ => near::Verdict::Role(near::Role {
                kind: ids::NAME_WRONG_ROLE,
                does: format!(", and a `{}` asks a source: `{} {read} = check(name=name)`", words::RESOURCE, words::RESOURCE),
                fix: Remedy::written(Written::ReadNotSource, format!("Ask a source in reach here, one declared `{} server check(…): Answer`.", words::SOURCE)),
            }),
        }
    }

    /// Phase 5d: the resources of the root whose `when` and arguments
    /// the walk of the derives left unchecked, which happens only where
    /// the derives loop; then each resource in the order written.
    fn reads(&mut self) {
        let component = self.root;
        let Some(info) = self.components.get(component) else { return };
        let count = info.read_syntax.len();
        for index in self.meter.each(0..count) {
            let checked = self.components.get(component).and_then(|info| info.read_checked.get(index)).copied().unwrap_or(true);
            if !checked {
                self.read_bodies(component, index);
            }
        }
        if let Some(info) = self.components.get_mut(component) {
            info.reads = core::mem::take(&mut info.read_decls).into_iter().flatten().collect(); // unmetered: one for each resource
        }
    }

    /// Whether the server makes read `read` of `component` ahead of time,
    /// when it prepares a person's data, so the Experience starts with its
    /// answer. This is the one place the rule is written. A read is
    /// prepared when it is in the root, has no `when`, asks a `server`
    /// source, and no argument of it reads something that can change on
    /// the person's device ([`Self::reads_device`]). Any other read is
    /// asked by the person's device when the record starts. Nothing is
    /// refused for it.
    fn prepared(&self, component: usize, read: &out::ReadDecl, walk: &mut Prepared) -> bool {
        let root = component == self.root;
        let server = self.externs.get(read.source.0).is_some_and(|info| info.place == Side::Server);
        // A count is no read row, so nothing of it is made ahead of time.
        !read.count
            && root
            && read.when.is_none()
            && server
            && !self.meter.each(read.arguments.iter()).any(|argument| self.settled(component, &argument.value, walk))
    }

    /// Whether `expr`, in `component`, reads something that can change on
    /// the person's device: a state (the router too, read by `top` and
    /// `depth`), a mutation (its value, `pending`, `failed`, `failure`), a
    /// resource that asks a source (its value,
    /// `pending`, `failed`, `failure`, `current`), a value a `client` host
    /// hands in, `here`, `since`, or a
    /// derive or a function whose body reads any of these, however far
    /// down. Literals, constants, enum values, a value a `server` host
    /// hands in, a count and what is worked out from
    /// these read nothing that can. A derive, fact or function body is read
    /// as settled ([`Self::settled`]), never walked from here; one node
    /// costs a unit. What is not known
    /// (a refused value, the work run out) counts as reading the device.
    fn reads_device(&self, component: usize, expr: &out::Expr, walk: &mut Prepared) -> bool {
        if !self.meter.charge(1) {
            return true;
        }
        match &expr.kind {
            out::ExprKind::Number(_) | out::ExprKind::Boolean(_) | out::ExprKind::Text(_) | out::ExprKind::None | out::ExprKind::Duration(_) => false,
            out::ExprKind::Refused => true,
            out::ExprKind::Template(parts) => {
                let values = self.meter.each(parts.iter()).filter_map(|part| match part {
                    out::Part::Text(_) => None,
                    out::Part::Value(value) => Some(value),
                });
                self.any_reads_device(component, values, walk)
            }
            out::ExprKind::List(items) => self.any_reads_device(component, self.meter.each(items.iter()), walk),
            out::ExprKind::Read(read) => match read {
                out::Read::Value { .. } => false,
                // What a function is handed is walked where it is called.
                out::Read::Parameter(_) => false,
                out::Read::Matched(id) => self.walked_matched(*id, walk),
                out::Read::Resource(resource) => self.resources.get(resource.0).is_none_or(|info| info.side != Side::Server),
                out::Read::Derive(index) => Self::walked(Walked::Derive(*index), walk),
                out::Read::Fact(fact) => Self::walked(Walked::Fact(fact.0), walk),
                // A count is the server's.
                out::Read::Asked(index) if self.is_count_read(component, *index) => false,
                out::Read::Prop(_) | out::Read::State(_) | out::Read::AppOpen | out::Read::Mutation(_) | out::Read::Asked(_) | out::Read::Let(_) => true,
            },
            out::ExprKind::Field { of, .. }
            | out::ExprKind::Unwrap(of)
            | out::ExprKind::Not(of)
            | out::ExprKind::Negative(of)
            | out::ExprKind::IsVariant { value: of, .. }
            | out::ExprKind::As(of)
            | out::ExprKind::Given { value: of, .. } => {
                self.reads_device(component, of, walk)
            }
            out::ExprKind::Index { of, index } => self.any_reads_device(component, [of.as_ref(), index.as_ref()], walk),
            out::ExprKind::Binary { left, right, .. } => self.any_reads_device(component, [left.as_ref(), right.as_ref()], walk),
            out::ExprKind::If { condition, then, otherwise } => {
                self.any_reads_device(component, [condition.as_ref(), then.as_ref(), otherwise.as_ref()], walk)
            }
            out::ExprKind::Match { value, cases } => {
                let values = std::iter::once(value.as_ref()).chain(self.meter.each(cases.iter()).map(|case| &case.value));
                self.any_reads_device(component, values, walk)
            }
            out::ExprKind::Call(call) => match call {
                out::Call::Shape { spread, fields, .. } => self.any_reads_device(
                    component,
                    spread.as_deref().into_iter().chain(self.meter.each(fields.iter()).filter_map(out::ShapeField::explicit)),
                    walk,
                ),
                out::Call::TaggedVariant { arguments, .. } => self.any_reads_device(component, self.meter.each(arguments.iter()), walk),
                out::Call::Valid { of, .. }
                | out::Call::Problem { of, .. }
                | out::Call::BuiltinLength(of)
                | out::Call::BuiltinAbs(of)
                | out::Call::BuiltinParseInt(of)
                | out::Call::BuiltinParseNumber(of)
                | out::Call::BuiltinRound { value: of, .. }
                | out::Call::BuiltinSum { list: of, .. }
                | out::Call::BuiltinSortBy { list: of, .. } => self.reads_device(component, of, walk),
                out::Call::BuiltinParseDigits { text, width } => {
                    self.reads_device(component, text, walk) || self.reads_device(component, width, walk)
                }
                out::Call::BuiltinMap { list, body, .. }
                | out::Call::BuiltinFilter { list, body, .. }
                | out::Call::BuiltinFind { list, body, .. }
                | out::Call::BuiltinAny { list, body, .. }
                | out::Call::BuiltinAll { list, body, .. }
                | out::Call::BuiltinCount { list, body, .. } => {
                    self.reads_device(component, list, walk) || self.reads_device(component, body, walk)
                }
                out::Call::BuiltinContains { list, value }
                | out::Call::BuiltinRemove { list, value }
                | out::Call::BuiltinAppend { list, value }
                | out::Call::BuiltinToggle { list, value } => {
                    self.reads_device(component, list, walk) || self.reads_device(component, value, walk)
                }
                out::Call::Function { function, arguments } => {
                    let body = Self::walked(Walked::Function(function.0), walk);
                    body || self.any_reads_device(component, self.meter.each(arguments.iter()).map(|argument| &argument.value), walk)
                }
                out::Call::Pending(_)
                | out::Call::Failed(_)
                | out::Call::Failure(_)
                | out::Call::ReadPending(_)
                | out::Call::ReadFailed(_)
                | out::Call::ReadFailure(_)
                | out::Call::Current(_)
                | out::Call::Since(_)
                | out::Call::Env(_) => true,
                out::Call::HasSlot(_) => false,
                out::Call::Router(out::RouterCall::Path { values, .. }) => self.any_reads_device(component, self.meter.each(values.iter()), walk),
                // `top` and `depth` read the router, a state of the root.
                out::Call::Router(_) => true,
            },
        }
    }

    /// Whether any of `exprs` reads the device, as [`Self::reads_device`].
    fn any_reads_device<'e>(&self, component: usize, exprs: impl IntoIterator<Item = &'e out::Expr>, walk: &mut Prepared) -> bool {
        exprs.into_iter().any(|expr| self.reads_device(component, expr, walk)) // unmetered: each charges in `reads_device`
    }

    /// Whether `expr` reads the device, with everything it reads through
    /// settled first. A derive, fact or function body that a value reads
    /// and that is not settled yet waits in a list kept here, and each is
    /// settled in turn, so a chain of them however long never deepens the
    /// call stack. A value is walked at most twice, once to find what it
    /// reads and once when all of that is settled, so the work is linear
    /// in what is read. One being settled reads the device to anything
    /// that reads it meanwhile: the checker refuses that loop elsewhere.
    fn settled(&self, component: usize, expr: &out::Expr, walk: &mut Prepared) -> bool {
        self.settled_by(component, expr, walk, Self::reads_device)
    }

    /// What `expr` reads, as `look` finds it in one value, with everything
    /// it reads through settled first, as [`Self::settled`] says. `look`
    /// reads a derive, fact or function body it meets with
    /// [`Self::walked`].
    fn settled_by<V: Settles>(
        &self,
        component: usize,
        expr: &out::Expr,
        walk: &mut Prepared<V>,
        look: fn(&Self, usize, &out::Expr, &mut Prepared<V>) -> V,
    ) -> V {
        // What is left to settle, the last first; `None` is `expr` itself.
        let mut left: Vec<Option<Walked>> = vec![None];
        let mut answer = V::BODILESS;
        while let Some(&top) = left.last() { // unmetered: a turn walks a value, which charges for each node, or drops one a charged walk asked for
            if top.is_some_and(|walked| walk.known.contains_key(&walked)) {
                left.pop();
                continue;
            }
            walk.wanted.clear();
            let reads = match top {
                None => look(self, component, expr, walk),
                Some(walked) => self.walk_bodies(component, walked, walk, look),
            };
            if !reads.found() && !walk.wanted.is_empty() {
                // It reads nothing of the device so far, and some of what
                // it reads is not settled: those first, then it again.
                if let Some(walked) = top {
                    walk.settling.insert(walked);
                }
                left.extend(walk.wanted.drain(..).map(Some)); // unmetered: one for each read a charged walk met
                continue;
            }
            left.pop();
            match top {
                // Once known it is read as known, whatever it was meanwhile.
                Some(walked) => {
                    walk.known.insert(walked, reads);
                }
                None => answer = reads,
            }
        }
        answer
    }

    /// The value of a derive of `component`, of a fact or of a function
    /// with a body: none when it has none or it was refused.
    fn walked_body(&self, component: usize, walked: Walked) -> Option<&out::Expr> {
        match walked {
            Walked::Derive(index) => self.components.get(component).and_then(|info| info.derive_values.get(index)).and_then(Option::as_ref),
            Walked::Fact(index) => self.facts.get(index).and_then(|info| info.value.as_ref()),
            Walked::Function(index) => self.functions.get(index).and_then(|info| info.body.as_ref()),
            Walked::Matched(id) => self.matched_subject(id),
            // A read has many values: [`Self::walk_bodies`] walks each.
            Walked::Read(_) => None,
        }
    }

    /// What a read of the case name `id` has every property of, as
    /// [`out::matched_subject`] says: each analysis walks it from the read
    /// as it walks any value, and reads nothing more from a name whose
    /// `match` is in the value it walks.
    pub(super) fn matched_subject(&self, id: usize) -> Option<&out::Expr> {
        out::matched_subject(&self.matched, id)
    }

    /// What a read of the case name `id` has every property of, read as
    /// settled in a walk ([`Self::walked`]). For a `match` in the value
    /// walked, what the walk of that `match` lent its names
    /// ([`Self::lend_matched`]), and nothing in a walk that lends none,
    /// which walks what it matched where the `match` is.
    fn walked_matched<V: Settles>(&self, id: usize, walk: &mut Prepared<V>) -> V {
        match self.matched_subject(id) {
            Some(_) => Self::walked(Walked::Matched(id), walk),
            None => walk.known.get(&Walked::Matched(id)).cloned().unwrap_or(V::NOTHING),
        }
    }

    /// Allocates a new `Read::Matched(id)` slot along with its optional
    /// hoisted subject expression and optional tagged-enum extraction metadata.
    pub(super) fn alloc_matched(
        &mut self,
        subject: Option<out::Expr>,
        extract: Option<out::MatchedExtract>,
    ) -> usize {
        let id = self.matched.len();
        self.matched.push(subject);
        if self.matched_extract.len() < id {
            self.meter.charge(id.saturating_sub(self.matched_extract.len()));
            self.matched_extract.resize(id, None);
        }
        self.matched_extract.push(extract);
        id
    }

    /// Allocates a fresh shared `subject_group` id for hoisting a single
    /// view `match` / `if case` subject across multiple payload binders.
    pub(super) fn alloc_matched_group(&mut self) -> usize {
        let group = self.next_matched_group;
        self.next_matched_group = self.next_matched_group.saturating_add(1);
        group
    }

    /// Lends `matched`, what a walk found in the value a `match` written
    /// in a value matched, to the name each of its `cases` gives: a read
    /// of that name in the case reads it ([`Self::walked_matched`]). Lent
    /// again each time the `match` is walked, so the value it lends is the
    /// one found last.
    fn lend_matched<V: Settles>(&self, cases: &[out::Case], matched: &V, walk: &mut Prepared<V>) {
        for case in self.meter.each(cases.iter()) {
            if let Some(id) = case.declares {
                walk.known.insert(Walked::Matched(id), matched.clone());
            }
            for &(id, _) in self.meter.each(&case.bindings) {
                walk.known.insert(Walked::Matched(id), matched.clone());
            }
        }
    }

    /// Whether a `match` written in a value with `cases` reads the value
    /// it matched beyond where its case names are read: a `case some(v)`
    /// that never reads `v` reads whether the value is there. `case none`
    /// alone does not: which case runs is read where the name of the other
    /// is, as `match x { case some(x) => since(x), case none => 0s }`
    /// reads `x` only in `since`.
    fn chooses_by_value(&self, cases: &[out::Case]) -> bool {
        self.meter.each(cases.iter()).any(|case| match &case.pattern {
            out::Pattern::None | out::Pattern::NotGiven => false,
            out::Pattern::Else => case.declares.is_none_or(|id| !self.reads_case_name(&case.value, id)),
            out::Pattern::Enum { .. }
            | out::Pattern::TaggedVariant { .. }
            | out::Pattern::Text(_)
            | out::Pattern::Number(_) => true,
        })
    }

    /// Whether `value` reads the case name `id` anywhere in it, `since`
    /// included. One node costs a unit; with the work run out it is taken
    /// to read it.
    fn reads_case_name(&self, value: &out::Expr, id: usize) -> bool {
        let mut left = vec![value];
        while let Some(expr) = left.pop() { // unmetered: each turn charges a unit
            if !self.meter.charge(1) {
                return true;
            }
            if matches!(&expr.kind, out::ExprKind::Read(out::Read::Matched(read)) if *read == id) {
                return true;
            }
            expr.each_part(&mut |part| left.push(part));
        }
        false
    }

    /// What `walked` itself reads, as `look` finds it: its body, or for a
    /// resource that asks a source each of its arguments and its `when`,
    /// the first that finds something.
    fn walk_bodies<V: Settles>(
        &self,
        component: usize,
        walked: Walked,
        walk: &mut Prepared<V>,
        look: fn(&Self, usize, &out::Expr, &mut Prepared<V>) -> V,
    ) -> V {
        if let Walked::Read(index) = walked {
            let Some(read) = self.components.get(component).and_then(|info| info.reads.get(index)) else { return V::BODILESS };
            let mut reads = V::NOTHING;
            for body in self.meter.each(read.arguments.iter().map(|argument| &argument.value).chain(read.when.iter())) {
                reads = look(self, component, body, walk);
                if reads.found() {
                    break;
                }
            }
            return reads;
        }
        match self.walked_body(component, walked) {
            Some(body) => look(self, component, body, walk),
            None => V::BODILESS,
        }
    }

    /// What `walked` reads, when that is settled. When it is not, it is
    /// noted as one to settle next ([`Self::settled_by`]) and reads
    /// nothing for now: the value that read it is walked again. One being
    /// settled reads [`Settles::LOOPING`].
    fn walked<V: Settles>(walked: Walked, walk: &mut Prepared<V>) -> V {
        match walk.known.get(&walked) {
            Some(known) => known.clone(),
            None if walk.settling.contains(&walked) => V::LOOPING,
            None => {
                walk.wanted.push(walked);
                V::NOTHING
            }
        }
    }

    /// As [`Self::walked`], lending what is known of `walked` instead of
    /// copying it: none while it is not settled, with it noted as one to
    /// settle next unless it is being settled.
    fn walked_known<V: Settles>(walked: Walked, walk: &mut Prepared<V>) -> Option<&V> {
        if walk.known.contains_key(&walked) {
            return walk.known.get(&walked);
        }
        if !walk.settling.contains(&walked) {
            walk.wanted.push(walked);
        }
        None
    }

    /// The first thing only the person's device knows that `expr`, in
    /// `component`, reads: a `resource client` or a read of a `source
    /// client`, read itself or
    /// through a derive, a fact or a function's body however far down. The
    /// server is never told these. This is the one place that says what
    /// counts: an action's home, a task's mark (`task.here`,
    /// `task.device_timer`) and what an `event server` runs
    /// (`event.reads_device`) all ask it. Everything a
    /// derive, fact or function body reads is settled once for each walk,
    /// so a walk is kept for one component and handed to each value of
    /// it. What is not known (a refused value, the work run out) reads
    /// none: a refused value is refused already.
    pub(super) fn reads_phone_fact(&self, component: usize, expr: &out::Expr, walk: &mut Prepared<Option<PhoneRead>>) -> Option<PhoneRead> {
        self.settled_by(component, expr, walk, Self::phone_read)
    }

    /// Whether `expr`, in `component`, reads something other than state:
    /// a resource, `here`, a count or a fact, read itself or through a derive, a fact or a function's
    /// body however far down. `since` reads what it is handed. A state, a
    /// mutation, what a resource asked holds, `pending`, `failed` and
    /// `current`, a parameter, a prop and a `let` are state. This is the
    /// one place that says which root tasks can start an Experience: a
    /// task whose `when` reads something other than state is judged with
    /// no Experience open (`tasks` in `check::flow`).
    pub(super) fn reads_outside(&self, component: usize, expr: &out::Expr, walk: &mut Prepared<Outside>) -> bool {
        self.settled_by(component, expr, walk, Self::outside_read::<Outside>).0
    }

    /// Whether `expr`, in `component`, reads a fact as it is: what
    /// [`Self::reads_outside`] finds, with what `since` is handed left
    /// out, however far down. `since` of anything is a clock part, so
    /// `since(seen_at) < 2h` reads no fact this way. A `match` reads what
    /// it matched where its case names are read, so the derive `away`,
    /// `match last_seen { case some(last_seen) => since(last_seen), case
    /// none => 0s }`, reads none either; a
    /// `case some(t)` that never reads `t` reads whether the value is there,
    /// a read of it as it is. The one place that says
    /// which parts of a task's `when` its waiting condition replaces
    /// (`waiting_condition` in `check::flow`).
    pub(super) fn reads_bare_fact(&self, component: usize, expr: &out::Expr, walk: &mut Prepared<Bare>) -> bool {
        self.settled_by(component, expr, walk, Self::outside_read::<Bare>).0
    }

    /// One value's walk for [`Self::reads_outside`] and
    /// [`Self::reads_bare_fact`]: a derive, fact or function body is read
    /// as settled ([`Self::walked`]). One node costs a unit.
    fn outside_read<V: Reading>(&self, component: usize, expr: &out::Expr, walk: &mut Prepared<V>) -> V {
        if !self.meter.charge(1) {
            return V::of(false);
        }
        let any = |checker: &Self, exprs: &mut dyn Iterator<Item = &out::Expr>, walk: &mut Prepared<V>| {
            for expr in exprs { // unmetered: each charges in `outside_read`
                if checker.outside_read(component, expr, walk).found() {
                    return V::of(true);
                }
            }
            V::of(false)
        };
        match &expr.kind {
            out::ExprKind::Number(_)
            | out::ExprKind::Boolean(_)
            | out::ExprKind::Text(_)
            | out::ExprKind::None
            | out::ExprKind::Duration(_)
            | out::ExprKind::Refused => V::of(false),
            out::ExprKind::Template(parts) => {
                let mut values = self.meter.each(parts.iter()).filter_map(|part| match part {
                    out::Part::Text(_) => None,
                    out::Part::Value(value) => Some(value),
                });
                any(self, &mut values, walk)
            }
            out::ExprKind::List(items) => any(self, &mut self.meter.each(items.iter()), walk),
            out::ExprKind::Read(read) => match read {
                out::Read::Resource(_) | out::Read::AppOpen => V::of(true),
                // A count is a fact the host hands in.
                out::Read::Asked(index) if self.is_count_read(component, *index) => V::of(true),
                out::Read::Derive(index) => Self::walked(Walked::Derive(*index), walk),
                out::Read::Fact(fact) => Self::walked(Walked::Fact(fact.0), walk),
                out::Read::Value { .. }
                | out::Read::Parameter(_)
                | out::Read::Prop(_)
                | out::Read::State(_)
                | out::Read::Mutation(_)
                | out::Read::Asked(_)
                | out::Read::Let(_) => V::of(false),
                out::Read::Matched(id) => self.walked_matched(*id, walk),
            },
            out::ExprKind::Field { of, .. } | out::ExprKind::Unwrap(of) | out::ExprKind::Not(of) | out::ExprKind::Negative(of) | out::ExprKind::IsVariant { value: of, .. } | out::ExprKind::As(of) => {
                self.outside_read(component, of, walk)
            }
            out::ExprKind::Index { of: first, index: second } | out::ExprKind::Binary { left: first, right: second, .. } => {
                V::of(self.outside_read(component, first, walk).found() || self.outside_read(component, second, walk).found())
            }
            out::ExprKind::If { condition, then, otherwise } => V::of(
                self.outside_read(component, condition, walk).found()
                    || self.outside_read(component, then, walk).found()
                    || self.outside_read(component, otherwise, walk).found(),
            ),
            // What it matched is read where its case names are read, so
            // `since(t)` in `case some(t)` is a clock part as `since` of
            // the value is; a case that chooses by the value itself reads
            // it as it is.
            out::ExprKind::Match { value, cases } => {
                let matched = self.outside_read(component, value, walk);
                if matched.found() && self.chooses_by_value(cases) {
                    return matched;
                }
                self.lend_matched(cases, &matched, walk);
                any(self, &mut self.meter.each(cases.iter()).map(|case| &case.value), walk)
            }
            out::ExprKind::Call(call) => match call {
                out::Call::Shape { spread, fields, .. } => {
                    let mut exprs = spread.as_deref().into_iter().chain(self.meter.each(fields.iter()).filter_map(out::ShapeField::explicit));
                    any(self, &mut exprs, walk)
                }
                out::Call::TaggedVariant { arguments, .. } => any(self, &mut self.meter.each(arguments.iter()), walk),
                out::Call::Function { function, arguments } => {
                    let body = Self::walked(Walked::Function(function.0), walk);
                    if body.found() {
                        return body;
                    }
                    any(self, &mut self.meter.each(arguments.iter()).map(|argument| &argument.value), walk)
                }
                out::Call::Since(of) if V::SINCE => self.outside_read(component, of, walk),
                out::Call::Since(_) => V::of(false),
                out::Call::Valid { of, .. }
                | out::Call::Problem { of, .. }
                | out::Call::BuiltinLength(of)
                | out::Call::BuiltinAbs(of)
                | out::Call::BuiltinParseInt(of)
                | out::Call::BuiltinParseNumber(of)
                | out::Call::BuiltinRound { value: of, .. }
                | out::Call::BuiltinSum { list: of, .. }
                | out::Call::BuiltinSortBy { list: of, .. } => self.outside_read(component, of, walk),
                out::Call::BuiltinParseDigits { text, width } => {
                    let first = self.outside_read(component, text, walk);
                    if first.found() { first } else { self.outside_read(component, width, walk) }
                }
                out::Call::BuiltinMap { list, body, .. }
                | out::Call::BuiltinFilter { list, body, .. }
                | out::Call::BuiltinFind { list, body, .. }
                | out::Call::BuiltinAny { list, body, .. }
                | out::Call::BuiltinAll { list, body, .. }
                | out::Call::BuiltinCount { list, body, .. } => {
                    let first = self.outside_read(component, list, walk);
                    if first.found() { first } else { self.outside_read(component, body, walk) }
                }
                out::Call::BuiltinContains { list, value }
                | out::Call::BuiltinRemove { list, value }
                | out::Call::BuiltinAppend { list, value }
                | out::Call::BuiltinToggle { list, value } => {
                    let first = self.outside_read(component, list, walk);
                    if first.found() { first } else { self.outside_read(component, value, walk) }
                }
                out::Call::Pending(_)
                | out::Call::Failed(_)
                | out::Call::Failure(_)
                | out::Call::ReadPending(_)
                | out::Call::ReadFailed(_)
                | out::Call::ReadFailure(_)
                | out::Call::Current(_)
                | out::Call::Env(_)
                | out::Call::HasSlot(_) => V::of(false),
                // A router is a value handed on: what a call on one reads
                // is what its router, its location and a path's values
                // read.
                out::Call::Router(_) => {
                    let mut found = false;
                    expr.each_part(&mut |part| {
                        if !found {
                            found = self.outside_read(component, part, walk).found();
                        }
                    });
                    V::of(found)
                }
            },
            out::ExprKind::Given { value, .. } => self.outside_read(component, value, walk),
        }
    }

    /// Whether `expr`, in `component`, changes a router with `push`,
    /// `replace`, `go` or `open` anywhere in it, or in the body of a function it
    /// calls however far down, which is written in its place: what the
    /// plan counts as presenting, wherever in an action it stands. A
    /// derive's or a fact's body is not written in its place.
    pub(super) fn grows_router(&self, component: usize, expr: &out::Expr, walk: &mut Prepared<Grows>) -> bool {
        self.settled_by(component, expr, walk, Self::grow_read).0
    }

    /// One value's walk for [`Self::grows_router`]: a function's body is
    /// read as settled ([`Self::walked`]). One node costs a unit.
    fn grow_read(&self, component: usize, expr: &out::Expr, walk: &mut Prepared<Grows>) -> Grows {
        if !self.meter.charge(1) {
            return Grows(false);
        }
        let here = match &expr.kind {
            out::ExprKind::Call(out::Call::Router(out::RouterCall::Change { change, .. })) => change.op().grows(),
            out::ExprKind::Call(out::Call::Function { function, .. }) => Self::walked(Walked::Function(function.0), walk).0,
            out::ExprKind::Read(read) => match read {
                out::Read::Matched(id) => self.walked_matched(*id, walk).0,
                out::Read::Prop(_)
                | out::Read::State(_)
                | out::Read::Derive(_)
                | out::Read::Parameter(_)
                | out::Read::Fact(_)
                | out::Read::Resource(_)
                | out::Read::Value { .. }
                | out::Read::AppOpen
                | out::Read::Mutation(_)
                | out::Read::Asked(_)
                | out::Read::Let(_) => false,
            },
            _ => false,
        };
        if here {
            return Grows(true);
        }
        let mut found = false;
        expr.each_part(&mut |part| {
            if !found {
                found = self.grow_read(component, part, walk).0;
            }
        });
        Grows(found)
    }

    /// The name of what only the person's device knows, as it is declared.
    pub(super) fn phone_fact_name(&self, fact: PhoneFact) -> &str {
        match fact {
            PhoneFact::Resource(index) => self.resources.get(index).map_or("", |info| info.syntax.name.text.as_str()),
            PhoneFact::Read(component, index) => {
                self.components.get(component).and_then(|info| info.read_syntax.get(index)).map_or("", |asked| asked.name.text.as_str())
            }
        }
    }

    /// Where what only the person's device knows is declared, named, as a
    /// refusal's note: in the program or in a library Nuxie ships.
    pub(super) fn phone_fact_declared(&self, fact: PhoneFact) -> Option<Seen> {
        let (file, name) = match fact {
            PhoneFact::Resource(index) => self.resources.get(index).map(|info| (info.file, &info.syntax.name))?,
            PhoneFact::Read(component, index) => self.components.get(component).and_then(|info| Some((info.file, &info.read_syntax.get(index)?.name)))?,
        };
        Some(Seen { file, at: name.span, note: format!("`{}` is known only to the person's device", name.text) })
    }

    /// One value's walk for [`Self::reads_phone_fact`]: a derive, fact or
    /// function body is read as settled ([`Self::walked`]), never walked
    /// from here. One node costs a unit.
    fn phone_read(&self, component: usize, expr: &out::Expr, walk: &mut Prepared<Option<PhoneRead>>) -> Option<PhoneRead> {
        if !self.meter.charge(1) {
            return None;
        }
        let at = expr.span;
        let through = |found: Option<PhoneRead>| found.map(|found| PhoneRead { at, ..found });
        match &expr.kind {
            out::ExprKind::Number(_)
            | out::ExprKind::Boolean(_)
            | out::ExprKind::Text(_)
            | out::ExprKind::None
            | out::ExprKind::Duration(_)
            | out::ExprKind::Refused => None,
            out::ExprKind::Template(parts) => {
                let values = self.meter.each(parts.iter()).filter_map(|part| match part {
                    out::Part::Text(_) => None,
                    out::Part::Value(value) => Some(value),
                });
                self.first_phone_read(component, values, walk)
            }
            out::ExprKind::List(items) => self.first_phone_read(component, self.meter.each(items.iter()), walk),
            out::ExprKind::Read(read) => match read {
                out::Read::Resource(resource) => self
                    .resources
                    .get(resource.0)
                    .filter(|info| info.side == Side::Client && !self.is_app_resource(resource.0))
                    .map(|_| PhoneRead { fact: PhoneFact::Resource(resource.0), at }),
                out::Read::Derive(index) => through(Self::walked(Walked::Derive(*index), walk)),
                out::Read::Fact(fact) => through(Self::walked(Walked::Fact(fact.0), walk)),
                // A read of a `source client` is asked by her device, and
                // a server holding the Experience is never told it: it
                // keeps the last value that landed before the handover.
                out::Read::Asked(index) => self
                    .components
                    .get(component)
                    .and_then(|info| *info.read_sources.get(*index)?)
                    .and_then(|source| self.externs.get(source))
                    .filter(|source| source.place == Side::Client)
                    .map(|_| PhoneRead { fact: PhoneFact::Read(component, *index), at }),
                out::Read::Value { .. }
                | out::Read::Parameter(_)
                | out::Read::Prop(_)
                | out::Read::State(_)
                | out::Read::AppOpen
                | out::Read::Mutation(_)
                | out::Read::Let(_) => None,
                out::Read::Matched(id) => through(self.walked_matched(*id, walk)),
            },
            // A field, an entry or the value of what is read is where it
            // is read: `pro.owned`, not `pro`.
            out::ExprKind::Field { of, .. } | out::ExprKind::Unwrap(of) => through(self.phone_read(component, of, walk)),
            out::ExprKind::Index { of, index } => {
                through(self.phone_read(component, of, walk)).or_else(|| self.phone_read(component, index, walk))
            }
            out::ExprKind::Not(of) | out::ExprKind::Negative(of) | out::ExprKind::IsVariant { value: of, .. } | out::ExprKind::As(of) | out::ExprKind::Given { value: of, .. } => {
                self.phone_read(component, of, walk)
            }
            out::ExprKind::Binary { left, right, .. } => self.first_phone_read(component, [left.as_ref(), right.as_ref()], walk),
            out::ExprKind::If { condition, then, otherwise } => {
                self.first_phone_read(component, [condition.as_ref(), then.as_ref(), otherwise.as_ref()], walk)
            }
            out::ExprKind::Match { value, cases } => {
                let values = std::iter::once(value.as_ref()).chain(self.meter.each(cases.iter()).map(|case| &case.value));
                self.first_phone_read(component, values, walk)
            }
            out::ExprKind::Call(call) => match call {
                out::Call::Shape { spread, fields, .. } => self.first_phone_read(
                    component,
                    spread.as_deref().into_iter().chain(self.meter.each(fields.iter()).filter_map(out::ShapeField::explicit)),
                    walk,
                ),
                out::Call::TaggedVariant { arguments, .. } => self.first_phone_read(component, self.meter.each(arguments.iter()), walk),
                out::Call::Function { function, arguments } => {
                    let body = through(Self::walked(Walked::Function(function.0), walk));
                    body.or_else(|| self.first_phone_read(component, self.meter.each(arguments.iter()).map(|argument| &argument.value), walk))
                }
                out::Call::Since(of)
                | out::Call::Valid { of, .. }
                | out::Call::Problem { of, .. }
                | out::Call::BuiltinLength(of)
                | out::Call::BuiltinAbs(of)
                | out::Call::BuiltinParseInt(of)
                | out::Call::BuiltinParseNumber(of)
                | out::Call::BuiltinRound { value: of, .. }
                | out::Call::BuiltinSum { list: of, .. }
                | out::Call::BuiltinSortBy { list: of, .. } => self.phone_read(component, of, walk),
                out::Call::BuiltinParseDigits { text, width } => {
                    self.phone_read(component, text, walk).or_else(|| self.phone_read(component, width, walk))
                }
                out::Call::BuiltinMap { list, body, .. }
                | out::Call::BuiltinFilter { list, body, .. }
                | out::Call::BuiltinFind { list, body, .. }
                | out::Call::BuiltinAny { list, body, .. }
                | out::Call::BuiltinAll { list, body, .. }
                | out::Call::BuiltinCount { list, body, .. } => {
                    self.phone_read(component, list, walk).or_else(|| self.phone_read(component, body, walk))
                }
                out::Call::BuiltinContains { list, value }
                | out::Call::BuiltinRemove { list, value }
                | out::Call::BuiltinAppend { list, value }
                | out::Call::BuiltinToggle { list, value } => {
                    self.phone_read(component, list, walk).or_else(|| self.phone_read(component, value, walk))
                }
                out::Call::Pending(_)
                | out::Call::Failed(_)
                | out::Call::Failure(_)
                | out::Call::ReadPending(_)
                | out::Call::ReadFailed(_)
                | out::Call::ReadFailure(_)
                | out::Call::Current(_)
                | out::Call::Env(_)
                | out::Call::HasSlot(_) => None,
                // A router is a value handed on: what a call on one reads
                // is what its router, its location and a path's values
                // read, each part the one function that knows them names.
                out::Call::Router(_) => {
                    let mut found = None;
                    expr.each_part(&mut |part| {
                        if found.is_none() {
                            found = self.phone_read(component, part, walk);
                        }
                    });
                    found
                }
            },
        }
    }

    /// The first of `exprs` that reads what only the device knows, as
    /// [`Self::phone_read`].
    fn first_phone_read<'e>(
        &self,
        component: usize,
        exprs: impl IntoIterator<Item = &'e out::Expr>,
        walk: &mut Prepared<Option<PhoneRead>>,
    ) -> Option<PhoneRead> {
        exprs.into_iter().find_map(|expr| self.phone_read(component, expr, walk)) // unmetered: each charges in `phone_read`
    }

    /// The first state of the root that may not be saved
    /// ([`Self::unsaveable`]) which `expr`, a value of the root whose reads
    /// are saved, reads: itself, through a derive, through a fact or a
    /// function's body, or through a resource that asks a source, whose
    /// value and whose `pending`, `failed`, `failure` and `current` read
    /// what its arguments and its `when` read. `since` reads what it is
    /// handed. The router's own state is not saved with what a condition
    /// reads, so reading it here reads nothing. This is the walk of
    /// `slots_read` (`primer-plan`, `builder.rs`) said over the checked tree:
    /// a slot, a derive, a since of a derive and a read's value or status,
    /// each closed over; a function's body is written in its place in the
    /// plan, so its reads are the call's.
    pub(super) fn reads_unsaved(&self, component: usize, expr: &out::Expr, walk: &mut Prepared<Option<UnsavedRead>>) -> Option<UnsavedRead> {
        self.settled_by(component, expr, walk, Self::unsaved_read)
    }

    /// One value's walk for [`Self::reads_unsaved`]: a derive, fact,
    /// function body or read is read as settled ([`Self::walked`]). One
    /// node costs a unit.
    fn unsaved_read(&self, component: usize, expr: &out::Expr, walk: &mut Prepared<Option<UnsavedRead>>) -> Option<UnsavedRead> {
        if !self.meter.charge(1) {
            return None;
        }
        let at = expr.span;
        let through = |found: Option<UnsavedRead>| found.map(|found| UnsavedRead { at, ..found });
        match &expr.kind {
            out::ExprKind::Read(read) => match read {
                out::Read::State(state) => {
                    let ty = self.components.get(component).and_then(|info| info.state_types.get(*state)).and_then(Option::as_ref)?;
                    let kept = component == self.root && !self.is_router_state(component, *state) && self.unsaveable(ty).is_some();
                    kept.then_some(UnsavedRead { state: *state, at, field: None })
                }
                out::Read::Derive(index) => through(Self::walked(Walked::Derive(*index), walk)),
                out::Read::Fact(fact) => through(Self::walked(Walked::Fact(fact.0), walk)),
                out::Read::Asked(index) => through(Self::walked(Walked::Read(*index), walk)),
                out::Read::Matched(id) => through(self.walked_matched(*id, walk)),
                out::Read::Prop(_) | out::Read::Parameter(_) | out::Read::Value { .. } | out::Read::AppOpen | out::Read::Mutation(_) | out::Read::Let(_) => None,
                out::Read::Resource(_) => None,
            },
            // A field of the state's shape read straight from it is noted,
            // so the refusal can say which field it needs.
            out::ExprKind::Field { of, field, .. } => {
                let found = through(self.unsaved_read(component, of, walk))?;
                match (&of.kind, field) {
                    (out::ExprKind::Read(out::Read::State(_)), out::Field::Shape { index, .. }) if found.field.is_none() => {
                        Some(UnsavedRead { field: Some(*index), ..found })
                    }
                    _ => Some(found),
                }
            }
            out::ExprKind::Call(out::Call::Function { function, arguments }) => {
                let body = through(Self::walked(Walked::Function(function.0), walk));
                body.or_else(|| self.meter.each(arguments.iter()).find_map(|argument| self.unsaved_read(component, &argument.value, walk)))
            }
            out::ExprKind::Call(
                out::Call::ReadPending(index) | out::Call::ReadFailed(index) | out::Call::ReadFailure(index) | out::Call::Current(index),
            ) => through(Self::walked(Walked::Read(*index), walk)),
            _ => {
                let mut found = None;
                expr.each_part(&mut |part| {
                    if found.is_none() {
                        found = self.unsaved_read(component, part, walk);
                    }
                });
                found
            }
        }
    }

    /// The first read of ephemeral `e.presented` reachable from `expr` through
    /// derives, facts, functions, resources, or `match` case bindings.
    pub(super) fn reads_presented(&self, component: usize, expr: &out::Expr, walk: &mut Prepared<Option<PresentedRead>>) -> Option<PresentedRead> {
        self.settled_by(component, expr, walk, Self::presented_read)
    }

    fn presented_read(&self, component: usize, expr: &out::Expr, walk: &mut Prepared<Option<PresentedRead>>) -> Option<PresentedRead> {
        if !self.meter.charge(1) {
            return None;
        }
        let at = expr.span;
        let through = |found: Option<PresentedRead>| found.map(|_| PresentedRead { at });
        match &expr.kind {
            out::ExprKind::Field {
                field: out::Field::Entry(out::EntryField::Presented),
                ..
            } => Some(PresentedRead { at }),
            out::ExprKind::Read(read) => match read {
                out::Read::Derive(index) => through(Self::walked(Walked::Derive(*index), walk)),
                out::Read::Fact(fact) => through(Self::walked(Walked::Fact(fact.0), walk)),
                out::Read::Asked(index) => through(Self::walked(Walked::Read(*index), walk)),
                out::Read::Matched(id) => through(self.walked_matched(*id, walk)),
                out::Read::State(_)
                | out::Read::Prop(_)
                | out::Read::Parameter(_)
                | out::Read::Value { .. }
                | out::Read::AppOpen
                | out::Read::Mutation(_)
                | out::Read::Let(_)
                | out::Read::Resource(_) => None,
            },
            out::ExprKind::Call(out::Call::Function { function, arguments }) => {
                let body = through(Self::walked(Walked::Function(function.0), walk));
                body.or_else(|| self.meter.each(arguments.iter()).find_map(|argument| self.presented_read(component, &argument.value, walk)))
            }
            out::ExprKind::Call(
                out::Call::ReadPending(index) | out::Call::ReadFailed(index) | out::Call::ReadFailure(index) | out::Call::Current(index),
            ) => through(Self::walked(Walked::Read(*index), walk)),
            _ => {
                let mut found = None;
                expr.each_part(&mut |part| {
                    if found.is_none() {
                        found = self.presented_read(component, part, walk);
                    }
                });
                found
            }
        }
    }

    /// What resource `index` of `component` asks with, one argument for
    /// each of its source's parameters, and its `when`, a condition. They
    /// are worked out again as the root's values change, as a derive's
    /// body is, so they are checked as one: in the walk of the derives
    /// (`starts_and_derives`), after every derive and resource they read,
    /// and what they need, such as the server, is kept for whatever reads
    /// the resource, as a derive's is.
    fn read_bodies(&mut self, component: usize, index: usize) {
        let Some(info) = self.components.get(component) else { return };
        let (Some(&asked), Some(&source), Some(ty)) =
            (info.read_syntax.get(index), info.read_sources.get(index), info.read_types.get(index).cloned())
        else {
            return;
        };
        let mut cx = self.cx(Site::Component(component));
        let arguments: &'a [syn::Argument] = match &asked.call.kind {
            syn::ExprKind::Call { arguments, .. } => arguments.as_slice(),
            _ => &[],
        };
        let bound = source.map(|source| {
            let given: Vec<&'a syn::Argument> = self.meter.each(arguments.iter()).collect();
            self.arguments(&mut cx, asked.call.span, expr::Callee::Extern(source), &given).arguments
        });
        let when = asked.when.as_ref().map(|when| self.condition(&mut cx, when, expected::Condition::Asked));
        let count = source.is_some_and(|source| self.is_count(source));
        if count {
            // Her device and the server each work it out as she tracks, so
            // whatever reads it is judged where the server is.
            cx.server = true;
            if let Some(arguments) = &bound {
                self.count_read_body(cx.file(), asked, arguments);
            }
        }
        let assigned = source.is_some_and(|source| self.is_assigned(source));
        if let (Some(source), Some(arguments)) = (source, &bound)
            && assigned
        {
            self.assigned_read_body(cx.file(), source, asked, &ty, arguments);
        }
        let retry = if count || assigned {
            None
        } else {
            asked.retry.as_deref().and_then(|clause| self.check_read_retry(cx.file(), clause))
        };
        let decl = match (source, bound) {
            (Some(source), Some(arguments)) => {
                Some(out::ReadDecl {
                    span: asked.span,
                    name: asked.name.clone(),
                    source: out::ExternId(source),
                    ty,
                    arguments,
                    when,
                    server: cx.server,
                    transient: asked.transient.is_some(),
                    retry,
                    prepared: false,
                    count,
                    media_asset: None,
                })
            }
            _ => None,
        };
        // Its arguments are checked, and so is everything they read: the
        // derives worked out before it, and the facts and functions.
        let decl = decl.map(|mut decl| {
            let mut walk = core::mem::take(&mut self.prepared_walk);
            decl.prepared = self.prepared(component, &decl, &mut walk);
            self.prepared_walk = walk;
            decl
        });
        if let Some(info) = self.components.get_mut(component) {
            if let Some(slot) = info.read_checked.get_mut(index) {
                *slot = true;
            }
            if let Some(slot) = info.read_server.get_mut(index) {
                *slot = cx.server;
            }
            if let Some(slot) = info.read_decls.get_mut(index) {
                *slot = decl;
            }
        }
    }

    /// What a read of `nuxie/person`'s `count`, `asked`, may not write:
    /// a value it counts that is not fixed when the plan is made
    /// (`fact.history_args`), and the words that hold back or keep an ask,
    /// `when` and `transient` (`count.not_asked`), since nothing asks it.
    fn count_read_body(&mut self, file: usize, asked: &'a syn::Asked, arguments: &[out::Argument]) {
        for argument in self.meter.each(arguments) {
            if let Some(at) = self.unfixed(&argument.value, false) {
                let message = "what is counted is fixed when the plan is made, so her device can count it with no connection, and this reads something that changes".to_string();
                let fix = Remedy::here(
                    Written::CountArgument,
                    "Write the name itself, `count(\"offer_shown\")`; for two names, read two counts and choose between them.",
                );
                self.refuse(file, at, ids::FACT_HISTORY_ARGS, message, fix);
            }
        }
        let name = asked.name.text.as_str();
        if let Some(when) = &asked.when {
            let written = self.written_at(file, when.span).unwrap_or(words::REST);
            self.meter.charge(written.len().saturating_mul(2).saturating_add(name.len().saturating_mul(2)));
            let message = format!("`{}` holds back an ask, and a count is never asked", words::WHEN);
            let fix = Remedy::written(
                Written::CountWhen,
                format!("Remove `{} {written}` and write it where `{name}` is read: `{} {written} {} {name} < 3`.", words::WHEN, words::IF, words::AND),
            );
            self.refuse(file, when.span, ids::COUNT_NOT_ASKED, message, fix);
        }
        if let Some(at) = asked.transient {
            let message = format!("`{}` keeps an answer off her device, and a count is never asked", words::TRANSIENT);
            let fix = Remedy::here(Written::CountTransient, "Remove `transient`: what her device keeps of a count is its own tracks.");
            self.refuse(file, at, ids::COUNT_NOT_ASKED, message, fix);
        }
        if let Some(retry) = &asked.retry {
            let message = format!("`{}=` retries a source ask, and a count is never asked", words::RETRY);
            self.refuse(file, retry.span, ids::COUNT_NOT_ASKED, message, ids::COUNT_NOT_ASKED.remedy());
        }
    }

    /// Validates `retry=backoff(<attempts>, base=<duration>, max=<duration>)`
    /// with fixed literal bounds (`1..=10`, `1ms <= base <= 60s`,
    /// `base <= max <= 5m`).
    fn check_read_retry(&mut self, file: usize, clause: &'a syn::RetryClause) -> Option<primer_plan::ReadRetry> {
        use primer_plan::limits::{
            MAX_RETRY_ATTEMPTS, MAX_RETRY_BASE_MS, MAX_RETRY_MAX_MS, MIN_RETRY_ATTEMPTS, MIN_RETRY_BASE_MS,
        };

        let syn::ExprKind::Call { name, arguments } = &clause.policy.kind else {
            let message = format!(
                "expected `{}=backoff(<attempts>, base=<duration>, max=<duration>)`",
                words::RETRY
            );
            self.refuse(file, clause.policy.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
            return None;
        };
        if name.text != words::BACKOFF {
            let message = format!(
                "unknown retry strategy `{}`; expected `{}(<attempts>, base=<duration>, max=<duration>)`",
                name.text,
                words::BACKOFF
            );
            self.refuse(file, name.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
            return None;
        }

        let duration_to_ms = |count: u32, unit: syn::Unit| -> i64 {
            let factor: i64 = match unit {
                syn::Unit::Milliseconds => 1,
                syn::Unit::Seconds => 1_000,
                syn::Unit::Minutes => 60_000,
                syn::Unit::Hours => 3_600_000,
                syn::Unit::Days => 86_400_000,
            };
            i64::from(count).saturating_mul(factor)
        };

        let mut attempts: Option<u8> = None;
        let mut base: Option<(Span, i64)> = None;
        let mut max: Option<(Span, i64)> = None;
        let mut seen_named = false;
        let mut had_error = false;

        for arg in self.meter.each(arguments.iter()) {
            if let Some(spread) = arg.spread {
                let message = format!("spread syntax is not allowed inside `{}(...)`", words::BACKOFF);
                self.refuse(file, spread, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                had_error = true;
                continue;
            }
            match &arg.name {
                None => {
                    if seen_named {
                        let message = format!(
                            "write the attempt count first in `{}(...)`, before `base=` and `max=`",
                            words::BACKOFF
                        );
                        self.refuse(file, arg.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                        had_error = true;
                        continue;
                    }
                    if attempts.is_some() {
                        let message = format!(
                            "`{}(...)` takes one positional attempt count followed by `base=` and `max=`",
                            words::BACKOFF
                        );
                        self.refuse(file, arg.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                        had_error = true;
                        continue;
                    }
                    match &arg.value.kind {
                        syn::ExprKind::Number(n) if n.is_finite() && n.fract() == 0.0 => {
                            if *n >= f64::from(MIN_RETRY_ATTEMPTS) && *n <= f64::from(MAX_RETRY_ATTEMPTS) {
                                attempts = Some(*n as u8);
                            } else {
                                let message = format!(
                                    "retry attempts must be an integer literal from {MIN_RETRY_ATTEMPTS} to {MAX_RETRY_ATTEMPTS}"
                                );
                                self.refuse(file, arg.value.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                                had_error = true;
                            }
                        }
                        syn::ExprKind::Negative(inner) if matches!(inner.kind, syn::ExprKind::Number(_)) => {
                            let message = format!(
                                "retry attempts must be an integer literal from {MIN_RETRY_ATTEMPTS} to {MAX_RETRY_ATTEMPTS}"
                            );
                            self.refuse(file, arg.value.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                            had_error = true;
                        }
                        _ => {
                            let message = format!(
                                "retry attempts in `{}(...)` must be an integer literal from {MIN_RETRY_ATTEMPTS} to {MAX_RETRY_ATTEMPTS}",
                                words::BACKOFF
                            );
                            self.refuse(file, arg.value.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                            had_error = true;
                        }
                    }
                }
                Some(named) if named.text == "base" => {
                    seen_named = true;
                    if base.is_some() {
                        let message = format!("`base=` is written more than once in `{}(...)`", words::BACKOFF);
                        self.refuse(file, arg.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                        had_error = true;
                        continue;
                    }
                    match &arg.value.kind {
                        syn::ExprKind::Duration { count, unit } => {
                            let ms = duration_to_ms(*count, *unit);
                            if (MIN_RETRY_BASE_MS..=MAX_RETRY_BASE_MS).contains(&ms) {
                                base = Some((arg.value.span, ms));
                            } else {
                                let message = "`base=` must be a duration literal between `1ms` and `60s`".to_owned();
                                self.refuse(file, arg.value.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                                had_error = true;
                            }
                        }
                        _ => {
                            let message = "`base=` must be a duration literal between `1ms` and `60s`".to_owned();
                            self.refuse(file, arg.value.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                            had_error = true;
                        }
                    }
                }
                Some(named) if named.text == "max" => {
                    seen_named = true;
                    if max.is_some() {
                        let message = format!("`max=` is written more than once in `{}(...)`", words::BACKOFF);
                        self.refuse(file, arg.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                        had_error = true;
                        continue;
                    }
                    match &arg.value.kind {
                        syn::ExprKind::Duration { count, unit } => {
                            let ms = duration_to_ms(*count, *unit);
                            if (MIN_RETRY_BASE_MS..=MAX_RETRY_MAX_MS).contains(&ms) {
                                max = Some((arg.value.span, ms));
                            } else {
                                let message = "`max=` must be a duration literal between `base` and `5m`".to_owned();
                                self.refuse(file, arg.value.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                                had_error = true;
                            }
                        }
                        _ => {
                            let message = "`max=` must be a duration literal between `base` and `5m`".to_owned();
                            self.refuse(file, arg.value.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                            had_error = true;
                        }
                    }
                }
                Some(named) => {
                    seen_named = true;
                    let message = format!(
                        "unknown argument `{}` in `{}(...)`; expected `{}(<attempts>, base=<duration>, max=<duration>)`",
                        named.text,
                        words::BACKOFF,
                        words::BACKOFF
                    );
                    self.refuse(file, arg.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
                    had_error = true;
                }
            }
        }

        if had_error {
            return None;
        }
        let (Some(max_attempts), Some((_, base_ms)), Some((max_span, max_ms))) = (attempts, base, max) else {
            let missing = match (attempts.is_none(), base.is_none(), max.is_none()) {
                (true, true, true) => "attempts, `base=`, `max=`",
                (true, true, false) => "attempts, `base=`",
                (true, false, true) => "attempts, `max=`",
                (true, false, false) => "attempts",
                (false, true, true) => "`base=`, `max=`",
                (false, true, false) => "`base=`",
                (false, false, true) => "`max=`",
                (false, false, false) => "",
            };
            let message = format!(
                "`{}(...)` is missing {}; write `{}(<attempts>, base=<duration>, max=<duration>)`",
                words::BACKOFF,
                missing,
                words::BACKOFF
            );
            self.refuse(file, clause.span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
            return None;
        };
        if max_ms < base_ms {
            let message = "`max=` must be greater than or equal to `base=`".to_owned();
            self.refuse(file, max_span, ids::RESOURCE_RETRY, message, ids::RESOURCE_RETRY.remedy());
            return None;
        }
        Some(primer_plan::ReadRetry {
            max_attempts,
            base_ms,
            max_ms,
        })
    }

    /// Checks a read of `nuxie/experiments`'s `assigned`: fixed literal
    /// arguments (`assigned.not_fixed`), unique experiment name
    /// (`assigned.duplicate`), valid `split=` shares matching the enum's
    /// version count and totaling 100 together with `holdout=`
    /// (`assigned.split`), valid `holdout=` percent in 1..=99
    /// (`assigned.holdout`), and an `option<enum<…>>` type when `holdout=` is
    /// given (`assigned.holdout_option`).
    fn assigned_read_body(&mut self, file: usize, source: usize, asked: &'a syn::Asked, ty: &Ty, arguments: &[out::Argument]) {
        if let Some(when) = &asked.when {
            let message = format!(
                "`{}` holds back a read until a condition holds, but `assigned` is prepared ahead of time from the person's experiment assignment",
                words::WHEN
            );
            self.refuse(file, when.span, ids::ASSIGNED_NOT_FIXED, message, ids::ASSIGNED_NOT_FIXED.remedy());
        }
        if let Some(retry) = &asked.retry {
            let message = format!(
                "`{}=` retries a live source ask, but `assigned` is prepared ahead of time from the person's experiment assignment",
                words::RETRY
            );
            self.refuse(file, retry.span, ids::ASSIGNED_NOT_FIXED, message, ids::ASSIGNED_NOT_FIXED.remedy());
        }
        let Some(info) = self.externs.get(source) else { return };
        let [name_param, split_param, holdout_param] =
            crate::library::ASSIGNED_PARAMETERS.map(|field| info.signature.by_name.get(field).copied());
        let meter = self.meter;
        let arg_of = |param: Option<usize>| {
            param.and_then(|index| {
                meter.each(arguments.iter()).find(|argument| matches!(argument.to, out::To::Parameter(at) if at == index))
            })
        };
        fn unwrap_as<'e>(meter: &meter::Meter, mut expr: &'e out::Expr) -> &'e out::Expr {
            while let out::ExprKind::As(inner) = &expr.kind {
                if !meter.charge(1) {
                    break;
                }
                expr = inner;
            }
            expr
        }
        let split_word = crate::library::ASSIGNED_SPLIT;
        let holdout_word = crate::library::ASSIGNED_HOLDOUT;

        if let Some(name_arg) = arg_of(name_param)
            && !is_poison(&name_arg.value.ty)
        {
            match &unwrap_as(meter, &name_arg.value).kind {
                out::ExprKind::Text(text) if !text.trim().is_empty() => {
                    self.meter.charge(text.len());
                    if self.assigned_names.contains_key(text) {
                        let message = format!("experiment `{text}` is already read by another `assigned` resource in this Experience");
                        self.refuse(file, name_arg.value.span, ids::ASSIGNED_DUPLICATE, message, ids::ASSIGNED_DUPLICATE.remedy());
                    } else {
                        self.assigned_names.insert(text.clone(), name_arg.value.span);
                    }
                }
                out::ExprKind::Text(_) => {
                    let message = "an experiment's name cannot be empty: write a quoted name such as `\"headline\"`".to_string();
                    self.refuse(file, name_arg.value.span, ids::ASSIGNED_NOT_FIXED, message, ids::ASSIGNED_NOT_FIXED.remedy());
                }
                _ => {
                    let message = "an experiment's name is fixed when the plan is made: write quoted text such as `\"headline\"`".to_string();
                    self.refuse(file, name_arg.value.span, ids::ASSIGNED_NOT_FIXED, message, ids::ASSIGNED_NOT_FIXED.remedy());
                }
            }
        }

        let (is_optional, members): (bool, Option<Vec<String>>) = match ty {
            Ty::Enum(enumeration) => (false, Some(self.meter.each(self.written_members(*enumeration)).cloned().collect())),
            Ty::Optional(inner) => match &**inner {
                Ty::Enum(enumeration) => (true, Some(self.meter.each(self.written_members(*enumeration)).cloned().collect())),
                _ => (true, None),
            },
            _ => (false, None),
        };

        let holdout_arg = arg_of(holdout_param).filter(|arg| !is_poison(&arg.value.ty) && !matches!(arg.value.kind, out::ExprKind::None));
        let holdout_literal = holdout_arg.and_then(|arg| match &unwrap_as(meter, &arg.value).kind {
            out::ExprKind::Number(number) => Some(*number),
            out::ExprKind::Negative(inner) => match &unwrap_as(meter, inner).kind {
                out::ExprKind::Number(number) => Some(-*number),
                _ => None,
            },
            _ => None,
        });
        let holdout_percent: Option<u32> = holdout_literal.and_then(|number| {
            if number.is_finite() && number.fract() == 0.0 && (1.0..=99.0).contains(&number) {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                Some(number as u32)
            } else {
                None
            }
        });

        if let Some(split_arg) = arg_of(split_param)
            && !is_poison(&split_arg.value.ty)
            && !matches!(split_arg.value.kind, out::ExprKind::None)
        {
            match &unwrap_as(meter, &split_arg.value).kind {
                out::ExprKind::Text(text) => {
                    self.meter.charge(text.len());
                    let tokens: Vec<&str> = self.meter.each(text.split_ascii_whitespace()).collect();
                    let parsed: Option<Vec<u32>> = (!tokens.is_empty()).then(|| {
                        self.meter
                            .each(tokens.iter())
                            .map(|token| {
                                (token.bytes().all(|byte| byte.is_ascii_digit()) && !token.is_empty())
                                    .then(|| token.parse::<u32>().ok())
                                    .flatten()
                                    .filter(|&share| share >= 1)
                            })
                            .collect()
                    }).flatten();
                    match parsed {
                        None => {
                            let message = match holdout_percent {
                                Some(holdout) => format!(
                                    "`{split_word}=\"{text}\"`: write one positive whole number per version separated by spaces, totaling 100 together with `{holdout_word}={holdout}`"
                                ),
                                None => format!(
                                    "`{split_word}=\"{text}\"`: write one positive whole number per version separated by spaces, such as `{split_word}=\"80 20\"`"
                                ),
                            };
                            self.refuse(file, split_arg.value.span, ids::ASSIGNED_SPLIT, message, ids::ASSIGNED_SPLIT.remedy());
                        }
                        Some(shares) => {
                            if let Some(cases) = &members
                                && shares.len() != cases.len()
                            {
                                let listed = self.meter.each(cases.iter()).map(|case| format!("\"{case}\"")).collect::<Vec<_>>().join(", ");
                                let share_word = if shares.len() == 1 { "share" } else { "shares" };
                                let message = format!(
                                    "`{split_word}=\"{text}\"` has {} {share_word}, and the enum has {} versions ({listed}): write one share per version in order",
                                    shares.len(),
                                    cases.len()
                                );
                                self.refuse(file, split_arg.value.span, ids::ASSIGNED_SPLIT, message, ids::ASSIGNED_SPLIT.remedy());
                            } else if let Some(holdout) = holdout_percent {
                                let total = self.meter.each(shares.iter()).try_fold(holdout, |acc, &share| acc.checked_add(share));
                                if total != Some(100) {
                                    let shown_total = total.map_or_else(|| "more than 100".to_string(), |total| total.to_string());
                                    let message = format!(
                                        "`{split_word}=\"{text}\"` plus `{holdout_word}={holdout}` totals {shown_total}, not 100: the shares in `{split_word}=` and `{holdout_word}=` together must total 100"
                                    );
                                    self.refuse(file, split_arg.value.span, ids::ASSIGNED_SPLIT, message, ids::ASSIGNED_SPLIT.remedy());
                                }
                            } else if holdout_arg.is_none() {
                                let sum = self.meter.each(shares.iter()).try_fold(0u32, |acc, &share| acc.checked_add(share));
                                if sum != Some(100) {
                                    let shown_sum = sum.map_or_else(|| "more than 100".to_string(), |total| total.to_string());
                                    let message = format!(
                                        "`{split_word}=\"{text}\"` totals {shown_sum}, not 100: the shares across the versions must total 100"
                                    );
                                    self.refuse(file, split_arg.value.span, ids::ASSIGNED_SPLIT, message, ids::ASSIGNED_SPLIT.remedy());
                                }
                            }
                        }
                    }
                }
                _ => {
                    let message = format!("`{split_word}=` is fixed when the plan is made: write quoted numbers separated by spaces, such as `{split_word}=\"80 20\"`");
                    self.refuse(file, split_arg.value.span, ids::ASSIGNED_NOT_FIXED, message, ids::ASSIGNED_NOT_FIXED.remedy());
                }
            }
        }

        if let Some(holdout_arg) = holdout_arg {
            match holdout_literal {
                None => {
                    let message = format!("`{holdout_word}=` is fixed when the plan is made: write a whole number from 1 to 99, such as `{holdout_word}=10`");
                    self.refuse(file, holdout_arg.value.span, ids::ASSIGNED_NOT_FIXED, message, ids::ASSIGNED_NOT_FIXED.remedy());
                }
                Some(number) => {
                    if holdout_percent.is_none() {
                        let shown = self.written_at(file, holdout_arg.value.span).map_or_else(|| number.to_string(), str::to_string);
                        let message = format!(
                            "`{holdout_word}={shown}`: holdout must be a whole number from 1 to 99, or omit `{holdout_word}=` to hold nobody out"
                        );
                        self.refuse(file, holdout_arg.value.span, ids::ASSIGNED_HOLDOUT, message, ids::ASSIGNED_HOLDOUT.remedy());
                    }
                    if !is_optional
                        && !is_poison(ty)
                        && let Some(is) = &asked.is
                    {
                        let shown = self.written_at(file, is.span).map_or_else(|| self.show(ty), str::to_string);
                        let wrapped = format!("{}{}{shown}{}", words::OPTION, words::ENUM_OPEN, words::ENUM_CLOSE);
                        let name = &asked.name.text;
                        let message = format!(
                            "`{} {name}: {shown}`: with `{holdout_word}=`, a held-out person reads `{}`, so write `{wrapped}`",
                            words::RESOURCE,
                            words::NONE
                        );
                        let write = Some(ids::Edit { at: is.span, text: wrapped });
                        self.raise(Raised { write, ..Raised::new(file, is.span, ids::ASSIGNED_HOLDOUT_OPTION, message, ids::ASSIGNED_HOLDOUT_OPTION.remedy()) });
                    }
                }
            }
        }
    }

    /// `name: type` lines: a shape's fields, what an
    /// action receives. None may hold an action.
    fn fields(&mut self, site: Site, fields: &'a [syn::Field], at: TypeAt) -> (Vec<FieldDecl>, HashMap<&'a str, usize>) {
        let file = self.site_file(site);
        let mut out = Vec::new();
        let mut by_name = HashMap::new();
        for field in self.meter.each(fields) {
            if let Some(&first) = by_name.get(field.name.text.as_str()) {
                let message = format!("`{}` is declared twice here", field.name.text);
                let first = out.get(first).map(|field: &FieldDecl| field.name.span);
                self.declared_twice(file, &field.name, message, first, Remedy::here(Written::FieldTwice, "Give each field its own name."));
            } else {
                by_name.insert(field.name.text.as_str(), out.len());
            }
            let ty = self.declared_type(site, &field.is, at).unwrap_or_else(poison);
            out.push(FieldDecl { span: field.span, name: field.name.clone(), ty, label: None, rules: Vec::new() });
        }
        (out, by_name)
    }

    /// The parameters of a function (`at` is [`TypeAt::Function`]) or of
    /// a send, a source or an event ([`TypeAt::Parameter`]).
    fn signature(&mut self, file: usize, parameters: &'a [syn::Parameter], at: TypeAt, untyped: Untyped) -> Signature<'a> {
        let mut signature = Signature::empty();
        let site = Site::File(file);
        if matches!(at, TypeAt::Function) {
            for parameter in self.meter.each(parameters) {
                // A function's parameters are values its body reads.
                self.not_reserved(file, &parameter.name, Declares::Value);
            }
        }
        for parameter in self.meter.each(parameters.iter()) {
            let name = parameter.name.text.as_str();
            if let Some(&first) = signature.by_name.get(name) {
                let message = format!("`{name}` is a parameter twice");
                let first = signature.parameters.get(first).map(|first| first.name.span);
                self.declared_twice(file, &parameter.name, message, first, Remedy::here(Written::ParameterTwice, "Give each parameter its own name."));
                continue;
            }
            let ty = {
                match &parameter.is {
                    // A value of a declared shape that each call states.
                    None if matches!(untyped, Untyped::Stated) => {
                        signature.stated = true;
                        if parameter.optional {
                            Ty::Optional(Box::new(Ty::Stated))
                        } else {
                            Ty::Stated
                        }
                    }
                    None => {
                        if let Untyped::Refused(starts) = untyped {
                            let last = parameters.last().map_or(parameter.span.end, |last| last.span.end);
                            self.type_missing(file, starts, parameter, last);
                        }
                        poison()
                    }
                    Some(is) => self.declared_top(site, is, at).unwrap_or_else(poison),
                }
            };
            if !matches!(ty, Ty::Optional(_)) {
                signature.required = signature.required.saturating_add(1);
            }
            signature.by_name.insert(name, signature.parameters.len());
            signature.parameters.push(FieldDecl { span: parameter.span, name: parameter.name.clone(), ty, label: None, rules: Vec::new() });
            signature.written.push(&parameter.name);
        }
        signature
    }

    /// `parameter.type_missing`: a parameter with no type, on a
    /// declaration that starts at `starts` and whose parameters end at
    /// `last`, which is not a `source` or `send` line the host answers.
    /// The message writes the declaration as written, then with the type
    /// written in.
    fn type_missing(&mut self, file: usize, starts: Pos, parameter: &syn::Parameter, last: Pos) {
        let before = self.written_at(file, Span::new(starts, parameter.span.start));
        let after = self.written_at(file, Span::new(parameter.span.end, last));
        let name = &parameter.name.text;
        let optional = if parameter.optional { words::OPTIONAL } else { "" };
        let suggested = if parameter.optional {
            format!("{}<{}>", words::OPTION, words::NUMBER)
        } else {
            words::NUMBER.to_string()
        };
        let message = match (before, after) {
            (Some(before), Some(after)) => format!(
                "`{before}{name}{optional}{after}{close}`: write the type, `{before}{name}{colon} {suggested}{after}{close}`. Only a `{source}` or `{send}` with no steps beneath it leaves a type for the call to state.",
                close = words::CLOSE,
                colon = words::COLON,
                source = words::SOURCE,
                send = words::SEND,
            ),
            _ => format!(
                "`{name}`: write the type, `{name}{colon} {suggested}`. Only a `{source}` or `{send}` with no steps beneath it leaves a type for the call to state.",
                colon = words::COLON,
                source = words::SOURCE,
                send = words::SEND,
            ),
        };
        self.refuse(file, parameter.span, ids::PARAMETER_TYPE_MISSING, message, ids::PARAMETER_TYPE_MISSING.remedy());
    }

    /// A declared type, written at `at`: the one place every declared type
    /// is resolved, and so the one place the rules of [`TypeAt`] are
    /// applied. `None` when it was refused.
    fn declared_type(&mut self, site: Site, ty: &syn::Type, at: TypeAt) -> Option<Ty> {
        self.declared_top(site, ty, at)
    }

    /// A type written where `cx` is, as a state's: any type a state may
    /// hold. Poison where it is refused.
    pub(in crate::check) fn held_type(&mut self, cx: &Cx<'a>, ty: &syn::Type) -> Ty {
        self.declared_type(cx.site(), ty, TypeAt::State).unwrap_or_else(poison)
    }

    /// Refuses a prop declared `ty`, an action held in an option,
    /// `option<action>` (`prop.optional_action`): an action prop is always
    /// given an action. The plan's writer asks the same of each prop
    /// ([`types::optional_action`]).
    /// The edit writes the action alone in its place.
    fn optional_action_prop(&mut self, file: usize, ty: &syn::Type) {
        let line = |at: Span| self.written_at(file, at).filter(|text| !text.contains('\n'));
        let (was, action) = match &ty.kind {
            syn::TypeKind::Optional(inner) => (line(ty.span), line(inner.span)),
            _ => (None, None),
        };
        let message = format!("an action prop is always given an action, never `{}`, so it is never an option", words::NONE);
        let fix = match (was, action) {
            (Some(was), Some(action)) => Remedy::written(
                Written::OptionalActionProp,
                format!("Write `{action}` in place of `{was}`, and hand the prop an action that does nothing where there is none; to say whether there is one, give the component a `{}` prop beside it.", words::BOOLEAN),
            ),
            _ => ids::PROP_OPTIONAL_ACTION.remedy(),
        };
        let write = was.and(action).map(|action| ids::Edit { at: ty.span, text: action.to_string() });
        self.raise(Raised { write, ..Raised::new(file, ty.span, ids::PROP_OPTIONAL_ACTION, message, fix) });
    }

    /// [`Self::declared_type`], with what the whole type may hold.
    fn declared_top(&mut self, site: Site, ty: &syn::Type, at: TypeAt) -> Option<Ty> {
        let file = self.site_file(site);
        let resolved = self.declared(site, ty, ty.span, Allow::at(at))?;
        if at == TypeAt::Prop && types::optional_action(&resolved) {
            self.optional_action_prop(file, ty);
            return None;
        }
        if !may_hold_action(at == TypeAt::Prop, &resolved) {
            let message = if at == TypeAt::Prop {
                format!("a prop holds an action only as itself, `{}` or `{}(T)`, and what it takes holds none", words::ACTION, words::ACTION)
            } else {
                format!("{} holds an action, and only a prop holds one", at.what())
            };
            self.refuse(file, ty.span, ids::ACTION_HELD, message, ids::ACTION_HELD.remedy());
            return None;
        }
        Some(resolved)
    }

    /// One level of a declared type, and what it holds. `None` when it was
    /// refused. A refusal of this level's type for where it stands (a
    /// router, an entry, a shape that holds one, a location) marks `mark`,
    /// the written type [`held_mark`] gives: `ty`'s own text at the top. A
    /// word written as a type that is none here is refused at the word,
    /// so an edit of it writes only the word.
    fn declared(&mut self, site: Site, ty: &syn::Type, mark: Span, allow: Allow) -> Option<Ty> {
        let file = self.site_file(site);
        match &ty.kind {
            syn::TypeKind::Named(name) => {
                let name = name.as_str();
                // A type word means itself where a type is written; any
                // other name is an enum or a shape, found among the types.
                if let Some(word) = type_word(name) {
                    return match word {
                        TypeWord::Number => Some(Ty::Number),
                        TypeWord::Boolean => Some(Ty::Boolean),
                        TypeWord::String => Some(Ty::Text),
                        TypeWord::Duration => Some(Ty::Duration),
                        TypeWord::Moment => Some(Ty::Moment),
                        // The reader reads `action` with what it takes, so
                        // only `map` written alone comes here.
                        TypeWord::Action | TypeWord::Map => {
                            let message = format!("`{name}` is written with what it holds: `{}(enum<\"low\", \"high\">, number)`", words::MAP);
                            let fix = Remedy::here(Written::MapWritten, "Write the key and the value in parentheses after `map`.");
                            self.refuse(file, ty.span, ids::TYPE_UNKNOWN, message, fix);
                            None
                        }
                    };
                }
                let cx = self.cx(site);
                let found = self.find(&cx, name, Space::Type);
                if let near::Verdict::Refused(said) = self.type_verdict(mark, found, allow) {
                    self.refuse(file, said.at, said.kind, said.message, said.fix);
                    return None;
                }
                match found {
                    Found::Item(Item::Shape(shape)) => {
                        self.record_ref(
                            file,
                            ty.span,
                            crate::refs::SymbolId::Shape(ShapeId(shape)),
                            crate::refs::RefKind::TypeRef,
                            Some(name),
                        );
                        Some(Ty::Shape(ShapeId(shape)))
                    }
                    Found::Item(Item::TaggedEnum(decl)) => {
                        self.record_ref(
                            file,
                            ty.span,
                            crate::refs::SymbolId::TaggedEnum(out::TaggedEnumId(decl)),
                            crate::refs::RefKind::TypeRef,
                            Some(name),
                        );
                        Some(Ty::TaggedEnum(out::TaggedEnumId(decl)))
                    }
                    Found::Item(Item::TypeAlias(alias)) => {
                        self.record_ref(
                            file,
                            ty.span,
                            crate::refs::SymbolId::TypeAlias(alias),
                            crate::refs::RefKind::TypeRef,
                            Some(name),
                        );
                        let resolved = match self.type_aliases.get(alias).map(|info| &info.state) {
                            Some(AliasState::Resolved(Some(resolved))) => resolved.clone(),
                            _ => return None,
                        };
                        if !self.validate_alias_ty(file, mark, &resolved, allow) {
                            return None;
                        }
                        self.nested(file, ty.span, resolved)
                    }
                    Found::Item(Item::Broken) => None,
                    // A location, in any program.
                    _ if name == words::LOCATION => self.location_type(file, mark, allow),
                    // A table program's router and its entries.
                    _ if self.table.is_some() && words::ROUTER_TYPES.contains(&name) => self.router_type(file, mark, name == words::ROUTER_TYPE, allow),
                    // No type is named so: say what a value of the name is.
                    _ => match self.find(&cx, name, Space::Value) {
                        Found::Nothing => {
                            let expected = |_: &Self| {
                                let clause = format!("expected {}, a `shape` in reach, or an `enum<…>`", words::either(words::BUILT_IN_TYPES));
                                Some(near::Listing { clause, declared: None })
                            };
                            let at = ty.span;
                            let answer = |checker: &mut Self| {
                                if checker.foreign(file, name, || crate::foreign::type_named(name, at)) {
                                    return near::Unknown::Answered;
                                }
                                // What this level takes: a built-in type, an
                                // enum, a shape, as the place allows.
                                let mut ways = Vec::new();
                                if !allow.key && !allow.keyless {
                                    ways.push("use a built-in type".to_string());
                                }
                                if allow.takes_enum() {
                                    ways.push(format!(
                                        "write the values it holds where it is used, inside `{}{}` and `{}`, each in quotes",
                                        words::ENUM,
                                        words::ENUM_OPEN,
                                        words::ENUM_CLOSE
                                    ));
                                }
                                if allow.takes(Class::Shape) {
                                    ways.push(format!("declare `{} {name}` with its fields", words::SHAPE));
                                }
                                if ways.is_empty() {
                                    ways.push(format!("write the map's key as an `{}{}…{}`, outside any other type", words::ENUM, words::ENUM_OPEN, words::ENUM_CLOSE));
                                }
                                near::Unknown::Near(format!("`{name}` is not a type"), Remedy::one_of(Written::NotAType, "", &ways, "."))
                            };
                            // A name of a value written as a type has its own
                            // answer (`not_a_type`), so no third set is looked in.
                            let verdict = |checker: &Self, _: &'a str, found: Found| checker.type_verdict(at, found, allow);
                            self.unknown_name(&cx, at, name, &[near::Reads::Type(allow)], answer, verdict, expected);
                            None
                        }
                        found => self.not_a_type(file, ty.span, name, found, allow),
                    },
                }
            }
            // A set of text values written in place: the one enum of these
            // members in this order.
            syn::TypeKind::Enum(members) => {
                let members: Vec<&str> = self.meter.each(members).map(|member| member.text.as_str()).collect();
                Some(Ty::Enum(self.enumeration(&members)))
            }
            syn::TypeKind::List(inner) => {
                let inner = self.declared(site, inner, held_mark(ty, mark, inner), allow.held(false))?;
                self.nested(file, ty.span, Ty::List(Box::new(inner)))
            }
            syn::TypeKind::Optional(inner) => {
                let inner = self.declared(site, inner, held_mark(ty, mark, inner), allow.held(true))?;
                if matches!(inner, Ty::Optional(_)) {
                    let message = format!("an `{}<…>` holds a value or `{}`, and this is an option inside one", words::OPTION, words::NONE);
                    self.refuse(file, ty.span, ids::OPTION_NESTED, message, ids::OPTION_NESTED.remedy());
                    return None;
                }
                self.nested(file, ty.span, optional(inner))
            }
            syn::TypeKind::Action(takes) => {
                let takes = match takes {
                    None => Vec::new(),
                    Some(takes) => vec![self.declared(site, takes, held_mark(ty, mark, takes), allow.taken())?],
                };
                self.nested(file, ty.span, Ty::Action(takes))
            }
            syn::TypeKind::Map { key, value } => {
                // A key is a type, which is an enum.
                let key = match self.declared(site, key, held_mark(ty, mark, key), allow.key())? {
                    Ty::Enum(enumeration) => Key::Enum(enumeration),
                    _ => {
                        let message = "a map is keyed by an `enum<…>`: `map(enum<\"low\", \"high\">, number)`".to_string();
                        let fix = Remedy::one_of(
                            Written::MapKey,
                            "",
                            &["key the map by the values it holds, written inside `enum<` and `>`".to_string(), "hold a list of shapes".to_string()],
                            ".",
                        );
                        self.refuse(file, key.span, ids::TYPE_UNKNOWN, message, fix);
                        return None;
                    }
                };
                let value = self.declared(site, value, held_mark(ty, mark, value), allow.within())?;
                self.nested(file, ty.span, Ty::Map { key, value: Box::new(value) })
            }
        }
    }

    /// `Router` (`router`) or `Entry` written as a type at `at`, where
    /// `allow` says: a router only as the whole type of what is handed on,
    /// and an entry there or in a list or an optional there. Elsewhere
    /// each is refused (`router.value`, `entry.value`).
    fn router_type(&mut self, file: usize, at: Span, router: bool, allow: Allow) -> Option<Ty> {
        let why = match (allow.handing, router) {
            (Handing::Whole, _) | (Handing::Inside, false) => return Some(if router { Ty::Router } else { Ty::Entry }),
            (Handing::Inside | Handing::Held, _) => Handed::Held,
            (Handing::Sent, _) => Handed::Host,
        };
        self.handed_refused(file, at, router, why);
        None
    }

    /// Resolves all top-level `type` aliases iteratively in dependency order
    /// via [`graph::walk`], refusing direct and indirect cycles
    /// (`type.recursive_alias`) without recursing across alias chains.
    #[inline(never)]
    fn resolve_type_aliases(&mut self) {
        let count = self.type_aliases.len();
        if count == 0 {
            return;
        }
        self.meter.charge(count);
        let mut edges: Vec<Vec<Edge>> = vec![Vec::new(); count]; // unmetered: charged above, a slot for each alias
        for alias in self.meter.each(0..count) {
            let Some((file, syntax)) = self.type_aliases.get(alias).map(|info| (info.file, info.syntax)) else {
                continue;
            };
            let cx = self.cx(Site::File(file));
            let mut work: Vec<&syn::Type> = vec![&syntax.is];
            let mut out = Vec::new();
            while let Some(node) = work.pop() {
                if !self.meter.charge(1) {
                    break;
                }
                match &node.kind {
                    syn::TypeKind::Named(name) => {
                        if let Found::Item(Item::TypeAlias(to)) = self.find(&cx, name.as_str(), Space::Type) {
                            out.push(Edge { to, at: node.span });
                        }
                    }
                    syn::TypeKind::List(inner) | syn::TypeKind::Optional(inner) => work.push(inner),
                    syn::TypeKind::Action(Some(takes)) => work.push(takes),
                    syn::TypeKind::Map { key, value } => {
                        work.push(value);
                        work.push(key);
                    }
                    syn::TypeKind::Enum(_) | syn::TypeKind::Action(None) => {}
                }
            }
            if let Some(slot) = edges.get_mut(alias) {
                *slot = out;
            }
        }
        let walked = graph::walk(&edges, self.meter);
        for (from, edge) in self.meter.each(walked.loops) {
            let Some(info) = self.type_aliases.get_mut(from) else { continue };
            if matches!(info.state, AliasState::Resolved(_)) {
                continue;
            }
            let file = info.file;
            let name = info.syntax.name.text.clone();
            info.state = AliasState::Resolved(None);
            let message = format!("`{name}` refers to itself through a `{}` alias cycle", words::TYPE);
            self.refuse(file, edge.at, ids::TYPE_RECURSIVE_ALIAS, message, ids::TYPE_RECURSIVE_ALIAS.remedy());
        }
        for alias in self.meter.each(walked.order) {
            let Some((file, syntax)) = self.type_aliases.get(alias).and_then(|info| {
                matches!(info.state, AliasState::Pending).then_some((info.file, info.syntax))
            }) else {
                continue;
            };
            let resolved = self.declared(Site::File(file), &syntax.is, syntax.is.span, Allow::alias());
            if let Some(info) = self.type_aliases.get_mut(alias) {
                info.state = AliasState::Resolved(resolved);
            }
        }
    }

    /// Re-validates placement constraints (`Router`, `Entry`, `Location`,
    /// entry-holding `Shape`) of a `type` alias's expanded `Ty` at a use site.
    #[inline(never)]
    fn validate_alias_ty(&mut self, file: usize, mark: Span, ty: &Ty, allow: Allow) -> bool {
        self.meter.charge(1);
        match ty {
            Ty::Router => self.router_type(file, mark, true, allow).is_some(),
            Ty::Entry => self.router_type(file, mark, false, allow).is_some(),
            Ty::Place => self.location_type(file, mark, allow).is_some(),
            Ty::Shape(shape) => {
                if let near::Verdict::Refused(said) = self.type_verdict(mark, Found::Item(Item::Shape(shape.0)), allow) {
                    self.refuse(file, said.at, said.kind, said.message, said.fix);
                    return false;
                }
                true
            }
            Ty::TaggedEnum(decl) => {
                if let near::Verdict::Refused(said) = self.type_verdict(mark, Found::Item(Item::TaggedEnum(decl.0)), allow) {
                    self.refuse(file, said.at, said.kind, said.message, said.fix);
                    return false;
                }
                true
            }
            Ty::List(inner) => self.validate_alias_ty(file, mark, inner, allow.held(false)),
            Ty::Optional(inner) => self.validate_alias_ty(file, mark, inner, allow.held(true)),
            Ty::Map { value, .. } => self.validate_alias_ty(file, mark, value, allow.within()),
            Ty::Action(takes) => {
                self.meter.charge(takes.len());
                takes.iter().all(|take| self.validate_alias_ty(file, mark, take, allow.taken())) // unmetered: charged above
            }
            _ => true,
        }
    }

    /// `Location` written as a type at `at`, in any program: the one place
    /// it resolves. It stands as the whole type of a prop, of what an
    /// action receives and of what an action prop is run with, and as a
    /// parameter of a shipped library's event, as `nux/app`'s
    /// `navigate`; elsewhere it is refused (`location.value`).
    fn location_type(&mut self, file: usize, at: Span, allow: Allow) -> Option<Ty> {
        let shipped = self.files.get(file).is_some_and(|info| info.shipped);
        if allow.location || (shipped && allow.head && allow.handing == Handing::Sent) {
            return Some(Ty::Place);
        }
        self.ruled(file, at, ids::LOCATION_VALUE, ids::LOCATION_VALUE.remedy());
        None
    }

    /// The names a level of a declared type takes, where it stands
    /// ([`Allow`]), as [`Self::declared`] reads them: at a map's key, an
    /// enum, and nothing at all inside the key where it starts; anywhere
    /// else the type words, `action` where an action may be held or is
    /// refused elsewhere than here, and the enums and shapes in reach.
    fn type_names(&self, cx: &Cx<'a>, allow: Allow, visit: &mut dyn FnMut(&'a str, near::What)) {
        const WORD: near::What = near::What::Word("a type of the language");
        if allow.keyless {
            return;
        }
        // The declared types this level takes, by class, and the type
        // words anywhere but a map's key.
        self.types_in_reach(cx, &mut |name, what| {
            let taken = match self.class_of(what) {
                Some(class) => allow.takes(class),
                None => matches!(what, near::What::Word(_)) && !allow.key,
            };
            if taken {
                visit(name, what);
            }
        });
        if allow.key {
            return;
        }
        if allow.action || !allow.head {
            visit(words::ACTION, WORD);
        }
    }

    /// What a level of a declared type, as `allow` says, gives a type
    /// written at `at`, where the resolver finds `found` among the types
    /// ([`near::Verdict`]): a shape that holds an entry stands where an
    /// entry does, never held in a map or sent ([`Self::handed_said`]);
    /// any other type found is taken here. Which classes a level takes at
    /// all (an enum alone at a map's key) is [`Allow::takes`], which the
    /// names [`Self::type_names`] hands are walked by.
    fn type_verdict(&self, at: Span, found: Found, allow: Allow) -> near::Verdict {
        match found {
            Found::Item(Item::TaggedEnum(decl)) => {
                if allow.handing == Handing::Sent {
                    let name = self.tagged_enums.get(decl).map_or("enum", |info| info.syntax.name.text.as_str());
                    let message = format!(
                        "`{name}` is a named `{}`, which cannot cross a host boundary (`{}`, `{}`, `{}`, `{}`) yet; use a plain `enum<\"…\">` or a `shape` on host boundaries",
                        words::ENUM,
                        words::SEND,
                        words::SOURCE,
                        words::RESOURCE,
                        words::EVENT,
                    );
                    return near::Verdict::Refused(near::Said { at, kind: ids::TYPE_MISMATCH, message, fix: ids::TYPE_MISMATCH.remedy() });
                }
                near::Verdict::Takes
            }
            Found::Item(Item::Shape(shape)) => {
                if allow.handing == Handing::Sent && self.shape_tagged_enums.get(shape).copied().unwrap_or(false) {
                    let name = self.shapes.get(shape).map_or("shape", |info| info.syntax.name.text.as_str());
                    let message = format!(
                        "`{name}` holds a named `{}`, which cannot cross a host boundary (`{}`, `{}`, `{}`, `{}`) yet; use a plain `enum<\"…\">` or a `shape` without named enums on host boundaries",
                        words::ENUM,
                        words::SEND,
                        words::SOURCE,
                        words::RESOURCE,
                        words::EVENT,
                    );
                    return near::Verdict::Refused(near::Said { at, kind: ids::TYPE_MISMATCH, message, fix: ids::TYPE_MISMATCH.remedy() });
                }
                let why = match allow.handing {
                    Handing::Whole | Handing::Inside => None,
                    Handing::Held => Some(Handed::Held),
                    Handing::Sent => Some(Handed::Host),
                };
                match why {
                    Some(why) if self.shape_entries.get(shape).copied().unwrap_or(false) => near::Verdict::Refused(self.handed_said(at, false, why)),
                    _ => near::Verdict::Takes,
                }
            }
            _ => near::Verdict::Takes,
        }
    }

    /// Refuses a name written as a type that means something else.
    fn not_a_type(&mut self, file: usize, at: Span, name: &str, found: Found, allow: Allow) -> Option<Ty> {
        let message = format!("`{name}` is {} here, not a type: a type is a `shape` or an `enum<…>`", self.denotes(found));
        let mut ways = Vec::new();
        if allow.takes_enum() {
            ways.push(format!("the values it holds inside `{}{}` and `{}`", words::ENUM, words::ENUM_OPEN, words::ENUM_CLOSE));
        }
        if allow.takes(Class::Shape) {
            ways.push(format!("a `{}`'s name", words::SHAPE));
        }
        if !allow.key && !allow.keyless {
            ways.push("a built-in type".to_string());
        }
        if ways.is_empty() {
            ways.push(format!("an `{}{}…{}` as the map's key, outside any other type", words::ENUM, words::ENUM_OPEN, words::ENUM_CLOSE));
        }
        let fix = Remedy::one_of(Written::NameNotType, "Write ", &ways, " here.");
        self.refuse(file, at, ids::TYPE_UNKNOWN, message, fix);
        None
    }

    /// A type just built, or a refusal at `at` when its deepest value is
    /// more than [`MAX_VALUE_DEPTH`] levels deep. Its parts were checked as
    /// they were built, so only its own level can pass the limit.
    fn nested(&mut self, file: usize, at: Span, ty: Ty) -> Option<Ty> {
        if let Some(message) = self.too_deep(&ty) {
            self.refuse(file, at, ids::LIMIT_TYPE_NESTING, message, ids::LIMIT_TYPE_NESTING.remedy());
            return None;
        }
        Some(ty)
    }

    /// Why a type may not be built, when its deepest value is more than
    /// [`MAX_VALUE_DEPTH`] levels deep ([`types::depth`]): the one rule
    /// every place that builds or works out a type asks. A type with no
    /// deeper value holds none deeper than the machine holds, so no value
    /// of it trips the machine's own bound.
    pub(super) fn too_deep(&self, ty: &Ty) -> Option<String> {
        let levels = depth(ty, &self.shape_depths, &self.tagged_enum_depths);
        if levels <= MAX_VALUE_DEPTH {
            return None;
        }
        let mut message = format!("this type is {levels} levels deep, and a value is at most {MAX_VALUE_DEPTH} levels deep");
        if router::holds_router(ty) {
            message.push_str(&format!("; a `{}` is {} of them", words::ROUTER_TYPE, router_measure().depth));
        } else if self.holds_entry(ty) {
            message.push_str(&format!("; an `{}` is {} of them", words::ENTRY_TYPE, entry_measure().depth));
        }
        Some(message)
    }

    /// Resolves variants and payload fields of every declared `enum Name`.
    #[inline(never)]
    fn resolve_tagged_enums(&mut self) {
        let count = self.tagged_enums.len();
        for decl_idx in self.meter.each(0..count) {
            let Some((file, syntax)) = self.tagged_enums.get(decl_idx).map(|info| (info.file, info.syntax)) else { continue };
            let enum_name = syntax.name.text.as_str();
            let mut variants = Vec::new();
            let mut by_name: HashMap<&'a str, usize> = HashMap::new();
            let mut first_variant: HashMap<&'a str, Span> = HashMap::new();
            for variant in self.meter.each(&syntax.variants) {
                let vname = variant.name.text.as_str();
                if vname == "_" {
                    self.refuse(file, variant.name.span, ids::NAME_RESERVED, format!("`{vname}` is a word of the language."), ids::NAME_RESERVED.remedy());
                } else {
                    self.not_reserved(file, &variant.name, Declares::Value);
                }
                if let Some(&prev) = first_variant.get(vname) {
                    let message = format!("`{vname}` is declared twice in `{enum_name}`");
                    let also = vec![Seen { file, at: prev, note: format!("`{vname}` is declared here first") }];
                    self.raise(Raised { also, ..Raised::new(file, variant.name.span, ids::NAME_DECLARED_TWICE, message, ids::NAME_DECLARED_TWICE.remedy()) });
                    continue;
                }
                first_variant.insert(vname, variant.name.span);
                let mut fields = Vec::new();
                let mut first_field: HashMap<&'a str, Span> = HashMap::new();
                for field in self.meter.each(&variant.fields) {
                    let fname = field.name.text.as_str();
                    if fname == words::CASE || fname == "_" {
                        self.refuse(
                            file,
                            field.name.span,
                            ids::NAME_RESERVED,
                            format!("`{fname}` cannot be used as an enum payload field name."),
                            ids::NAME_RESERVED.remedy(),
                        );
                    }
                    if let Some(&prev) = first_field.get(fname) {
                        let message = format!("`{fname}` is declared twice in `{enum_name}.{vname}`");
                        let also = vec![Seen { file, at: prev, note: format!("`{fname}` is declared here first") }];
                        self.raise(Raised { also, ..Raised::new(file, field.name.span, ids::NAME_DECLARED_TWICE, message, ids::NAME_DECLARED_TWICE.remedy()) });
                        continue;
                    }
                    first_field.insert(fname, field.name.span);
                    let mut ty = self.declared_top(Site::File(file), &field.is, TypeAt::Field).unwrap_or_else(poison);
                    if holds_entry(&ty) {
                        self.handed_refused(file, field.is.span, false, Handed::Held);
                        ty = poison();
                    }
                    fields.push(out::FieldDecl {
                        span: field.span,
                        name: field.name.clone(),
                        ty,
                        label: None,
                        rules: Vec::new(),
                    });
                }
                let vid = variants.len();
                by_name.insert(vname, vid);
                variants.push(VariantInfo { syntax: variant, fields });
            }
            if let Some(info) = self.tagged_enums.get_mut(decl_idx) {
                info.variants = variants;
                info.by_name = by_name;
            }
        }
    }

    /// How deep each shape's and tagged enum's deepest value is, computed over
    /// the unified nominal graph `Shape ∪ TaggedEnum`.
    fn shape_depths(&mut self) {
        let shape_count = self.shapes.len();
        let enum_count = self.tagged_enums.len();
        let total = shape_count.saturating_add(enum_count);
        self.meter.charge(total);
        self.shape_depths = vec![1; shape_count]; // unmetered: charged above, a slot for each shape
        self.tagged_enum_depths = vec![primer_plan::Measure::holding([primer_plan::Measure::LEAF]).depth; enum_count]; // unmetered: charged above, a slot for each tagged enum
        let mut edges: Vec<Vec<Edge>> = Vec::with_capacity(total);
        for shape in self.meter.each(&self.shapes) {
            let mut out = Vec::new();
            for field in self.meter.each(&shape.fields) {
                nominal_types_in(&field.ty, field.span, shape_count, &mut out);
            }
            edges.push(out);
        }
        for decl in self.meter.each(&self.tagged_enums) {
            let mut out = Vec::new();
            for variant in self.meter.each(&decl.variants) {
                for field in self.meter.each(&variant.fields) {
                    nominal_types_in(&field.ty, field.span, shape_count, &mut out);
                }
            }
            edges.push(out);
        }
        let mut refused_within = vec![false; total]; // unmetered: charged above, a slot for each nominal type
        for node in self.meter.each(graph::walk(&edges, self.meter).order) {
            let holds_refused = edges.get(node).is_some_and(|out| out.iter().any(|edge| refused_within.get(edge.to) == Some(&true))); // unmetered: its edges, charged as they were found
            if holds_refused {
                if let Some(slot) = refused_within.get_mut(node) {
                    *slot = true;
                }
                continue;
            }
            if node < shape_count {
                let Some(info) = self.shapes.get(node) else { continue };
                let file = info.file;
                let mut fields: Vec<primer_plan::Measure> = Vec::new();
                let mut refused: Option<(Span, String)> = None;
                for (field, syntax) in self.meter.each(info.fields.iter().zip(&info.syntax.fields)) {
                    if refused.is_none() {
                        refused = self.too_deep(&field.ty).map(|message| (syntax.is.span, message));
                    }
                    fields.push(primer_plan::Measure { size: 1, depth: depth(&field.ty, &self.shape_depths, &self.tagged_enum_depths) });
                }
                let name = info.syntax.name.span;
                if let Some(slot) = self.shape_depths.get_mut(node) {
                    *slot = primer_plan::Measure::holding(fields).depth;
                }
                let refused = refused.or_else(|| self.too_deep(&Ty::Shape(ShapeId(node))).map(|message| (name, message)));
                let Some((at, message)) = refused else { continue };
                if let Some(slot) = self.shape_depths.get_mut(node) {
                    *slot = 1;
                }
                if let Some(slot) = refused_within.get_mut(node) {
                    *slot = true;
                }
                self.refuse(file, at, ids::LIMIT_TYPE_NESTING, message, ids::LIMIT_TYPE_NESTING.remedy());
            } else {
                let enum_idx = node.saturating_sub(shape_count);
                let Some(info) = self.tagged_enums.get(enum_idx) else { continue };
                let file = info.file;
                let name = info.syntax.name.span;
                let mut max_depth = primer_plan::Measure::holding([primer_plan::Measure::LEAF]).depth;
                let mut refused: Option<(Span, String)> = None;
                for variant in self.meter.each(&info.variants) {
                    let mut parts = vec![primer_plan::Measure::LEAF];
                    for (field, syntax) in self.meter.each(variant.fields.iter().zip(&variant.syntax.fields)) {
                        if refused.is_none() {
                            refused = self.too_deep(&field.ty).map(|message| (syntax.is.span, message));
                        }
                        parts.push(primer_plan::Measure { size: 1, depth: depth(&field.ty, &self.shape_depths, &self.tagged_enum_depths) });
                    }
                    max_depth = max_depth.max(primer_plan::Measure::holding(parts).depth);
                }
                if let Some(slot) = self.tagged_enum_depths.get_mut(enum_idx) {
                    *slot = max_depth;
                }
                let refused = refused.or_else(|| self.too_deep(&Ty::TaggedEnum(out::TaggedEnumId(enum_idx))).map(|message| (name, message)));
                let Some((at, message)) = refused else { continue };
                if let Some(slot) = self.tagged_enum_depths.get_mut(enum_idx) {
                    *slot = primer_plan::Measure::holding([primer_plan::Measure::LEAF]).depth;
                }
                if let Some(slot) = refused_within.get_mut(node) {
                    *slot = true;
                }
                self.refuse(file, at, ids::LIMIT_TYPE_NESTING, message, ids::LIMIT_TYPE_NESTING.remedy());
            }
        }
    }

    /// `type.recursive_shape` and `type.recursive_enum`: unified cycle detection
    /// across `Shape ∪ TaggedEnum`.
    fn shape_loops(&mut self) {
        let shape_count = self.shapes.len();
        let total = shape_count.saturating_add(self.tagged_enums.len());
        self.meter.charge(total);
        let mut edges: Vec<Vec<Edge>> = Vec::with_capacity(total); // unmetered: charged above
        for shape in self.meter.each(&self.shapes) {
            let mut out = Vec::new();
            for field in self.meter.each(&shape.fields) {
                nominal_types_in(&field.ty, field.span, shape_count, &mut out);
            }
            edges.push(out);
        }
        for decl in self.meter.each(&self.tagged_enums) {
            let mut out = Vec::new();
            for variant in self.meter.each(&decl.variants) {
                for field in self.meter.each(&variant.fields) {
                    nominal_types_in(&field.ty, field.span, shape_count, &mut out);
                }
            }
            edges.push(out);
        }
        for (from, edge) in self.meter.each(graph::walk(&edges, self.meter).loops) {
            if from < shape_count {
                let Some((file, name)) = self.shapes.get(from).map(|shape| (shape.file, shape.syntax.name.text.clone())) else {
                    continue;
                };
                let message = format!("`{name}` holds itself, through this field");
                self.refuse(file, edge.at, ids::TYPE_RECURSIVE_SHAPE, message, ids::TYPE_RECURSIVE_SHAPE.remedy());
            } else {
                let enum_idx = from.saturating_sub(shape_count);
                let Some((file, name)) = self.tagged_enums.get(enum_idx).map(|decl| (decl.file, decl.syntax.name.text.clone())) else {
                    continue;
                };
                let message = format!("`{name}` holds itself, through this case field");
                self.refuse(file, edge.at, ids::TYPE_RECURSIVE_ENUM, message, ids::TYPE_RECURSIVE_ENUM.remedy());
            }
        }
    }

    /// Computes which shapes transitively hold a `TaggedEnum` (always, for v1
    /// host-boundary enforcement), and in table programs which shapes and
    /// tagged enums hold an `Entry`, refusing `entry.value` on map values and
    /// enum variant payloads.
    fn shape_entries(&mut self) {
        let shape_count = self.shapes.len();
        let enum_count = self.tagged_enums.len();
        let total = shape_count.saturating_add(enum_count);
        self.meter.charge(total);
        let mut within: Vec<Vec<usize>> = vec![Vec::new(); total]; // unmetered: charged above
        let mut holds_enum = vec![false; total]; // unmetered: charged above
        let mut enum_work = Vec::new();
        for enum_idx in self.meter.each(0..enum_count) {
            let node = shape_count.saturating_add(enum_idx);
            if let Some(slot) = holds_enum.get_mut(node) {
                *slot = true;
            }
            enum_work.push(node);
        }
        let mut holds = vec![false; total]; // unmetered: charged above
        let mut entry_work = Vec::new();
        for (index, shape) in self.meter.each(self.shapes.iter().enumerate()) {
            for field in self.meter.each(&shape.fields) {
                let mut edges = Vec::new();
                nominal_types_in(&field.ty, field.span, shape_count, &mut edges);
                for edge in self.meter.each(edges) {
                    if let Some(slot) = within.get_mut(edge.to) {
                        slot.push(index);
                    }
                }
                if self.table.is_some() && holds_entry(&field.ty) && holds.get(index) == Some(&false) {
                    if let Some(slot) = holds.get_mut(index) {
                        *slot = true;
                    }
                    entry_work.push(index);
                }
            }
        }
        for (enum_idx, decl) in self.meter.each(self.tagged_enums.iter().enumerate()) {
            let node = shape_count.saturating_add(enum_idx);
            for variant in self.meter.each(&decl.variants) {
                for field in self.meter.each(&variant.fields) {
                    let mut edges = Vec::new();
                    nominal_types_in(&field.ty, field.span, shape_count, &mut edges);
                    for edge in self.meter.each(edges) {
                        if let Some(slot) = within.get_mut(edge.to) {
                            slot.push(node);
                        }
                    }
                    if self.table.is_some() && holds_entry(&field.ty) && holds.get(node) == Some(&false) {
                        if let Some(slot) = holds.get_mut(node) {
                            *slot = true;
                        }
                        entry_work.push(node);
                    }
                }
            }
        }
        while let Some(held) = enum_work.pop() {
            self.meter.charge(1);
            for &outer in self.meter.each(within.get(held).map(Vec::as_slice).unwrap_or_default()) {
                if let Some(slot) = holds_enum.get_mut(outer) {
                    if !*slot {
                        *slot = true;
                        enum_work.push(outer);
                    }
                }
            }
        }
        holds_enum.truncate(shape_count);
        self.shape_tagged_enums = holds_enum;

        if self.table.is_none() {
            self.shape_entries = Vec::new();
            self.tagged_enum_entries = Vec::new();
            return;
        }
        while let Some(held) = entry_work.pop() {
            self.meter.charge(1);
            for &outer in self.meter.each(within.get(held).map(Vec::as_slice).unwrap_or_default()) {
                if let Some(slot) = holds.get_mut(outer) {
                    if !*slot {
                        *slot = true;
                        entry_work.push(outer);
                    }
                }
            }
        }
        let enum_entries = holds.split_off(shape_count.min(holds.len()));
        self.shape_entries = holds;
        self.tagged_enum_entries = enum_entries;
        for shape in self.meter.each(0..shape_count) {
            let Some(info) = self.shapes.get(shape) else { continue };
            let file = info.file;
            let mut found = Vec::new();
            for (field, syntax) in self.meter.each(info.fields.iter().zip(&info.syntax.fields)) {
                self.entry_mapped(&field.ty, Some(&syntax.is), syntax.is.span, false, &mut found);
            }
            for at in self.meter.each(found) {
                self.handed_refused(file, at, false, Handed::Held);
            }
        }
        for enum_idx in self.meter.each(0..enum_count) {
            let Some(info) = self.tagged_enums.get(enum_idx) else { continue };
            let file = info.file;
            let mut found = Vec::new();
            for variant in self.meter.each(&info.variants) {
                for (field, syntax) in self.meter.each(variant.fields.iter().zip(&variant.syntax.fields)) {
                    if self.holds_entry(&field.ty) && !holds_entry(&field.ty) {
                        found.push(syntax.is.span);
                    }
                }
            }
            for at in self.meter.each(found) {
                self.handed_refused(file, at, false, Handed::Held);
            }
        }
    }

    /// Where `syntax`, written as `ty` in a shape's field and marked at
    /// `mark` ([`held_mark`]), holds a shape that holds an entry as a
    /// map's value (`held`), or inside one (including through `type` aliases).
    fn entry_mapped(&self, ty: &Ty, syntax: Option<&syn::Type>, mark: Span, held: bool, found: &mut Vec<Span>) {
        if !self.meter.charge(1) {
            return;
        }
        match (ty, syntax.map(|node| &node.kind)) {
            (Ty::Shape(ShapeId(shape)), _) if held && self.shape_entries.get(*shape).copied().unwrap_or(false) => found.push(mark),
            (Ty::List(inner), Some(syn::TypeKind::List(written))) | (Ty::Optional(inner), Some(syn::TypeKind::Optional(written))) => {
                if let Some(outer) = syntax {
                    self.entry_mapped(inner, Some(written), held_mark(outer, mark, written), held, found);
                }
            }
            (Ty::Map { value, .. }, Some(syn::TypeKind::Map { value: written, .. })) => {
                if let Some(outer) = syntax {
                    self.entry_mapped(value, Some(written), held_mark(outer, mark, written), true, found);
                }
            }
            (Ty::List(inner) | Ty::Optional(inner), _) => self.entry_mapped(inner, None, mark, held, found),
            (Ty::Map { value, .. }, _) => self.entry_mapped(value, None, mark, true, found),
            _ => {}
        }
    }

    // ---- Functions and facts ----------------------------------------------

    /// Phase 5a: the calls among functions, then each function's body.
    ///
    /// A body is worked out where it is read, so what it reads is read
    /// there. The calls are found in the bodies as written, before any is
    /// typed, so that a function that reaches itself is refused once, at
    /// the call that closes the loop, and each body is checked after the
    /// bodies it calls.
    fn bodies(&mut self) {
        let count = self.functions.len();
        self.meter.charge(count);
        let mut edges: Vec<Vec<Edge>> = vec![Vec::new(); count]; // unmetered: charged above, a slot for each function
        for function in self.meter.each(0..count) {
            let Some(info) = self.functions.get(function) else { continue };
            let body = &info.syntax.body;
            let cx = self.function_cx(function);
            let mut calls = Vec::new();
            calls_in(self.meter, body, &mut calls);
            for (name, at) in self.meter.each(calls) {
                let Found::Item(Item::Function(callee)) = self.find(&cx, name, Space::Value) else { continue };
                if let Some(out) = edges.get_mut(function) {
                    out.push(Edge { to: callee, at });
                }
            }
        }
        let walked = graph::walk(&edges, self.meter);
        for (from, edge) in self.meter.each(walked.loops) {
            let Some(file) = self.functions.get(from).map(|function| function.file) else { continue };
            let message = "this call reaches the function it is written in".to_string();
            self.refuse(file, edge.at, ids::FN_RECURSIVE, message, ids::FN_RECURSIVE.remedy());
        }
        for function in self.meter.each(0..count) {
            let Some(info) = self.functions.get(function) else { continue };
            let body = &info.syntax.body;
            let returns = info.returns.clone();
            let expected = Expected::declared(Set::Returns, info.file, &info.syntax.name);
            let mut cx = self.function_cx(function);
            let value = self.value(&mut cx, body, &returns, expected);
            if let Some(info) = self.functions.get_mut(function) {
                info.body = Some(value);
            }
        }
    }

    /// What a function's body is checked in: its parameters, each bound to
    /// its place in the signature.
    fn function_cx(&self, function: usize) -> Cx<'a> {
        let mut cx = self.cx(Site::Function(function));
        let Some(info) = self.functions.get(function) else { return cx };
        cx.local_types = self.meter.each(info.signature.parameters.iter()).map(|field| field.ty.clone()).collect();
        for parameter in self.meter.each(&info.syntax.parameters) {
            let name = parameter.name.text.as_str();
            if let Some(&index) = info.signature.by_name.get(name) {
                cx.locals.entry(name).or_insert(index);
            }
        }
        cx
    }

    /// Phase 5b: every fact, each after the facts it reads.
    fn facts(&mut self) {
        let mut edges: Vec<Vec<Edge>> = Vec::new();
        for fact in self.meter.each(&self.facts) {
            let mut read = Vec::new();
            names_read(self.meter, &fact.syntax.value, &mut read);
            let cx = self.cx(Site::File(fact.file));
            let out = self
                .meter
                .each(read)
                .filter_map(|(name, at)| match self.find(&cx, name, Space::Value) {
                    Found::Item(Item::Fact(to)) => Some(Edge { to, at }),
                    _ => None,
                })
                .collect();
            edges.push(out);
        }
        let walked = graph::walk(&edges, self.meter);
        for (from, edge) in self.meter.each(walked.loops) {
            let Some(fact) = self.facts.get(from) else { continue };
            let (file, name) = (fact.file, fact.syntax.name.text.clone());
            let message = format!("`{name}` reads itself through this");
            self.refuse(file, edge.at, ids::FACT_CYCLE, message, ids::FACT_CYCLE.remedy());
        }
        for &fact in self.meter.each(&walked.order) {
            let Some(info) = self.facts.get(fact) else { continue };
            let (file, syntax) = (info.file, info.syntax);
            let mut cx = self.cx(Site::File(file));
            cx.in_derive = true;
            self.current_fact = Some(fact);
            let value = self.expr(&mut cx, &syntax.value, None);
            self.current_fact = None;
            if let Some(info) = self.facts.get_mut(fact) {
                info.ty = Some(value.ty.clone());
                info.server = cx.server;
                info.value = Some(value);
            }
        }
        self.fact_order = walked.order;
    }

    /// Phase 5c: each component's states, in the order written, then its
    /// derives, each after the derives it reads. A state starts from what
    /// is fixed when the plan is made, and in a component that is not the
    /// root from its props too, so no start reads a state or a derive.
    ///
    /// The root's resources that ask a source take their places among the
    /// derives: a resource's `when` and arguments come after the derives
    /// and resources they read, and a derive that reads a resource after
    /// it. A loop through a resource is refused; a loop of derives alone is
    /// refused first, as before.
    fn starts_and_derives(&mut self) {
        for component in self.meter.each(0..self.components.len()) {
            let Some(info) = self.components.get(component) else { continue };
            let file = info.file;
            let states = info.state_syntax.clone();
            let derives = info.derive_syntax.clone();
            let asked = if component == self.root { info.read_syntax.clone() } else { Vec::new() };
            let mut order = Vec::new();
            for (index, state) in self.meter.each(states.iter().enumerate()) {
                self.state_value(component, index, state);
                order.push(out::Value::State(index));
            }
            let cx = self.cx(Site::Component(component));
            // The derives are the first nodes, then the resources.
            let count = derives.len();
            let edges_of = |this: &Self, read: Vec<(&str, Span)>| -> (Vec<Edge>, Vec<Edge>) {
                let mut derived = Vec::new();
                let mut resources = Vec::new();
                for (name, at) in this.meter.each(read) {
                    match this.find(&cx, name, Space::Value) {
                        Found::Member(Member::Derive(to)) => derived.push(Edge { to, at }),
                        Found::Member(Member::Read(to)) if to < asked.len() => {
                            resources.push(Edge { to: count.saturating_add(to), at });
                        }
                        _ => {}
                    }
                }
                (derived, resources)
            };
            // The derives' edges among themselves, and with no resources
            // nothing more is walked.
            let mut edges: Vec<Vec<Edge>> = Vec::new();
            let mut through: Vec<Vec<Edge>> = Vec::new();
            for derive in self.meter.each(&derives) {
                let mut read = Vec::new();
                names_read(self.meter, &derive.value, &mut read);
                let (derived, resources) = edges_of(self, read);
                if !asked.is_empty() {
                    through.push(self.meter.each(derived.iter().copied().chain(resources)).collect());
                }
                edges.push(derived);
            }
            if !asked.is_empty() {
                for resource in self.meter.each(&asked) {
                    let mut read = Vec::new();
                    names_read(self.meter, &resource.call, &mut read);
                    if let Some(when) = &resource.when {
                        names_read(self.meter, when, &mut read);
                    }
                    let (derived, resources) = edges_of(self, read);
                    through.push(self.meter.each(derived.into_iter().chain(resources)).collect());
                }
            }
            let mut walked = graph::walk(&edges, self.meter);
            let loops = core::mem::take(&mut walked.loops);
            let derives_loop = !loops.is_empty();
            for (from, edge) in self.meter.each(loops) {
                let name = derives.get(from).map_or("", |derive| derive.name.text.as_str());
                let message = format!("`{name}` reads itself through this");
                self.refuse(file, edge.at, ids::DERIVE_CYCLE, message, ids::DERIVE_CYCLE.remedy());
            }
            // With the derives in order among themselves, the resources
            // take their places; a loop now runs through a resource.
            let walked = if asked.is_empty() || derives_loop { walked } else { graph::walk(&through, self.meter) };
            if !asked.is_empty() && !derives_loop {
                for &(from, edge) in self.meter.each(&walked.loops) {
                    let name = match from.checked_sub(count) {
                        Some(resource) => asked.get(resource).map_or("", |resource| resource.name.text.as_str()),
                        None => derives.get(from).map_or("", |derive| derive.name.text.as_str()),
                    };
                    let message = format!("`{name}` reads itself through this, and a resource's `when` and arguments are worked out before anything that reads the resource");
                    self.refuse(file, edge.at, ids::RESOURCE_CYCLE, message, ids::RESOURCE_CYCLE.remedy());
                }
            }
            for &index in self.meter.each(&walked.order) {
                if let Some(syntax) = derives.get(index) {
                    if component != self.root {
                        self.current_derive = Some((component, index));
                    }
                    self.derive_value(component, index, syntax);
                    self.current_derive = None;
                    order.push(out::Value::Derive(index));
                } else if index.checked_sub(count).is_some_and(|resource| resource < asked.len()) {
                    self.read_bodies(component, index.saturating_sub(count));
                    order.push(out::Value::Read(index.saturating_sub(count)));
                }
            }
            if let Some(info) = self.components.get_mut(component) {
                info.value_order = order;
            }
        }
    }

    fn state_value(&mut self, component: usize, index: usize, state: &'a syn::State) {
        let Some(info) = self.components.get(component) else { return };
        let file = info.file;
        let root = info.root;
        let declared = info.state_declared.get(index).cloned().flatten();
        let mut cx = self.cx(Site::Component(component));
        let value = match &declared {
            Some(Ty::Router) if self.is_router_state(component, index) => self.router_start(state),
            Some(ty) => self.value_used(&mut cx, &state.value, ty, Use::Kept, Expected::declared(Set::State, file, &state.name)),
            None => self.used(&mut cx, &state.value, None, Use::Kept),
        };
        if let Some(at) = self.unfixed(&value, !root) {
            let message = if root {
                "a state of the root starts from what is fixed when the plan is made, and this reads something that changes"
            } else {
                "a component's state starts from its props and what is fixed when the plan is made, and this reads something that changes"
            };
            self.refuse(file, at, ids::STATE_START_NOT_FIXED, message.to_string(), ids::STATE_START_NOT_FIXED.remedy());
        }
        let ty = declared.unwrap_or_else(|| value.ty.clone());
        // What is showing is not saved: a router or an entry in a state of
        // the root marked `persist`.
        if let (true, Some(&at)) = (root, state.persist.first()) {
            if let Some(router) = self.unsaveable(&ty) {
                self.handed_refused(file, at, router, Handed::Persist);
            }
        }
        if let Some(info) = self.components.get_mut(component) {
            if let Some(slot) = info.state_types.get_mut(index) {
                *slot = Some(ty);
            }
            if info.state_values.len() <= index {
                // States are typed in the order written, so this grows the
                // list by one.
                self.meter.charge(index.saturating_add(1).saturating_sub(info.state_values.len()));
                info.state_values.resize(index.saturating_add(1), None);
            }
            if let Some(slot) = info.state_values.get_mut(index) {
                *slot = Some(value);
            }
        }
    }

    fn derive_value(&mut self, component: usize, index: usize, derive: &'a syn::Derive) {
        if self.components.get(component).is_none() {
            return;
        }
        let mut cx = self.cx(Site::Component(component));
        cx.in_derive = true;
        let value = self.used(&mut cx, &derive.value, None, Use::Kept);
        if let Some(info) = self.components.get_mut(component) {
            if info.derive_types.len() <= index {
                let grown = index.saturating_add(1);
                self.meter.charge(grown.saturating_sub(info.derive_types.len()).saturating_mul(3));
                info.derive_types.resize(grown, None);
                info.derive_values.resize(grown, None);
                info.derive_server.resize(grown, false);
            }
            if let Some(slot) = info.derive_types.get_mut(index) {
                *slot = Some(value.ty.clone());
            }
            if let Some(slot) = info.derive_server.get_mut(index) {
                *slot = cx.server;
            }
            if let Some(slot) = info.derive_values.get_mut(index) {
                *slot = Some(value);
            }
        }
    }

    // ---- Independent server-read advisories (#10) --------------------------

    /// Analyzes non-media `send ... needs server` and `source ... needs server`
    /// step bodies after publish-time media classification, then deterministically
    /// sorts all collected advisories (both operations and server bodies).
    fn collect_server_read_advisories(&mut self) {
        let mut body_groups: Vec<crate::read_deps::ServerReadGroup> = Vec::new();
        let extern_meta = |ext_idx: usize| -> Option<crate::read_deps::ExternMeta<'_>> {
            let ext = self.externs.get(ext_idx)?;
            let library = self
                .files
                .get(ext.file)
                .filter(|f| f.is_library())
                .map(|f| f.path);
            Some(crate::read_deps::ExternMeta {
                name: ext.syntax.name.text.as_str(),
                library,
                source: ext.source,
                needs: ext.needs.as_ref(),
            })
        };
        for body in self.meter.each(&self.bodies) {
            if self.media_only_steps.contains(&body.of) {
                continue;
            }
            let Some(checked) = body.checked.as_ref() else {
                continue;
            };
            let file_path = self.files.get(body.file).map_or("", |f| f.path);
            let container_kind = match body.of {
                StepsOf::Send(_) => crate::read_deps::ServerReadContainerKind::ServerSend,
                StepsOf::Extern(ext) => {
                    if self.externs.get(ext.0).is_some_and(|e| e.source) {
                        crate::read_deps::ServerReadContainerKind::ServerSource
                    } else {
                        crate::read_deps::ServerReadContainerKind::ServerSend
                    }
                }
            };
            let groups = crate::read_deps::analyze_server_steps(
                file_path,
                container_kind,
                body.syntax.name.text.as_str(),
                checked,
                &extern_meta,
                self.meter,
            );
            body_groups.extend(self.meter.each(groups));
        }
        self.server_read_advisories.extend(self.meter.each(body_groups));
        crate::read_deps::sort_groups(&mut self.server_read_advisories);
    }

    // ---- The checked program ----------------------------------------------

    /// The checked program, which read `bytes` bytes of files.
    fn assemble(mut self, bytes: usize) -> Checked {
        self.meter.charge(self.redundant_somes.len());
        self.redundant_somes.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then_with(|| a.call_span.start.cmp(&b.call_span.start))
                .then_with(|| a.call_span.end.cmp(&b.call_span.end))
        });
        self.redundant_somes.dedup_by(|a, b| a.file == b.file && a.call_span == b.call_span);
        self.collect_symbol_defs();
        let symbols = self.symbol_refs.take().map(|refs| (*refs).into_index());
        let meter = self.meter;
        let fonts: Vec<(String, Vec<out::FaceFile>)> = meter
            .each(&self.fonts)
            .map(|info| {
                let name = info.syntax.name.text.clone();
                meter.charge(name.len());
                let faces: Vec<out::FaceFile> = meter
                    .each(&info.faces)
                    .filter(|f| !f.too_large)
                    .map(|f| {
                        meter.charge(f.path.len());
                        out::FaceFile {
                            weights: f.weights,
                            italic: f.italic,
                            path: Some(f.path.to_owned()),
                        }
                    })
                    .collect();
                (name, faces)
            })
            .collect();
        let probe_styles: Vec<out::ProbeStyle> = meter
            .each(self.styles.iter())
            .map(|info| {
                let (text, lines) = self
                    .files
                    .get(info.file)
                    .map_or(("", &[][..]), |f| (f.text, f.lines));
                let pos_offset = |pos: syn::Pos| -> Option<usize> {
                    let line_start = *lines.get(pos.line.checked_sub(1)? as usize)?;
                    let rest = text.get(line_start..)?;
                    let col = pos.column.checked_sub(1)? as usize;
                    let rel = rest
                        .char_indices() // unmetered: bounded single-line column lookup charged below
                        .nth(col)
                        .map_or(rest.len(), |(idx, _)| idx);
                    meter.charge(rel);
                    Some(line_start.saturating_add(rel))
                };
                let body = match (pos_offset(info.syntax.span.start), pos_offset(info.syntax.span.end)) {
                    (Some(start), Some(end)) if start <= end => text
                        .get(start..end)
                        .and_then(|slice| slice.find('\n').map(|nl| slice[nl..].to_owned()))
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                meter.charge(body.len());
                let owner_scope = self.files.get(info.file).map(|f| match f.package {
                    Some(pkg) => format!("pkg:{pkg}"),
                    None => format!("file:{}", info.file),
                });
                out::ProbeStyle { body, base: info.base, owner_scope }
            })
            .collect();
        let theme_visible_files: Vec<FileId> = meter
            .each(0..self.files.len())
            .filter(|&fi| {
                self.files.get(fi).is_some_and(|info| !info.is_library())
                    && self.theme_visible_in(fi)
            })
            .map(FileId)
            .collect();
        let mut files = Vec::new();
        let mut shape_in_files: Vec<Vec<FileId>> = meter.each(0..self.shapes.len()).map(|_| Vec::new()).collect();
        let mut enum_in_files: Vec<Vec<FileId>> = meter.each(0..self.tagged_enums.len()).map(|_| Vec::new()).collect();
        let mut file_styles: Vec<Vec<(String, usize)>> = Vec::new();
        for (file_index, info) in meter.each(self.files.into_iter().enumerate()) {
            let is_lib = info.is_library();
            files.push(out::SourceFile { path: info.path.to_string(), shipped: info.shipped, external: info.external, handed: info.handed });
            if is_lib {
                file_styles.push(Vec::new());
                continue;
            }
            let fid = FileId(file_index);
            let mut styles_here: Vec<(String, usize)> = Vec::new();
            meter.charge(info.scope.len());
            for (local_name, item) in meter.each(info.scope.into_sorted_by(|a, b| a.0.cmp(b.0))) {
                match item {
                    Item::Shape(shape_idx) => {
                        if let Some(slot) = shape_in_files.get_mut(shape_idx)
                            && slot.last() != Some(&fid)
                        {
                            slot.push(fid);
                        }
                    }
                    Item::TaggedEnum(enum_idx) => {
                        if let Some(slot) = enum_in_files.get_mut(enum_idx)
                            && slot.last() != Some(&fid)
                        {
                            slot.push(fid);
                        }
                    }
                    Item::Style(style_idx) => {
                        meter.charge(local_name.len());
                        styles_here.push((local_name.to_owned(), style_idx));
                    }
                    _ => {}
                }
            }
            file_styles.push(styles_here);
        }
        let enums = meter.each(self.enums).map(|info| out::EnumDecl { values: info.members, set: info.set }).collect();
        let sets = meter.each(self.sets).map(|info| out::EnumSet { values: info.members, positions: info.values }).collect();
        let shape_entries = self.shape_entries;
        let shape_depths = self.shape_depths;
        let tagged_enum_entries = self.tagged_enum_entries;
        let tagged_enum_depths = self.tagged_enum_depths;
        let shapes = meter
            .each(self.shapes.into_iter().enumerate())
            .map(|(index, info)| {
                let defaulted_fields = meter
                    .each(info.fields.iter().enumerate())
                    .filter_map(|(f_idx, field)| {
                        info.defaults
                            .get(f_idx)
                            .is_some_and(Option::is_some)
                            .then(|| field.name.text.clone())
                    })
                    .collect();
                out::ShapeDecl {
                    file: FileId(info.file),
                    span: info.syntax.span,
                    name: info.syntax.name.clone(),
                    label: info.label,
                    fields: info.fields,
                    defaulted_fields,
                    holds_entry: shape_entries.get(index).copied().unwrap_or(false),
                    depth: shape_depths.get(index).copied().unwrap_or(1),
                    in_files: shape_in_files.get_mut(index).map(std::mem::take).unwrap_or_default(),
                }
            })
            .collect();
        let tagged_enums = meter
            .each(self.tagged_enums.into_iter().enumerate())
            .map(|(index, info)| {
                let variants = meter
                    .each(info.variants)
                    .map(|variant| out::VariantDecl {
                        span: variant.syntax.span,
                        name: variant.syntax.name.clone(),
                        fields: variant.fields,
                    })
                    .collect();
                out::TaggedEnumDecl {
                    file: FileId(info.file),
                    span: info.syntax.span,
                    name: info.syntax.name.clone(),
                    variants,
                    holds_entry: tagged_enum_entries.get(index).copied().unwrap_or(false),
                    depth: tagged_enum_depths.get(index).copied().unwrap_or(2),
                    in_files: enum_in_files.get_mut(index).map(std::mem::take).unwrap_or_default(),
                }
            })
            .collect();
        let resources = meter
            .each(self.resources.into_iter())
            .map(|info| out::ResourceDecl {
                file: FileId(info.file),
                span: info.syntax.span,
                name: info.syntax.name.clone(),
                ty: info.ty.unwrap_or_else(poison),
                from: info.side,
                needs: info.needs,
            })
            .collect();
        let externs = meter
            .each(self.externs.into_iter())
            .map(|info| out::ExternDecl {
                file: FileId(info.file),
                span: info.syntax.span,
                name: info.syntax.name.clone(),
                parameters: info.signature.parameters,
                place: info.place,
                answer: info.answer,
                source: info.source,
                handed: info.handed,
                needs: info.needs,
            })
            .collect();
        let sends = meter
            .each(self.sends.into_iter())
            .map(|info| out::SendDecl {
                file: FileId(info.file),
                span: info.syntax.span,
                name: info.syntax.name.clone(),
                parameters: info.signature.parameters,
                place: info.place,
                handed: info.handed,
                needs: info.needs,
            })
            .collect();
        let functions = meter
            .each(self.functions.into_iter())
            .map(|info| out::FunctionDecl {
                file: FileId(info.file),
                span: info.syntax.span,
                name: info.syntax.name.clone(),
                parameters: info.signature.parameters,
                returns: info.returns,
                body: info.body.unwrap_or_else(|| poisoned(info.syntax.span)),
            })
            .collect();
        let facts = meter
            .each(self.facts.into_iter())
            .map(|info| out::FactDecl {
                file: FileId(info.file),
                span: info.syntax.span,
                name: info.syntax.name.clone(),
                ty: info.ty.unwrap_or_else(poison),
                value: info.value.unwrap_or_else(|| poisoned(info.syntax.value.span)),
                server: info.server,
            })
            .collect();
        let fact_order = meter.each(self.fact_order).map(FactId).collect();
        let components = meter.each(self.components).map(|info| assemble_component(meter, info)).collect();
        // A program with no theme spends nothing on one.
        let token_scopes: Vec<Option<String>> = if self.tokens.is_empty() {
            Vec::new()
        } else {
            meter
                .each(self.tokens.iter())
                .map(|info| match info.visibility {
                    TokenVisibility::Public => None,
                    TokenVisibility::Package(pkg) => Some(format!("pkg:{pkg}")),
                    TokenVisibility::File(owner) => Some(format!("file:{owner}")),
                })
                .collect()
        };
        let tokens = if self.tokens.is_empty() {
            Vec::new()
        } else {
            meter
                .each(self.tokens.iter())
                .map(|info| {
                    let token = info.syntax;
                    meter.charge(token.name.text.len().saturating_add(token.light.text.len()).saturating_add(token.dark.as_ref().map_or(0, |dark| dark.text.len())));
                    out::TokenDecl { name: token.name.clone(), colors: match &token.dark {
                        Some(dark) => out::Colors::new(token.light.text.clone(), dark.text.clone()),
                        None => out::Colors::one(token.light.text.clone()),
                    } }
                })
                .collect()
        };
        if self.matched_extract.len() < self.matched.len() {
            meter.charge(self.matched.len().saturating_sub(self.matched_extract.len()));
            self.matched_extract.resize(self.matched.len(), None);
        }
        Checked {
            files,
            root: ComponentId(self.root),
            enums,
            sets,
            shapes,
            tagged_enums,
            resources,
            externs,
            sends,
            functions,
            facts,
            fact_order,
            components,
            tokens,
            needs_server: self.needs_server,
            budget: self.budget,
            targets: self.targets,
            required_capabilities: self.required_capabilities,
            used_library_widgets: meter.each(self.used_library_widgets).collect(),
            operation_unused_needs: self.operation_unused_needs,
            server_read_advisories: self.server_read_advisories,
            redundant_somes: self.redundant_somes,
            compiled_operations: {
                let mut op_pairs: Vec<(primer_plan::OperationDescriptor, primer_plan::OperationProgram)> = Vec::new();
                for info in meter.each(self.operations) {
                    if let (Some(desc), Some(prog)) = (info.descriptor, info.program) {
                        op_pairs.push((desc, prog));
                    }
                }
                op_pairs.sort_by(|(a, _), (b, _)| a.name.cmp(&b.name)); // unmetered: at most MAX_OPERATIONS_PER_BUNDLE
                let mut descriptors = Vec::new();
                let mut programs = Vec::new();
                for (desc, prog) in meter.each(op_pairs) {
                    descriptors.push(desc);
                    programs.push(prog);
                }
                primer_plan::CompiledOperations { descriptors, programs }
            },
            steps: self.bodies.into_iter().filter_map(|body| body.checked.map(std::rc::Rc::unwrap_or_clone)).collect(), // unmetered: one for each send with steps, each charged as it was checked
            call_tests: self.call_tests,
            keyframes: self.keyframes.into_iter().filter_map(|info| info.checked).collect(), // unmetered: one for each block, each charged as it was checked
            haptics: self.haptics.into_iter().filter_map(|info| info.checked).collect(), // unmetered: one for each top-level haptic declaration, each charged as it was checked
            previews: self.previews,
            people: self.people,
            matched: self.matched,
            matched_extract: self.matched_extract,
            media_steps: self.media_steps,
            media_step_places: self.media_step_places,
            used_media_steps: self.used_media_steps,
            media_summary: self.media_summary,
            media_only_steps: self.media_only_steps,
            runtime_folder_pictures: self.runtime_folder_pictures,
            runtime_folder_videos: self.runtime_folder_videos,
            action_audio_assets: self.action_audio_assets,
            runtime_video_poster_steps: self.runtime_video_poster_steps,
            goal: self.goal,
            assets: self
                .assets
                .iter() // unmetered: caller-provided build inventory preserved for editor lowering
                .map(|asset| out::OwnedAsset { path: asset.path.to_owned(), kind: asset.kind, bytes: asset.bytes })
                .collect(),
            drawings: self
                .drawings
                .iter() // unmetered: caller-provided build drawings preserved for editor lowering
                .map(|drawing| out::OwnedDrawing {
                    set: drawing.set.to_owned(),
                    name: drawing.name.to_owned(),
                    width: drawing.width,
                    height: drawing.height,
                    body: drawing.body.to_owned(),
                })
                .collect(),
            probe_styles,
            file_styles,
            theme_visible_files,
            token_scopes,
            fonts,
            symbols,
            bytes,
        }
    }

    /// Checks every top-level `goal` line across all files: at most one,
    /// in the root file, naming a non-empty non-system event with a `within`
    /// limit in whole minutes between 1m and 90d.
    fn check_goals(&mut self, sources: &'a [Source], root_file: usize) {
        let root_path = sources.get(root_file).map_or("", |source| source.path.as_str());
        let root_name = root_path.rsplit('/').next().unwrap_or(root_path);
        let root_shown = if root_name.ends_with(words::SOURCE_EXTENSION) {
            root_name.to_string()
        } else {
            format!("{root_name}{}", words::SOURCE_EXTENSION)
        };
        let mut seen_root = false;
        for (file, source) in self.meter.each(sources.iter().enumerate()) {
            if source.is_library() {
                continue;
            }
            for goal in self.meter.each(&source.file.goals) {
                if source.test_file {
                    let message = format!("a `{}` line belongs at the top of `{root_shown}`, not in a test file", words::GOAL);
                    let fix = Remedy::written(
                        Written::GoalPlaceTestFile,
                        format!("Move this `{}` line to the top of `{root_shown}`.", words::GOAL),
                    );
                    self.refuse(file, goal.span, ids::GOAL_PLACE, message, fix);
                    continue;
                }
                if self.standalone {
                    let message = format!(
                        "a `{}` line requires Nuxie Cloud and is not available in standalone mode",
                        words::GOAL
                    );
                    self.refuse(
                        file,
                        goal.span,
                        ids::STANDALONE_GOAL_REQUIRES_PLATFORM,
                        message,
                        ids::STANDALONE_GOAL_REQUIRES_PLATFORM.remedy(),
                    );
                    continue;
                }
                if file != root_file {
                    let message = format!("a `{}` line belongs at the top of the root file `{root_shown}`, not in this file", words::GOAL);
                    let fix = Remedy::written(
                        Written::GoalPlaceFile,
                        format!("Move this `{}` line to the top of `{root_shown}`.", words::GOAL),
                    );
                    self.refuse(file, goal.span, ids::GOAL_PLACE, message, fix);
                    continue;
                }
                if seen_root {
                    let message = format!("this Experience already has a `{}` line, and it may have at most one", words::GOAL);
                    let fix = Remedy::written(
                        Written::GoalPlaceSecond,
                        format!("Keep one `{}` line at the top of `{root_shown}` and remove this second one.", words::GOAL),
                    );
                    self.refuse(file, goal.span, ids::GOAL_PLACE, message, fix);
                    continue;
                }
                seen_root = true;
                let event = match &goal.target {
                    syn::GoalTarget::Segment(at) => {
                        let message = "segment goals are not supported: a goal measures an event".to_string();
                        self.refuse(file, *at, ids::GOAL_SEGMENT, message, ids::GOAL_SEGMENT.remedy());
                        continue;
                    }
                    syn::GoalTarget::Call(at) => {
                        let message = format!(
                            "`{}(...)` was removed: write `{} \"$purchase_completed\" {} 14d` at the top of the root file instead",
                            words::GOAL,
                            words::GOAL,
                            words::WITHIN
                        );
                        self.refuse(file, *at, ids::GOAL_REMOVED, message, ids::GOAL_REMOVED.remedy());
                        continue;
                    }
                    syn::GoalTarget::Event(text) => text,
                };
                let mut ok = true;
                let trimmed = trim_goal_event(&event.text);
                if trimmed.is_empty() {
                    let message = "the goal's event name is empty".to_string();
                    self.refuse(file, event.span, ids::GOAL_EVENT, message, ids::GOAL_EVENT.remedy());
                    ok = false;
                } else if trimmed != event.text.as_str() {
                    let message = "the goal's event name cannot have leading or trailing whitespace".to_string();
                    self.refuse(file, event.span, ids::GOAL_EVENT, message, ids::GOAL_EVENT.remedy());
                    ok = false;
                } else if event.text.encode_utf16().count() > MAX_GOAL_EVENT_NAME_UTF16_LEN {
                    let message = format!(
                        "the goal's event name is too long (at most {MAX_GOAL_EVENT_NAME_UTF16_LEN} characters)"
                    );
                    self.refuse(file, event.span, ids::GOAL_EVENT, message, ids::GOAL_EVENT.remedy());
                    ok = false;
                } else if is_system_goal_event(&event.text) {
                    let message = format!(
                        "`{}` is an internal lifecycle event that Nuxie writes for itself and cannot be used as a goal",
                        event.text
                    );
                    self.refuse(file, event.span, ids::GOAL_SYSTEM_EVENT, message, ids::GOAL_SYSTEM_EVENT.remedy());
                    ok = false;
                } else if event.text.starts_with('$') && !SUPPORTED_SYSTEM_GOAL_EVENTS.contains(&event.text.as_str()) {
                    let message = format!(
                        "`{}` is not a supported system event for a goal",
                        event.text
                    );
                    self.refuse(file, event.span, ids::GOAL_SYSTEM_EVENT, message, ids::GOAL_SYSTEM_EVENT.remedy());
                    ok = false;
                }
                let within_ms = match &goal.within {
                    None => {
                        let message = format!(
                            "this `{}` line has no `{}` time limit",
                            words::GOAL,
                            words::WITHIN
                        );
                        self.refuse(file, goal.span, ids::GOAL_WITHIN, message, ids::GOAL_WITHIN.remedy());
                        ok = false;
                        None
                    }
                    Some(limit) => match &limit.kind {
                        syn::GoalLimitKind::Missing => {
                            let message = format!(
                                "write `{}` and a duration after the event name, as `{} \"{}\" {} 14d`",
                                words::WITHIN,
                                words::GOAL,
                                if event.text.is_empty() { "$purchase_completed" } else { event.text.as_str() },
                                words::WITHIN
                            );
                            self.refuse(file, limit.span, ids::GOAL_WITHIN, message, ids::GOAL_WITHIN.remedy());
                            ok = false;
                            None
                        }
                        syn::GoalLimitKind::Negative => {
                            let message = "a goal's time limit must be greater than zero and at most 90 days".to_string();
                            self.refuse(file, limit.span, ids::GOAL_LIMIT, message, ids::GOAL_LIMIT.remedy());
                            ok = false;
                            None
                        }
                        syn::GoalLimitKind::Time { value, unit } => {
                            let factor = match unit {
                                syn::Unit::Milliseconds => 1.0,
                                syn::Unit::Seconds => 1_000.0,
                                syn::Unit::Minutes => 60_000.0,
                                syn::Unit::Hours => 3_600_000.0,
                                syn::Unit::Days => 86_400_000.0,
                            };
                            let ms = *value * factor;
                            if !ms.is_finite() || ms <= 0.0 || ms > primer_plan::limits::MAX_GOAL_WITHIN_MS as f64 {
                                let message = "a goal's time limit must be greater than zero and at most 90 days".to_string();
                                self.refuse(file, limit.span, ids::GOAL_LIMIT, message, ids::GOAL_LIMIT.remedy());
                                ok = false;
                                None
                            } else {
                                let whole = ms.round();
                                let exact = (ms - whole).abs() < 1e-6;
                                let whole_ms = whole as i64;
                                if whole_ms <= 0 {
                                    let message = "a goal's time limit must be greater than zero and at most 90 days".to_string();
                                    self.refuse(file, limit.span, ids::GOAL_LIMIT, message, ids::GOAL_LIMIT.remedy());
                                    ok = false;
                                    None
                                } else if !exact || whole_ms.checked_rem(60_000) != Some(0) {
                                    let message = "a goal's time limit must be a whole number of minutes".to_string();
                                    self.refuse(file, limit.span, ids::GOAL_MINUTE, message, ids::GOAL_MINUTE.remedy());
                                    ok = false;
                                    None
                                } else {
                                    Some(whole_ms)
                                }
                            }
                        }
                        syn::GoalLimitKind::Duration(d) => {
                            let factor: i64 = match d.unit {
                                syn::Unit::Milliseconds => 1,
                                syn::Unit::Seconds => 1_000,
                                syn::Unit::Minutes => 60_000,
                                syn::Unit::Hours => 3_600_000,
                                syn::Unit::Days => 86_400_000,
                            };
                            match i64::from(d.count).checked_mul(factor) {
                                None => {
                                    let message = "a goal's time limit must be greater than zero and at most 90 days".to_string();
                                    self.refuse(file, limit.span, ids::GOAL_LIMIT, message, ids::GOAL_LIMIT.remedy());
                                    ok = false;
                                    None
                                }
                                Some(ms) if ms <= 0 || ms > primer_plan::limits::MAX_GOAL_WITHIN_MS => {
                                    let message = if ms <= 0 {
                                        format!("`{}` is zero: a goal's time limit must be greater than zero and at most 90 days", d.written())
                                    } else {
                                        format!("`{}` is over 90 days: a goal's time limit is at most 90 days", d.written())
                                    };
                                    self.refuse(file, limit.span, ids::GOAL_LIMIT, message, ids::GOAL_LIMIT.remedy());
                                    ok = false;
                                    None
                                }
                                Some(ms) if ms.checked_rem(60_000) != Some(0) => {
                                    let message = format!("`{}` is not a whole number of minutes", d.written());
                                    self.refuse(file, limit.span, ids::GOAL_MINUTE, message, ids::GOAL_MINUTE.remedy());
                                    ok = false;
                                    None
                                }
                                Some(ms) => Some(ms),
                            }
                        }
                    },
                };
                if ok && let Some(within_ms) = within_ms {
                    self.goal = Some(out::GoalDecl { span: goal.span, event: event.text.clone(), within_ms });
                }
            }
        }
    }
}

/// Maximum UTF-16 length of a goal event name, matching `ExperiencePolicySchema`'s
/// 128-character `Identifier` limit.
const MAX_GOAL_EVENT_NAME_UTF16_LEN: usize = 128;

/// SDK/runtime `$`-prefixed system events accepted as Experience goal evidence
/// (mirrors `JOURNEY_ROUTE_SYSTEM_EVENT_NAMES` in `journey-event-names.ts`,
/// excluding `$experiment_exposure`, which Nuxie writes for itself and refuses
/// via [`is_system_goal_event`]).
const SUPPORTED_SYSTEM_GOAL_EVENTS: &[&str] = &[
    "$identify",
    "$app_installed",
    "$app_updated",
    "$app_opened",
    "$app_backgrounded",
    "$feature_used",
    "$products_unavailable",
    "$screen_shown",
    "$screen_dismissed",
    "$purchase_completed",
    "$purchase_failed",
    "$purchase_cancelled",
    "$purchase_pending",
    "$purchase_synced",
    "$restore_completed",
    "$restore_failed",
    "$restore_no_purchases",
    "$notifications_enabled",
    "$notifications_denied",
    "$permission_granted",
    "$permission_denied",
    "$tracking_authorized",
    "$tracking_denied",
    "$experience_shown",
    "$experience_dismissed",
    "$experience_errored",
    "$experience_artifact_load_succeeded",
    "$experience_artifact_load_failed",
    "$customer_updated",
    "$app_action_requested",
];

fn trim_goal_event(event: &str) -> &str {
    event.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

/// Whether `event` is an internal lifecycle event that Nuxie writes for itself
/// and therefore cannot be named as an Experience's goal.
fn is_system_goal_event(event: &str) -> bool {
    event == "$experience_started" || event == "$experiment_exposure" || event.starts_with("$journey_leg_")
}

impl Signature<'_> {
    fn empty() -> Self {
        Self { parameters: Vec::new(), written: Vec::new(), by_name: HashMap::new(), required: 0, stated: false }
    }
}

fn assemble_component(meter: &Meter, info: ComponentInfo<'_>) -> out::ComponentDecl {
    let states = meter
        .each(info.state_syntax.iter())
        .enumerate()
        .map(|(index, syntax)| out::StateDecl {
            span: syntax.span,
            name: syntax.name.clone(),
            ty: info.state_types.get(index).cloned().flatten().unwrap_or_else(poison),
            value: info.state_values.get(index).cloned().flatten().unwrap_or_else(|| poisoned(syntax.value.span)),
            persist: info.root && !syntax.persist.is_empty(),
        })
        .collect();
    let derives = meter
        .each(info.derive_syntax.iter())
        .enumerate()
        .map(|(index, syntax)| out::DeriveDecl {
            span: syntax.span,
            name: syntax.name.clone(),
            ty: info.derive_types.get(index).cloned().flatten().unwrap_or_else(poison),
            value: info.derive_values.get(index).cloned().flatten().unwrap_or_else(|| poisoned(syntax.value.span)),
            server: info.derive_server.get(index).copied().unwrap_or(false),
        })
        .collect();
    let actions = meter
        .each(info.action_syntax.iter().zip(info.receives).zip(info.actions))
        .map(|((syntax, receives), work)| {
            let mut effective_core = work.core_needs;
            if work.handing.presents() {
                effective_core.ui = true;
            }
            meter.charge(work.domain_needs.len());
            let needs = effective_core.canonical_names(&work.domain_needs);
            out::ActionDecl {
                span: syntax.span,
                name: syntax.name.clone(),
                receives,
                steps: work.steps,
                writes: meter.each(work.writes).map(|entry| entry.state).collect(),
                home: work.home,
                needs,
            }
        })
        .collect();
    out::ComponentDecl {
        file: FileId(info.file),
        span: info.syntax.span,
        name: info.syntax.name.clone(),
        root: info.root,
        explicitly_exported: info.explicitly_exported,
        transferable: info.syntax.transferable,
        slot: info.slot,
        slots: info.slots,
        uses_has_slot: info.uses_has_slot,
        slot_fill: None,
        slot_uses: Vec::new(),
        props: info.props,
        states,
        derives,
        value_order: info.value_order,
        actions,
        hearings: meter.each(info.hearings).map(|(hearing, ..)| hearing).collect(),
        tasks: info.tasks,
        mutations: info.mutations,
        reads: info.reads,
        view: info.view,
        router: info.router,
        tests: info.tests,
        animator: info.animator,
        host_tags: info.host_tags,
        recording: info.recording,
    }
}

/// An expression standing for what was refused.
fn poisoned(span: Span) -> out::Expr {
    out::Expr { span, ty: poison(), kind: out::ExprKind::Refused }
}

/// What a set of an enum's values is looked up by: a sum of a hash of
/// each member, the same whatever order they are written in. Two sets
/// may share one, so a set found by it is compared member by member
/// ([`Checker::set`]). Each member's text is charged as it is hashed.
fn set_key(meter: &Meter, members: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    meter.each(members).fold(0u64, |sum, member| {
        meter.charge(member.len());
        let mut hasher = std::hash::DefaultHasher::new();
        member.hash(&mut hasher);
        sum.wrapping_add(hasher.finish())
    })
}

/// Where a refusal of `inner`, written inside `outer`, for where it
/// stands is marked, when `outer`'s is marked at `mark`: the one rule
/// every walk down a written type follows. An option is one type however
/// it is written, `T?` or `option<T>`, so what it holds is marked as the
/// whole option written around it; anything else is marked at its own
/// text.
fn held_mark(outer: &syn::Type, mark: Span, inner: &syn::Type) -> Span {
    if matches!(outer.kind, syn::TypeKind::Optional(_)) { mark } else { inner.span }
}

/// Every nominal type (`Shape` at `0..shape_count`, `TaggedEnum` at
/// `shape_count..`) referenced by `ty`, with `at`.
fn nominal_types_in(ty: &Ty, at: Span, shape_count: usize, edges: &mut Vec<Edge>) {
    match ty {
        Ty::Shape(shape) => edges.push(Edge { to: shape.0, at }),
        Ty::TaggedEnum(decl) => edges.push(Edge { to: shape_count.saturating_add(decl.0), at }),
        Ty::List(inner) | Ty::Optional(inner) => nominal_types_in(inner, at, shape_count, edges),
        Ty::Map { value, .. } => nominal_types_in(value, at, shape_count, edges),
        Ty::Action(takes) => {
            for take in takes { // unmetered: an action takes at most one value
                nominal_types_in(take, at, shape_count, edges);
            }
        }
        _ => {}
    }
}

/// Collects every non-discard binder name introduced by `pattern`.
pub(super) fn collect_pattern_binders<'a>(meter: &Meter, pattern: &'a syn::Pattern, out: &mut Vec<&'a str>) {
    if !meter.charge(1) {
        return;
    }
    match pattern {
        syn::Pattern::Some(bound) => {
            if bound.text != "_" {
                out.push(bound.text.as_str());
            }
        }
        syn::Pattern::Variant { binders: Some(binders), .. } => {
            for b in meter.each(binders) {
                if b.text != "_" {
                    out.push(b.text.as_str());
                }
            }
        }
        syn::Pattern::Or(items) => {
            if let Some((_, first)) = items.first() {
                collect_pattern_binders(meter, first, out);
            }
        }
        _ => {}
    }
}

/// Each shape a type holds, as an edge from the field at `at`.
#[allow(dead_code)]
fn shapes_in(ty: &Ty, at: Span, edges: &mut Vec<Edge>) {
    match ty {
        Ty::Shape(shape) => edges.push(Edge { to: shape.0, at }),
        Ty::List(inner) | Ty::Optional(inner) => shapes_in(inner, at, edges),
        Ty::Map { value, .. } => shapes_in(value, at, edges),
        Ty::Action(takes) => {
            for take in takes { // unmetered: an action takes at most one value
                shapes_in(take, at, edges);
            }
        }
        _ => {}
    }
}

/// Returns `true` if `expr` nests strictly deeper than `max_depth` levels.
/// Walked iteratively so even over-deep expressions cannot overflow the stack.
fn expr_depth_exceeds(meter: &Meter, expr: &out::Expr, max_depth: usize) -> bool {
    let mut stack: Vec<(&out::Expr, usize)> = vec![(expr, 0)];
    while let Some((cur, depth)) = stack.pop() {
        if !meter.charge(1) {
            return false;
        }
        if depth > max_depth {
            return true;
        }
        let next = depth.saturating_add(1);
        cur.each_part(&mut |child| stack.push((child, next)));
    }
    false
}

/// Every name an expression calls, and where the call is written.
fn calls_in<'a>(meter: &Meter, expr: &'a syn::Expr, out: &mut Vec<(&'a str, Span)>) {
    if !meter.charge(1) {
        return;
    }
    match &expr.kind {
        syn::ExprKind::Call { name, arguments } => {
            out.push((name.text.as_str(), expr.span));
            for argument in meter.each(arguments) {
                calls_in(meter, &argument.value, out);
            }
        }
        syn::ExprKind::Template(parts) => {
            for part in meter.each(parts) {
                if let syn::TemplatePart::Value(value) = part {
                    calls_in(meter, value, out);
                }
            }
        }
        syn::ExprKind::List(items) => {
            for item in meter.each(items) {
                calls_in(meter, item, out);
            }
        }
        syn::ExprKind::Field { of, .. } | syn::ExprKind::Is { value: of, .. } => calls_in(meter, of, out),
        syn::ExprKind::QualifiedCall { target, arguments, .. } => {
            calls_in(meter, target, out);
            for argument in meter.each(arguments) {
                calls_in(meter, &argument.value, out);
            }
        }
        syn::ExprKind::Index { of, index, .. } => {
            calls_in(meter, of, out);
            calls_in(meter, index, out);
        }
        syn::ExprKind::Lambda { value, .. } => calls_in(meter, value, out),
        syn::ExprKind::Not(inner) | syn::ExprKind::Negative(inner) => calls_in(meter, inner, out),
        syn::ExprKind::Binary { left, right, .. } => {
            calls_in(meter, left, out);
            calls_in(meter, right, out);
        }
        syn::ExprKind::If { condition, then, otherwise } => {
            calls_in(meter, condition, out);
            calls_in(meter, then, out);
            calls_in(meter, otherwise, out);
        }
        syn::ExprKind::Match { value, cases, .. } => {
            calls_in(meter, value, out);
            for case in meter.each(cases) {
                calls_in(meter, &case.value, out);
            }
        }
        syn::ExprKind::Name(_)
        | syn::ExprKind::Number(_)
        | syn::ExprKind::Percent(_)
        | syn::ExprKind::Rem(_)
        | syn::ExprKind::Duration { .. }
        | syn::ExprKind::Time { .. }
        | syn::ExprKind::TimeOfDay { .. }
        | syn::ExprKind::Text(_)
        | syn::ExprKind::Color(_)
        | syn::ExprKind::Boolean(_)
        | syn::ExprKind::None => {}
    }
}

/// Every bare name an expression reads, and where: what a fact, a state or
/// a derive may depend on. A called name is not read, nor a field's name,
/// nor a `match` case, nor, inside its case, the name a `case some(v)`
/// gives.
fn names_read<'a>(meter: &Meter, expr: &'a syn::Expr, out: &mut Vec<(&'a str, Span)>) {
    if !meter.charge(1) {
        return;
    }
    match &expr.kind {
        syn::ExprKind::Name(name) => out.push((name.as_str(), expr.span)),
        syn::ExprKind::Template(parts) => {
            for part in meter.each(parts) {
                if let syn::TemplatePart::Value(value) = part {
                    names_read(meter, value, out);
                }
            }
        }
        syn::ExprKind::List(items) => {
            for item in meter.each(items) {
                names_read(meter, item, out);
            }
        }
        syn::ExprKind::Field { of, .. } | syn::ExprKind::Is { value: of, .. } => names_read(meter, of, out),
        syn::ExprKind::QualifiedCall { target, arguments, .. } => {
            names_read(meter, target, out);
            for argument in meter.each(arguments) {
                names_read(meter, &argument.value, out);
            }
        }
        syn::ExprKind::Index { of, index, .. } => {
            names_read(meter, of, out);
            names_read(meter, index, out);
        }
        syn::ExprKind::Call { arguments, .. } => {
            for argument in meter.each(arguments) {
                names_read(meter, &argument.value, out);
            }
        }
        syn::ExprKind::Lambda { receives, value } => {
            let from = out.len();
            names_read(meter, value, out);
            let read = out.split_off(from.min(out.len()));
            out.extend(read.into_iter().filter(|(name, _)| *name != receives.text)); // unmetered: the reads just found, each charged as it was walked
        }
        syn::ExprKind::Not(inner) | syn::ExprKind::Negative(inner) => names_read(meter, inner, out),
        syn::ExprKind::Binary { left, right, .. } => {
            names_read(meter, left, out);
            names_read(meter, right, out);
        }
        syn::ExprKind::If { condition, then, otherwise } => {
            names_read(meter, condition, out);
            names_read(meter, then, out);
            names_read(meter, otherwise, out);
        }
        syn::ExprKind::Match { value, cases, .. } => {
            names_read(meter, value, out);
            for case in meter.each(cases) {
                let from = out.len();
                names_read(meter, &case.value, out);
                let mut bound_names: Vec<&'a str> = Vec::new();
                collect_pattern_binders(meter, &case.pattern, &mut bound_names);
                if !bound_names.is_empty() {
                    let read = out.split_off(from.min(out.len()));
                    out.extend(read.into_iter().filter(|(name, _)| !bound_names.contains(name))); // unmetered: the reads just found, each charged as it was walked
                }
            }
        }
        syn::ExprKind::Number(_)
        | syn::ExprKind::Percent(_)
        | syn::ExprKind::Rem(_)
        | syn::ExprKind::Duration { .. }
        | syn::ExprKind::Time { .. }
        | syn::ExprKind::TimeOfDay { .. }
        | syn::ExprKind::Text(_)
        | syn::ExprKind::Color(_)
        | syn::ExprKind::Boolean(_)
        | syn::ExprKind::None => {}
    }
}

/// The name a read of a value of the type `ty` is given in a message:
/// `Headline` is read as `headline`, `TrialLength` as `trial_length`.
fn read_named_for(ty: &str) -> String {
    // unmetered: a declaration's name, short
    let mut read = String::with_capacity(ty.len().saturating_add(4));
    for (at, c) in ty.char_indices() { // unmetered: a declaration's name, short
        if c.is_uppercase() && at > 0 {
            read.push('_');
        }
        read.extend(c.to_lowercase()); // unmetered: one character's lower case
    }
    read
}

/// The name a message proposes for a shape: the first value of
/// `arguments`, a call's, written in quotes as a word, `log("bought")`
/// giving `Bought`, or else `name`, the declaration's or the read's; its
/// words each capitalized and joined, as `check_username` gives
/// `CheckUsername`. The one place a proposed shape's name is made.
/// The word before `name` in "a `Plan`" or "an `Intake`", by its first
/// letter.
fn a_or_an(name: &str) -> &'static str {
    if name.starts_with(['a', 'e', 'i', 'o', 'u', 'A', 'E', 'I', 'O', 'U']) { "an" } else { "a" }
}

/// The word before a type a message prints ([`Checker::show`]): "an"
/// before an `enum<…>` or an `option<…>` written out, and "a" before any
/// other, as "a `number`" and "a `Plan`".
pub(super) fn article(shown: &str) -> &'static str {
    let opens = |word: &str| shown.strip_prefix(word).is_some_and(|rest| rest.starts_with(words::ENUM_OPEN));
    if opens(words::ENUM) || opens(words::OPTION) { "an" } else { "a" }
}

fn shape_named_for(name: &str, arguments: &[&syn::Argument]) -> String {
    let word = arguments.iter().find_map(|argument| match &argument.value.kind { // unmetered: a call's arguments, each checked beside this
        syn::ExprKind::Text(text) if text.starts_with(|c: char| c.is_ascii_alphabetic()) && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => Some(text.as_str()), // unmetered: a word in quotes, at most a line
        _ => None,
    });
    // unmetered: a declaration's name or a word in quotes, each short
    word.unwrap_or(name)
        .split('_')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars(); // unmetered: its first character is taken
            let first = chars.next().map(|first| first.to_uppercase().collect::<String>()).unwrap_or_default();
            format!("{first}{}", chars.as_str())
        })
        .collect()
}

/// The text at `at` on a line read by [`Checker::line_at`]: none when `at`
/// runs past the line.
fn sliced<'a>(line: &'a str, starts: &[usize], at: Span) -> Option<&'a str> {
    let begin = *starts.get(usize::try_from(at.start.column).ok()?.checked_sub(1)?)?;
    let end = usize::try_from(at.end.column).ok()?.checked_sub(1)?;
    let end = starts.get(end).copied().unwrap_or(line.len());
    line.get(begin..end)
}
