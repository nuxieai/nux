//! A checked program: what [`crate::check`] hands the emitter.
//!
//! Nothing here needs resolving again. Every name is replaced by what it
//! denotes, every expression carries its type, every call says what kind
//! of call it is, and every root action says where it may run. Each
//! declaration is in the order written, and everything keeps the extent it
//! was written at ([`Span`], in the file its declaration names).
//!
//! A declaration is named by its position in its table of [`Checked`]: a
//! [`ShapeId`] is a position in [`Checked::shapes`], and so on. What belongs
//! to one component (a prop, a state, a derive, an action, a route) is
//! named by its position among that component's own.
//!
//! A component's view is here as a tree of elements and `if`s
//! ([`ViewNode`]), and the root's `test` blocks as their steps, each
//! resolved ([`TestDecl`]).

#[allow(unused_imports)]
use crate::syntax::Span;

mod decls;
mod motion;
mod router;
mod style;
mod view;
mod svg;
mod expr;
mod test;

pub use decls::*;
pub use expr::*;
pub use motion::*;
pub(crate) use motion::LAST_FRAME;
pub use router::*;
pub use style::*;
pub use svg::*;
pub use test::*;
pub use view::*;
pub(crate) use view::{Leads, leads};

/// A file of the program: one handed in, or a library the compiler ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub usize);

/// An enum: its set of values, a position in [`Checked::sets`], and the
/// list written at the place that holds it, a position in
/// [`Checked::enums`]. It is one type by its set: two that list the same
/// values in another order compare, hash and order as one, and only the
/// list a message prints and a place's empty value tell them apart.
#[derive(Debug, Clone, Copy)]
pub struct EnumId {
    pub set: usize,
    pub written: usize,
}

impl PartialEq for EnumId {
    fn eq(&self, other: &Self) -> bool {
        self.set == other.set
    }
}

impl Eq for EnumId {}

impl std::hash::Hash for EnumId {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.set.hash(state);
    }
}

impl PartialOrd for EnumId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for EnumId {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.set.cmp(&other.set)
    }
}

/// A position in [`Checked::shapes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShapeId(pub usize);

/// A position in [`Checked::tagged_enums`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TaggedEnumId(pub usize);

/// A position in [`Checked::resources`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResourceId(pub usize);

/// A position in [`Checked::externs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExternId(pub usize);

/// A position in [`Checked::sends`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SendId(pub usize);

/// A position in [`Checked::functions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FunctionId(pub usize);

/// A position in [`Checked::facts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FactId(pub usize);

/// A position in [`Checked::components`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentId(pub usize);

/// A position in [`Checked::tokens`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TokenId(pub usize);

/// One capability listed in an `export operation`'s `needs` clause that no
/// extern call or library resource read inside the operation uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedOperationNeed {
    pub file: FileId,
    pub span: Span,
    pub operation: String,
    pub capability: String,
    pub edit: Option<crate::refusals::Edit>,
}

/// One provably redundant `some(x)` wrapper recorded during checking when
/// [`crate::CheckOptions::collect_redundant_some`] is enabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedundantSome {
    pub file: FileId,
    pub call_span: Span,
    pub inner_span: Span,
    /// `true` when `x` is a lower-precedence expression (such as `? :`, `??`,
    /// binary operators, unary `not`/`-`, `match`, or lambda) whose surrounding
    /// parentheses must be preserved when removing `some`.
    pub needs_parens: bool,
}

/// Style source body + resolved base index + defining scope captured for
/// incremental lowering probes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProbeStyle {
    /// Source lines after the `style <name>[ from <base>]` header line (including leading `\n`).
    pub(crate) body: String,
    /// Resolved base style index in `Checked::probe_styles`, if any.
    pub(crate) base: Option<usize>,
    /// Private token scope (`"pkg:<name>"` or `"file:<idx>"`) of the file that
    /// defined this style, used to isolate per-scope private tokens in probes.
    pub(crate) owner_scope: Option<String>,
}

/// The whole program.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    /// The files handed in, in the order of their paths, then the shipped
    /// libraries the program uses, in the order first used.
    pub files: Vec<SourceFile>,
    /// The program: the first component of the root file.
    pub root: ComponentId,
    /// Each list of an enum's values written, in the order first met.
    pub enums: Vec<EnumDecl>,
    /// Each set of an enum's values: the lists of the same words, in any
    /// order. The checker's own; the plan holds a type for each list
    /// written ([`Checked::enums`]), and none for a set.
    pub sets: Vec<EnumSet>,
    pub shapes: Vec<ShapeDecl>,
    /// Declared closed associated-value enums (`enum Name`), in declaration order.
    pub tagged_enums: Vec<TaggedEnumDecl>,
    pub resources: Vec<ResourceDecl>,
    /// The sends with an answer type, which are sent into a mutation, and
    /// the sources, which a resource of the root asks.
    pub externs: Vec<ExternDecl>,
    /// The sends with no answer type, which are told and never answered.
    pub sends: Vec<SendDecl>,
    pub functions: Vec<FunctionDecl>,
    /// The `derive`s outside any component.
    pub facts: Vec<FactDecl>,
    /// An order of [`Checked::facts`] in which each reads only facts
    /// before it.
    pub fact_order: Vec<FactId>,
    pub components: Vec<ComponentDecl>,
    /// The tokens of the program's `theme`, in the order written: none
    /// when it has no theme. Every file names them.
    pub tokens: Vec<TokenDecl>,
    /// Whether the program ever needs the server, by the rule of the
    /// machine document, section 7: a task's `when` or key reads a fact
    /// only the server works out, or an action a task can run makes a
    /// `send server`.
    pub needs_server: bool,
    /// Structural admission budget under which this program was checked (`CheckOptions::budget`).
    pub budget: primer_plan::AdmissionBudget,
    /// Declared deployment targets from `nux.toml` `[app].targets`
    /// (`CheckOptions::targets`), empty when omitted or unset.
    pub targets: Vec<String>,
    /// Deterministic, deduplicated, sorted capability identifiers statically
    /// derived from all production library externs and resources used by this
    /// program (covering built-in `nux/*` capabilities and `needs` clauses
    /// on external library packages).
    pub required_capabilities: Vec<String>,
    /// Deterministic, deduplicated, sorted tag names of external-library host
    /// widgets (`tag <name> host="..."`) instantiated in production views.
    pub used_library_widgets: Vec<String>,
    /// Compiled bounded `export operation` descriptors and step programs
    /// (`nux.operations.v1`), empty when no operations are declared.
    pub compiled_operations: primer_plan::CompiledOperations,
    /// Unused capabilities declared in `export operation ... needs ...` clauses
    /// (surfaced by warning `operation.unused_need`).
    pub operation_unused_needs: Vec<UnusedOperationNeed>,
    /// Non-blocking structured advisories for maximal contiguous groups of
    /// `>= 2` data-independent server/operation reads (`#10`). Never in
    /// `warnings::ALL` and never automatically reordered.
    pub server_read_advisories: Vec<crate::read_deps::ServerReadGroup>,
    /// Provably redundant `some(x)` wrappers recorded when
    /// [`crate::CheckOptions::collect_redundant_some`] is `true` (`#11`).
    pub redundant_somes: Vec<RedundantSome>,
    /// The steps of each `send server` that has lines beneath it, in the
    /// order the sends are declared: what the server program is written
    /// from ([`StepsDecl`]).
    pub steps: Vec<StepsDecl>,
    /// The tests at the top of files, each of which calls one send's
    /// steps, in path order ([`CallTestDecl`]).
    pub call_tests: Vec<CallTestDecl>,
    /// The `keyframes` blocks of the Experience, in the order declared:
    /// what an element's `animation=` plays ([`Animation::keyframes`]).
    pub keyframes: Vec<KeyframesDecl>,
    /// The top-level `haptic` declarations of the Experience, in the order
    /// declared: preset aliases and reusable multi-pulse patterns.
    pub haptics: Vec<HapticDecl>,
    /// The `preview` blocks of the Experience, in file and source order:
    /// carried only for the editor map and never emitted to a device or
    /// the server.
    pub previews: Vec<PreviewDecl>,
    /// The `person` blocks of the Experience (from the root file), in source
    /// order: carried only for the editor map so Play's "Play as" picker can
    /// walk the Experience as each named person, and never emitted to a device
    /// or the server.
    pub people: Vec<PersonDecl>,
    /// What each view `match` matched, by the id its `case some(v)` gives
    /// its name by ([`Read::Matched`]): none for an id a `match` written in
    /// a value or in lines gives ([`matched_subject`]).
    pub matched: Vec<Option<Expr>>,
    /// Parallel to [`Self::matched`]: `None` for option `case some(v)` unwrap,
    /// or `Some(MatchedExtract)` for a tagged-enum view binder extracting a
    /// payload field from `matched[id]`.
    pub matched_extract: Vec<Option<MatchedExtract>>,
    /// Publish-time media steps discovered by compiling the folder.
    pub media_steps: Vec<crate::media::MediaStep>,
    /// Source `(file, span, root_read_idx)` for each entry in [`Self::media_steps`],
    /// kept 1:1 in lockstep so warnings point to the exact media maker call and
    /// know whether a step belongs to a root `resource` (`Some(read_idx)`) or a
    /// `send server` body (`None`).
    pub(crate) media_step_places: Vec<(FileId, Span, Option<usize>)>,
    /// Indices into [`Self::media_steps`] that are transitively referenced by
    /// reachable production views, shaders, canvases, or 3D scenes.
    pub used_media_steps: std::collections::BTreeSet<usize>,
    /// Summary rows for `nux check`'s media list.
    pub media_summary: Vec<crate::media::MediaSummaryRow>,
    /// `source server` bodies used only at publish time for media assets,
    /// omitted from the server program.
    pub media_only_steps: Vec<StepsOf>,
    /// Folder pictures referenced by production expressions that must stay
    /// bundled in `scene.assets` when an `image <expr>` or `poster=<expr>`
    /// falls back to runtime `ImageAsset` (`UNIV-8327`).
    pub runtime_folder_pictures: Vec<Picture>,
    /// Folder videos referenced by production expressions that must stay
    /// bundled in `scene.assets` when a `video <expr>` falls back to runtime
    /// `VideoAsset` (`UNIV-8051`).
    pub runtime_folder_videos: Vec<VideoAsset>,
    /// Audio asset paths (`AssetKind::Audio` folder files and publish-time
    /// `MediaKind::Audio` addresses) referenced by `nux/audio` `play_audio`
    /// sends in root actions, bundled into `scene.assets` as `SceneAsset::Audio`.
    pub action_audio_assets: Vec<String>,
    /// Indices into `media_steps` of publish-time video steps whose `.poster`
    /// is explicitly reachable through a mixed runtime `image <expr>` or
    /// `video poster=<expr>` expression (for example `custom == "" ? film.poster : custom`),
    /// so their poster dependency stays registered in `scene.assets` even when
    /// the clip currently lacks a retained poster.
    pub runtime_video_poster_steps: std::collections::BTreeSet<usize>,
    /// The program's top-level `goal` line, if one was written.
    pub goal: Option<GoalDecl>,
    /// Build assets handed into `check_in`, preserved for incremental editor
    /// lowering (`Lowering::new_element`).
    pub(crate) assets: Vec<OwnedAsset>,
    /// Build icon drawings handed into `check_in`, preserved for incremental
    /// editor lowering (`Lowering::new_element`).
    pub(crate) drawings: Vec<OwnedDrawing>,
    /// All checked styles (local and external package), indexed by `StyleId`,
    /// preserved for incremental editor lowering probes.
    pub(crate) probe_styles: Vec<ProbeStyle>,
    /// For each file index in `files`, sorted `(local_name, style_id)` style
    /// bindings visible in that file's resolved checker scope.
    pub(crate) file_styles: Vec<Vec<(String, usize)>>,
    /// Non-library files where `tokens` (from the program's `theme`) are visible.
    pub(crate) theme_visible_files: Vec<FileId>,
    /// Parallel to `tokens`: `None` for public merged tokens, or
    /// `Some("pkg:<name>")` / `Some("file:<idx>")` for private tokens scoped to
    /// an unexported package or local file.
    pub(crate) token_scopes: Vec<Option<String>>,
    /// Declared fonts `(name, faces)` preserved so instance-override
    /// specialization can recompute final `FaceDecl` from combined typography.
    pub(crate) fonts: Vec<(String, Vec<FaceFile>)>,
    /// Compiler-backed symbol and reference index populated when
    /// [`crate::CheckOptions::collect_refs`] is `true` (`None` on ordinary compiles).
    pub symbols: Option<crate::refs::SymbolIndex>,
    /// How many bytes the check read: the path and the text of every file
    /// handed in and of every library their `use`s name. The checker's
    /// work budget is worked out from it, and so is the emitter's.
    pub bytes: usize,
}

impl Checked {
    /// Maximum view nesting depth admitted for this program's admission budget.
    pub(crate) const fn max_view_depth(&self) -> u32 {
        primer_plan::PlanLimits::for_budget(self.budget).max_view_depth
    }

    /// Maximum fixed component instances admitted for this program's admission budget.
    pub(crate) const fn max_instances(&self) -> u32 {
        primer_plan::PlanLimits::for_budget(self.budget).max_instances
    }
}

/// Owned copy of a build [`crate::Asset`] preserved on [`Checked`] for
/// incremental editor lowering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnedAsset {
    pub(crate) path: String,
    pub(crate) kind: crate::AssetKind,
    pub(crate) bytes: u64,
}

/// Owned copy of an icon [`crate::Drawing`] preserved on [`Checked`] for
/// incremental editor lowering.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OwnedDrawing {
    pub(crate) set: String,
    pub(crate) name: String,
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) body: String,
}

/// The Experience's goal: one event name and a time limit in whole minutes,
/// up to 90 days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalDecl {
    pub span: Span,
    pub event: String,
    pub within_ms: i64,
}

/// One file.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceFile {
    /// How a `use` names it: no `.pr` at the end.
    pub path: String,
    /// Whether it is a library the compiler ships (`nux/*` or `nuxie/*`).
    pub shipped: bool,
    /// Whether it is an external `.pr` declaration package configured via
    /// `nux.toml` `[dependencies]` or `--lib`.
    pub external: bool,
    /// Its place among the files handed in. A shipped or external library comes
    /// after every file handed in. The checker reads the files in the order of
    /// their paths, whatever order they are handed in; the emitter writes
    /// the components in the order their files were handed in.
    pub handed: usize,
}

impl SourceFile {
    /// Whether this file comes from either a shipped stdlib/platform library
    /// or a configured external `.pr` declaration package.
    pub fn is_library(&self) -> bool {
        self.shipped || self.external
    }
}

impl Checked {
    /// What a read of the case name `id` has every property of, as
    /// [`matched_subject`] says.
    pub fn matched_subject(&self, id: usize) -> Option<&Expr> {
        matched_subject(&self.matched, id)
    }

    /// The values of an enum, in its set's order: a value is its position.
    pub fn members(&self, of: EnumId) -> &[String] {
        self.sets.get(of.set).map_or(&[], |set| set.values.as_slice())
    }

    /// Whether `value` is one of the values of an enum: one hashed lookup,
    /// whatever the set's size. The caller charges the text's length.
    pub fn holds_value(&self, of: EnumId, value: &str) -> bool {
        self.sets.get(of.set).is_some_and(|set| set.positions.contains_key(value))
    }

    /// The values of an enum as the place that holds it writes them.
    pub fn written(&self, of: EnumId) -> &[String] {
        self.enums.get(of.written).map_or(&[], |declared| declared.values.as_slice())
    }

    /// The enum written as `values`, in this order, when the program
    /// writes it.
    pub fn enum_written(&self, values: &[&str]) -> Option<EnumId> {
        let written = self.enums.iter().position(|declared| declared.values == values)?;
        self.enums.get(written).map(|declared| EnumId { set: declared.set, written })
    }
}

impl Checked {
    /// The root's `on` lines as a host sends what it hears ([`primer_plan::Hearing`]):
    /// each event by the name the host sends it by, with the names of its
    /// values in the order it declares them. None when the root is missing.
    pub fn hearings(&self) -> Vec<primer_plan::Hearing> {
        let Some(root) = self.components.get(self.root.0) else { return Vec::new() };
        // unmetered: read after the check, by a host, one for each `on` line
        root.hearings.iter().map(|hearing| primer_plan::Hearing { event: hearing.host.clone(), values: hearing.values.iter().map(|value| value.name.text.clone()).collect() }).collect()
    }

    /// Whether a state of type `ty` may not be saved: it holds a router, or
    /// an entry of the stack or its `params`, inside an optional, a list, a
    /// map or a shape however deep. What is showing is not saved. The
    /// checker decides the same while it checks (`unsaveable` in
    /// `check::router`, for `entry.value` and `router.value`); this reads
    /// that answer from the checked program, so `persist.missing` never
    /// tells an author to write a `persist` those refuse.
    pub fn unsaveable(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Router | Ty::Entry | Ty::Params => true,
            Ty::Shape(shape) => self.shapes.get(shape.0).is_some_and(|shape| shape.holds_entry),
            Ty::TaggedEnum(id) => self.tagged_enums.get(id.0).is_some_and(|decl| decl.holds_entry),
            Ty::Optional(inner) | Ty::List(inner) => self.unsaveable(inner),
            Ty::Map { value, .. } => self.unsaveable(value),
            _ => false,
        }
    }

    /// How deep the deepest value of a type of this program is, counted as
    /// the machine counts a value ([`primer_plan::Value::measure`]): the
    /// count the checker held every type to, at most
    /// [`primer_plan::limits::MAX_VALUE_DEPTH`] (`limit.type_nesting`).
    pub fn depth(&self, ty: &Ty) -> u32 {
        crate::check::types::depth_by(
            ty,
            &|shape| self.shapes.get(shape).map(|shape| shape.depth),
            &|decl| self.tagged_enums.get(decl).map(|decl| decl.depth),
        )
    }
}
