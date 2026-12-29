//! Compile-time evaluation of publish-time media steps (`nuxie/media`),
//! Level 1 (plain evaluation of written-out inputs, `fn` calls, `derive`s,
//! templates, `if`/`match` on known values, and upstream `picture(...)` steps)
//! and Level 2 (every-case expansion over finite-domain `enum<...>` and
//! `boolean` inputs).
//!
//! Runs after `send_steps` (so every `source server` and `send server` body is
//! checked) and before `views` (so `image lake.address`, `image poster.address`,
//! and props passing them resolve to the discovered `MediaStep`s and compile to
//! static picture assets).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;

use super::meter::Meter;
use super::{Checker, Member, Site};
use crate::checked::{
    Argument, Call, Expr, ExprKind, Field, Part, Pattern, Read, Step, StepsOf, To, Ty,
};
use crate::library::{
    MEDIA_AUDIO, MEDIA_AUDIO_SHAPE, MEDIA_MODEL3D, MEDIA_MODEL3D_SHAPE, MEDIA_PICTURE,
    MEDIA_PICTURE_SHAPE, MEDIA_VIDEO, MEDIA_VIDEO_SHAPE, PLAY_AUDIO, STOP_AUDIO,
};
use crate::limits::MAX_EMIT_DEPTH;
use crate::media::{
    MEDIA_STANDIN_PREFIX, MediaAsset, MediaCase, MediaFiniteTy, MediaKind, MediaReference,
    MediaSelector, MediaSetting, MediaStep, MediaSummaryRow, MediaValue, MediaWhen, ResolvedMedia,
    audio_recipe, model3d_recipe, picture_recipe, picture_revision, video_recipe,
};
use crate::refusals as ids;
use crate::syntax::{self as syn, Operator, Span};
use crate::words;

/// Maximum depth of nested `fn` or `source server` calls evaluated at publish.
const MAX_EVAL_DEPTH: usize = 32;

/// Maximum distinct publish-time candidate values tracked for one `(component, prop)`
/// or `for`-loop item list before falling back to `Dynamic` (UNIV-8020).
const MAX_PROP_CANDIDATES: usize = 64;

/// Which kind of media sink in `check/view.rs` is resolving an expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::check) enum ViewMediaAccept {
    Image,
    Video,
    Model3d,
    Audio,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum MediaTraceOrigin {
    View,
    Action(usize),
    SendBody(usize),
    Function(usize),
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum MediaTraceVisited {
    Expr(usize, MediaTraceOrigin, usize, Vec<(usize, usize)>),
    Prop(usize, usize, Vec<(usize, usize)>),
    State(usize, usize, Vec<(usize, usize)>),
    Derive(usize, usize, Vec<(usize, usize)>),
    Fact(usize, Vec<(usize, usize)>),
    Matched(usize, Vec<(usize, usize)>),
    Mutation(usize, Vec<(usize, usize)>),
    ActionLet(usize, usize, usize, Vec<(usize, usize)>),
    SendLet(usize, usize, Vec<(usize, usize)>),
    SendBodyAnswer(usize, Vec<(usize, usize)>),
    ActionParam(usize, usize, usize, Vec<(usize, usize)>),
    RouteParam(usize, usize, Vec<(usize, usize)>),
}

enum ActionPropFill {
    Action {
        caller_comp: usize,
        target_action: usize,
        leading_len: usize,
    },
    Prop {
        caller_comp: usize,
        parent_prop: usize,
        leading_len: usize,
    },
}

type MediaExprSite<'e> = (usize, &'e Expr, Vec<&'e Expr>);
type CallerPropExprs<'e> = HashMap<(usize, usize), Vec<MediaExprSite<'e>>>;
type ActionArgSite<'e> = (usize, MediaTraceOrigin, &'e Expr, Vec<&'e Expr>);
type ActionArgExprs<'e> = HashMap<(usize, usize, usize), Vec<ActionArgSite<'e>>>;
type ActionPropFillMap = HashMap<(usize, usize), Vec<ActionPropFill>>;
type ActionPropCall<'e> = (usize, usize, MediaTraceOrigin, &'e [Expr], Vec<&'e Expr>);
type RouteParamExprs<'e> = HashMap<(usize, usize), Vec<ActionArgSite<'e>>>;
type SendArgExprs<'e> = HashMap<(usize, usize), Vec<ActionArgSite<'e>>>;
type StateWriteIndex<'e> = HashMap<(usize, usize), Vec<(usize, &'e Expr)>>;
type ActionLetIndex<'e> = HashMap<(usize, usize, usize), Vec<&'e Expr>>;
type SendLetIndex<'e> = HashMap<(usize, usize), Vec<&'e Expr>>;
type SendIntoIndex<'e> = HashMap<(usize, usize), Vec<(usize, &'e [Argument])>>;

struct MediaUsageTables<'e> {
    caller_prop_exprs: CallerPropExprs<'e>,
    action_arg_exprs: ActionArgExprs<'e>,
    mutation_bodies: HashMap<usize, Vec<usize>>,
    body_by_extern: HashMap<usize, usize>,
    send_arg_exprs: SendArgExprs<'e>,
    route_param_exprs: RouteParamExprs<'e>,
    state_writes: StateWriteIndex<'e>,
    action_lets: ActionLetIndex<'e>,
    send_lets: SendLetIndex<'e>,
    send_into_by_body_mut: SendIntoIndex<'e>,
}

/// One static picture candidate resolved by [`Checker::resolve_media_images`]:
/// either a discovered publish-time [`MediaStep`] (`Picture` or `Video.poster`)
/// or a picture file present in the Experience folder's `assets`.
#[derive(Debug, Clone)]
pub(in crate::check) enum ResolvedPictureCandidate {
    MediaStep(usize),
    VideoPosterStep(usize),
    FolderAsset { path: String, width: u32, height: u32, bytes: u64 },
}

/// One static video candidate resolved by [`Checker::resolve_media_videos`]:
/// either a discovered publish-time [`MediaStep`] (`MediaKind::Video`) or a
/// video file present in the Experience folder's `assets`.
#[derive(Debug, Clone)]
pub(in crate::check) enum ResolvedVideoCandidate {
    MediaStep(usize),
    FolderAsset { path: String, width: u32, height: u32, bytes: u64 },
}

/// One static 3D model candidate resolved by [`Checker::resolve_media_model3d`]:
/// either a discovered publish-time [`MediaStep`] (`MediaKind::Model3d`) or a
/// `.glb` model file present in the Experience folder's `assets`.
#[derive(Debug, Clone)]
pub(in crate::check) enum ResolvedModel3dCandidate {
    MediaStep(usize),
    FolderAsset { path: String, bytes: u64 },
}

/// One static audio candidate resolved by [`Checker::resolve_media_audios`]:
/// either a discovered publish-time [`MediaStep`] (`MediaKind::Audio`) or an
/// audio file present in the Experience folder's `assets`.
#[derive(Debug, Clone)]
pub(in crate::check) enum ResolvedAudioCandidate {
    MediaStep(usize),
    FolderAsset { path: String, bytes: u64 },
}

enum AudioValueError {
    WrongMediaKind(MediaKind),
    InvalidFolderPath(String),
    Unresolvable,
}

/// Precomputed lookup tables for `source server` and `send server` bodies,
/// built once per `eval_media` pass so Level-2 combination expansion never
/// deep-clones `StepsDecl` or re-walks syntax trees per combination.
struct MediaBodyCache {
    /// `ExternId.0` -> index into `Checker::bodies`.
    by_extern: HashMap<usize, usize>,
    /// Precomputed `let` names indexed by `body_idx`.
    let_names: Vec<HashMap<Span, String>>,
}

/// Publish-time media values collected for one `(component, prop)` across every
/// use of that component in views.
#[derive(Debug, Clone)]
pub(in crate::check) enum MediaPropValues {
    /// Every use handed publish-time media value(s); holds the deduplicated
    /// union of candidate values across call sites.
    Known(Vec<MediaValue>),
    /// At least one use handed a non-media value (or omitted the prop).
    Dynamic,
}

/// Why a compile-time media evaluation stopped.
#[derive(Debug, Clone)]
enum EvalError {
    /// An input known only while the Experience runs (non-finite state,
    /// non-asset read, prop, mutation, etc.).
    Runtime { name: String, ty: Option<Ty>, at: Span, file: usize },
    /// A runtime input with a finite domain (`boolean` or `enum<...>`) that has
    /// not yet been bound into the active case environment.
    FiniteSelector { selector: MediaSelector },
    /// A component prop with a finite set of candidate values (used only while
    /// resolving `image <expr>` in views).
    FiniteProp { component: usize, index: usize },
    /// A non-root component `state` with a finite domain (`boolean` or `enum<...>`),
    /// expanded only while resolving `image <expr>` / child-component derives.
    FiniteComponentState { component: usize, index: usize, ty: MediaFiniteTy },
    /// A non-root component `derive` with a finite domain whose body reads a
    /// non-finite runtime value, expanded only in view candidate evaluation.
    FiniteComponentDerive { component: usize, index: usize, ty: MediaFiniteTy },
    /// An enclosing `for` loop item parameter (`Read::Parameter(param)`) whose
    /// list resolved to finite publish-time candidates in `Checker::view_row_media`.
    FiniteRowItem { param: usize },
    /// A view `match` arm (`case some(v)`) is unreachable under the active
    /// combination of prop/selector values (`subject == none`), so the
    /// candidate evaluator skips this combination cleanly.
    UnreachableBranch,
    /// A value expression the publish-time evaluator cannot work out (for
    /// example a list index, duration, or unsupported operation).
    Unsupported { name: String, at: Span, file: usize },
    /// Already refused earlier in checking; do not emit a duplicate refusal.
    Refused,
}

type RuntimeLocalMap = HashMap<usize, (String, Option<Ty>, Span, usize)>;

/// Bindings active during publish-time media evaluation.
#[derive(Default)]
struct Env<'e> {
    component: Option<usize>,
    locals: Vec<Option<MediaValue>>,
    /// Level-2 publish-time `let` results inside a `send server` body, keyed by
    /// local slot index.
    local_media_assets: HashMap<usize, MediaAsset>,
    /// Lexical `let` bindings in an action being evaluated by [`Checker::check_audio_sends`].
    action_lets: Option<&'e HashMap<usize, &'e Expr>>,
    /// Borrowed action parameter metadata for [`Checker::check_audio_sends`],
    /// avoiding repeated clones of `runtime_locals` across selector combinations.
    action_runtime_locals: Option<&'e RuntimeLocalMap>,
    /// Names and types of runtime-only locals (for example `let who = customer()`),
    /// so reading one produces the exact variable name and parameter type in
    /// the refusal message (or expands when finite-domain).
    runtime_locals: RuntimeLocalMap,
    matched: HashMap<usize, MediaValue>,
    /// Concrete values assigned to discovered Level-2 selectors for the current
    /// case being evaluated.
    selector_values: HashMap<MediaSelector, MediaValue>,
    /// Concrete values assigned to component props while resolving `image <expr>`.
    prop_values: HashMap<(usize, usize), MediaValue>,
    /// Concrete values assigned to non-root component `state` slots in view
    /// candidate evaluation.
    component_state_values: HashMap<(usize, usize), MediaValue>,
    /// Concrete values assigned to non-root component `derive`s in view
    /// candidate evaluation.
    component_derive_values: HashMap<(usize, usize), MediaValue>,
    /// Concrete values assigned to enclosing `for`-loop item parameters in view
    /// candidate evaluation.
    row_item_values: HashMap<usize, MediaValue>,
    /// Whether `Read::Prop`, child-component finite states/derives, enclosing
    /// `for` items, and view `match` bindings may expand (enabled only while
    /// resolving `image <expr>` in views and child-component derives).
    allow_finite_props: bool,
    /// Whether `Read::Prop` reads production-only `prod_media_props` instead of
    /// preview-inclusive `media_props` (`UNIV-8327`).
    prod_only: bool,
    depth: usize,
}

/// Production folder picture indices for one `(component, prop)`, keyed by
/// innermost-last checked field-projection path (`[]` for direct string/enum
/// props or overflow fallback, `UNIV-8327`).
pub(in crate::check) type PropFolderPictures = BTreeMap<Vec<(usize, usize)>, BTreeSet<usize>>;

/// Memoized folder-picture summary for calling top-level helper `fn_idx` under
/// a checked field-projection path `proj` (innermost-last `(shape_id, field_idx)`).
#[derive(Clone, Default, PartialEq, Eq)]
pub(in crate::check) struct FnProjSummary {
    /// Folder picture indices produced directly by the function body (or its
    /// transitive callees / facts) under `proj`.
    pub(super) direct_pics: BTreeSet<usize>,
    /// `(param_idx, remaining_proj)` pairs from the function's parameters that
    /// flow into its return value under `proj`.
    pub(super) param_flows: BTreeSet<(usize, Vec<(usize, usize)>)>,
}

/// Scope origin of a checked expression being walked for folder picture
/// provenance (`UNIV-8327`): distinguishes view `for`-row parameters from
/// action parameters and tracks the enclosing action for `Read::Let`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ExprOrigin {
    View,
    Action(usize),
}

/// Production folder-picture provenance source for one enclosing `for` / `match`
/// view local (`UNIV-8327`): retains either already-evaluated `MediaValue`s or
/// the unevaluated syntax expression so field projections (`row.url`) descend
/// only into the projected field instead of scanning unrelated shape fields.
#[derive(Clone)]
enum ScanRowPicSource<'a> {
    Values(Rc<Vec<MediaValue>>),
    Expr(&'a syn::Expr),
    Empty,
}

/// Per-component local bindings carried while scanning a view for media props
/// and production folder picture provenance (`UNIV-8327`).
#[derive(Default)]
struct ScanRowLocals<'a> {
    /// Preview-inclusive `MediaValue` candidates for enclosing `for` / `match`.
    all: Vec<(&'a str, Vec<MediaValue>)>,
    /// Production-only `MediaValue` candidates (populated when previews exist).
    prod: Vec<(&'a str, Vec<MediaValue>)>,
    /// Production-only provenance sources for enclosing `for` / `match` locals,
    /// retaining field-projection precision even for dynamic collections.
    prod_sources: Vec<(&'a str, ScanRowPicSource<'a>)>,
}

/// Effective field/prop name of a named or shorthand bare-identifier argument.
fn arg_named(arg: &syn::Argument) -> Option<&str> {
    match &arg.name {
        Some(name) => Some(name.text.as_str()),
        None => match &arg.value.kind {
            syn::ExprKind::Name(bare) => Some(bare.as_str()),
            _ => None,
        },
    }
}

impl<'a> Checker<'a> {
    /// Whether `ext` is `nuxie/media`'s `picture` source.
    pub(in crate::check) fn is_media_picture(&self, ext: usize) -> bool {
        let (path, name) = MEDIA_PICTURE;
        self.externs.get(ext).is_some_and(|info| {
            info.source
                && info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path)
        })
    }

    /// Whether `ext` is `nuxie/media`'s `video` source.
    pub(in crate::check) fn is_media_video(&self, ext: usize) -> bool {
        let (path, name) = MEDIA_VIDEO;
        self.externs.get(ext).is_some_and(|info| {
            info.source
                && info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path)
        })
    }

    /// Whether `ext` is `nuxie/media`'s `model3d` source.
    pub(in crate::check) fn is_media_model3d(&self, ext: usize) -> bool {
        let (path, name) = MEDIA_MODEL3D;
        self.externs.get(ext).is_some_and(|info| {
            info.source
                && info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path)
        })
    }

    /// Whether `ext` is `nuxie/media`'s `audio` source.
    pub(in crate::check) fn is_media_audio(&self, ext: usize) -> bool {
        let (path, name) = MEDIA_AUDIO;
        self.externs.get(ext).is_some_and(|info| {
            info.source
                && info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path)
        })
    }

    /// Whether `ext` is any `nuxie/media` maker (`picture`, `video`, `model3d`, or `audio`).
    pub(in crate::check) fn is_media_maker(&self, ext: usize) -> bool {
        self.is_media_picture(ext)
            || self.is_media_video(ext)
            || self.is_media_model3d(ext)
            || self.is_media_audio(ext)
    }

    /// Whether `ty` is `nuxie/media`'s `Picture` shape.
    pub(in crate::check) fn is_media_picture_shape(&self, ty: &Ty) -> bool {
        let Ty::Shape(shape) = ty else { return false };
        let (path, name) = MEDIA_PICTURE_SHAPE;
        self.shapes.get(shape.0).is_some_and(|info| {
            info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path)
        })
    }

    /// Whether `ty` is `nuxie/media`'s `Video` shape.
    pub(in crate::check) fn is_media_video_shape(&self, ty: &Ty) -> bool {
        let Ty::Shape(shape) = ty else { return false };
        let (path, name) = MEDIA_VIDEO_SHAPE;
        self.shapes.get(shape.0).is_some_and(|info| {
            info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path)
        })
    }

    /// Whether `ty` is `nuxie/media`'s `Model3D` shape.
    pub(in crate::check) fn is_media_model3d_shape(&self, ty: &Ty) -> bool {
        let Ty::Shape(shape) = ty else { return false };
        let (path, name) = MEDIA_MODEL3D_SHAPE;
        self.shapes.get(shape.0).is_some_and(|info| {
            info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path)
        })
    }

    /// Whether `ty` is `nuxie/media`'s `Audio` shape.
    pub(in crate::check) fn is_media_audio_shape(&self, ty: &Ty) -> bool {
        let Ty::Shape(shape) = ty else { return false };
        let (path, name) = MEDIA_AUDIO_SHAPE;
        self.shapes.get(shape.0).is_some_and(|info| {
            info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path)
        })
    }

    /// The `ShapeId` of `nuxie/media`'s `Picture` shape, if loaded.
    fn media_picture_shape_id(&self) -> Option<crate::checked::ShapeId> {
        let (path, name) = MEDIA_PICTURE_SHAPE;
        self.shapes.iter().enumerate().find_map(|(index, info)| {
            (info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path))
            .then_some(crate::checked::ShapeId(index))
        })
    }

    /// The `ShapeId` of `nuxie/media`'s `Video` shape, if loaded.
    fn media_video_shape_id(&self) -> Option<crate::checked::ShapeId> {
        let (path, name) = MEDIA_VIDEO_SHAPE;
        self.shapes.iter().enumerate().find_map(|(index, info)| {
            (info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path))
            .then_some(crate::checked::ShapeId(index))
        })
    }

    /// The `ShapeId` of `nuxie/media`'s `Model3D` shape, if loaded.
    fn media_model3d_shape_id(&self) -> Option<crate::checked::ShapeId> {
        let (path, name) = MEDIA_MODEL3D_SHAPE;
        self.meter.each(self.shapes.iter().enumerate()).find_map(|(index, info)| {
            (info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path))
            .then_some(crate::checked::ShapeId(index))
        })
    }

    /// The `ShapeId` of `nuxie/media`'s `Audio` shape, if loaded.
    fn media_audio_shape_id(&self) -> Option<crate::checked::ShapeId> {
        let (path, name) = MEDIA_AUDIO_SHAPE;
        self.meter.each(self.shapes.iter().enumerate()).find_map(|(index, info)| {
            (info.syntax.name.text == name
                && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path))
            .then_some(crate::checked::ShapeId(index))
        })
    }

    /// Whether `ext` is `picture` or a `source server` with steps that
    /// (directly or transitively) calls `picture`. Walked iteratively with a
    /// work list so long chains of `source server` bodies cannot overflow the
    /// call stack.
    pub(in crate::check) fn source_uses_media(&self, ext: usize) -> bool {
        let mut seen = HashSet::new();
        let mut pending_externs = vec![ext];
        let mut pending_steps: Vec<&[Step]> = Vec::new();
        while !pending_externs.is_empty() || !pending_steps.is_empty() {
            while let Some(steps) = pending_steps.pop() {
                for step in steps {
                    if !self.meter.charge(1) {
                        return false;
                    }
                    match step {
                        Step::SendInto { ext, .. } => pending_externs.push(ext.0),
                        Step::If { then, otherwise, .. } => {
                            if let Some(other) = otherwise {
                                pending_steps.push(other);
                            }
                            pending_steps.push(then);
                        }
                        Step::Match { cases, .. } => {
                            for case in cases {
                                pending_steps.push(&case.steps);
                            }
                        }
                        _ => {}
                    }
                }
            }
            while let Some(next) = pending_externs.pop() {
                if !self.meter.charge(1) {
                    return false;
                }
                if self.is_media_maker(next) {
                    return true;
                }
                if !self.externs.get(next).is_some_and(|info| info.source) || !seen.insert(next) {
                    continue;
                }
                if let Some(checked) = self
                    .bodies
                    .iter()
                    .find(|body| body.of == StepsOf::Extern(crate::checked::ExternId(next)))
                    .and_then(|body| body.checked.as_ref())
                {
                    pending_steps.push(&checked.steps);
                    break;
                }
            }
        }
        false
    }

    /// Phase 6c: evaluate every publish-time media read of the root, refuse
    /// any media step beneath a `source server` or `resource` that takes a
    /// run-time input, record summary rows for `nux check`, and collect
    /// component prop bindings that pass media assets to child views.
    pub(super) fn media_assets(&mut self) {
        let root = self.root;
        let root_file = self.components.get(root).map_or(0, |info| info.file);
        let ordered_reads: Vec<usize> = self
            .components
            .get(root)
            .map(|info| {
                let mut out: Vec<usize> = info
                    .value_order
                    .iter()
                    .filter_map(|v| match v {
                        crate::checked::Value::Read(index) => Some(*index),
                        _ => None,
                    })
                    .collect();
                for index in 0..info.reads.len() {
                    if !out.contains(&index) {
                        out.push(index);
                    }
                }
                out
            })
            .unwrap_or_default();
        let body_cache = self.build_media_body_cache();
        if self.meter.out() {
            return;
        }
        let mut evaluated_sources: BTreeSet<usize> = BTreeSet::new();
        let mut used_keys: HashMap<String, usize> = HashMap::new();

        for index in ordered_reads {
            if self.meter.out() {
                return;
            }
            let Some(read) = self.components.get(root).and_then(|info| info.reads.get(index)).cloned() else {
                continue;
            };
            if !self.source_uses_media(read.source.0) {
                continue;
            }
            let resource_name = read.name.text.clone();
            if let Some(when) = &read.when {
                let message = format!(
                    "`{resource_name}` is a picture made at publish, so it is always there and `{}` does not hold it back; show or hide it in the view with `{}`",
                    words::WHEN,
                    words::IF
                );
                self.refuse(root_file, when.span, ids::MEDIA_ASSET_FIXED, message, ids::MEDIA_ASSET_FIXED.remedy());
                continue;
            }
            if let Some(retry_clause) = self
                .components
                .get(root)
                .and_then(|info| info.read_syntax.get(index))
                .and_then(|asked| asked.retry.as_ref())
            {
                let message = format!(
                    "`{resource_name}` is a picture made at publish, so nothing asks it at run time and `{}=` is not allowed",
                    words::RETRY
                );
                self.refuse(root_file, retry_clause.span, ids::MEDIA_ASSET_FIXED, message, ids::MEDIA_ASSET_FIXED.remedy());
                continue;
            }
            let call_text = self.format_read_call(root_file, index, &read);
            let before_refusals = self.refusals.len();
            let before_steps = self.media_steps.len();
            let root_env = Env { component: Some(root), ..Env::default() };

            let result = self.eval_media_asset(
                read.source.0,
                &read.arguments,
                &root_env,
                &resource_name,
                &resource_name,
                None,
                &call_text,
                root_file,
                read.span,
                &mut used_keys,
                &body_cache,
            );

            match result {
                Ok(asset) => {
                    let count = self.media_steps.len().saturating_sub(before_steps);
                    if count > 0 {
                        if let Some(places) = self.media_step_places.get_mut(before_steps..) {
                            for place in self.meter.each(places) {
                                place.2 = Some(index);
                            }
                        }
                        self.media_summary.push(MediaSummaryRow {
                            owner: resource_name,
                            subject: call_text,
                            when: MediaWhen::Asset,
                            pictures: count,
                        });
                    }
                    self.collect_source_chain(read.source.0, &mut evaluated_sources);
                    if let Some(slot) = self.components.get_mut(root).and_then(|info| info.reads.get_mut(index)) {
                        slot.media_asset = Some(asset);
                        slot.prepared = false;
                        slot.server = false;
                    }
                }
                Err(EvalError::Runtime { name, ty, at, file }) => {
                    self.refuse_media_runtime(file, at, &name, ty.as_ref());
                }
                Err(EvalError::Unsupported { name, at, file }) => {
                    if !self.meter.out() && self.refusals.len() == before_refusals {
                        self.refuse_media_unsupported(file, at, &name);
                    }
                }
                Err(
                    EvalError::Refused
                    | EvalError::FiniteSelector { .. }
                    | EvalError::FiniteProp { .. }
                    | EvalError::FiniteComponentState { .. }
                    | EvalError::FiniteComponentDerive { .. }
                    | EvalError::FiniteRowItem { .. }
                    | EvalError::UnreachableBranch,
                ) => {
                    if !self.meter.out() && self.refusals.is_empty() {
                        self.refuse_media_unsupported(root_file, read.span, &call_text);
                    }
                }
            }
        }

        if self.meter.out() {
            return;
        }

        // Refuse `refresh <media>` in root actions and `mutation ... refreshes <media>`.
        self.refuse_media_refreshes(root, root_file);

        // Classify every media step inside `send server` bodies: steps whose
        // inputs are all known at publish become assets (recorded in
        // `media_steps` and replaced by their result in the server program);
        // steps with a run-time input stay runtime calls in the server program.
        for body_idx in 0..self.bodies.len() {
            if self.meter.out() {
                return;
            }
            self.classify_send_media(body_idx, &mut evaluated_sources, &mut used_keys, &body_cache);
        }
        // Mark `source server` bodies that are ONLY used by publish-time media
        // reads so the server program emitter omits them completely.
        let mut called_from_send: HashSet<usize> = HashSet::new();
        for body in &self.bodies {
            let is_send = match body.of {
                StepsOf::Send(_) => true,
                StepsOf::Extern(ext) => self.externs.get(ext.0).is_some_and(|info| !info.source),
            };
            if is_send && let Some(checked) = &body.checked {
                self.collect_called_externs(&checked.steps, &checked.awaited, &mut called_from_send);
            }
        }
        for ext in evaluated_sources {
            if !called_from_send.contains(&ext) {
                self.media_only_steps.push(StepsOf::Extern(crate::checked::ExternId(ext)));
            }
        }

        // Pre-pass: collect component props that receive a known media asset
        // across every use of that component, so `Welcome(hero=lake.address)`
        // and `Welcome(lake=lake)` resolve in `check/view.rs`.
        self.collect_media_props();
    }

    fn refuse_media_refreshes(&mut self, root: usize, root_file: usize) {
        let mut bad: Vec<(Span, String)> = Vec::new();
        if let Some(info) = self.components.get(root) {
            let media_read_name = |read_idx: usize| -> Option<String> {
                info.reads
                    .get(read_idx)
                    .filter(|r| r.media_asset.is_some())
                    .map(|r| r.name.text.clone())
            };
            for action in &info.actions {
                collect_media_refresh_steps(&action.steps, &media_read_name, &mut bad);
            }
            for (m_idx, mutation) in info.mutations.iter().enumerate() {
                let syn_refreshes = info
                    .mutation_syntax
                    .get(m_idx)
                    .map(|m| m.refreshes.as_slice())
                    .unwrap_or(&[]);
                for &read_idx in &mutation.refreshes {
                    if let Some(name) = media_read_name(read_idx) {
                        let span = syn_refreshes
                            .iter()
                            .find(|n| n.text == name)
                            .map(|n| n.span)
                            .unwrap_or(mutation.span);
                        bad.push((span, name));
                    }
                }
            }
        }
        for (span, name) in bad {
            let message = format!(
                "`{name}` is a picture made at publish, so it is fixed and there is nothing to refresh; to change it, edit the picture step and run it with the media tools"
            );
            self.refuse(root_file, span, ids::MEDIA_ASSET_FIXED, message, ids::MEDIA_ASSET_FIXED.remedy());
        }
    }

    fn build_media_body_cache(&self) -> MediaBodyCache {
        let mut by_extern = HashMap::new();
        let mut let_names = Vec::with_capacity(self.bodies.len());
        for (body_idx, body) in self.meter.each(self.bodies.iter().enumerate()) {
            if let StepsOf::Extern(ext) = body.of {
                by_extern.insert(ext.0, body_idx);
            }
            let mut names = HashMap::new();
            collect_let_names_into(&self.meter, &body.lines.steps, &mut names);
            let_names.push(names);
            if self.meter.out() {
                break;
            }
        }
        MediaBodyCache { by_extern, let_names }
    }

    fn classify_send_media(
        &mut self,
        body_idx: usize,
        evaluated_sources: &mut BTreeSet<usize>,
        used_keys: &mut HashMap<String, usize>,
        body_cache: &MediaBodyCache,
    ) {
        if !self.meter.charge(1) {
            return;
        }
        let Some(body) = self.bodies.get(body_idx) else {
            return;
        };
        let is_send = match body.of {
            StepsOf::Send(_) => true,
            StepsOf::Extern(ext) => self.externs.get(ext.0).is_some_and(|info| !info.source),
        };
        if !is_send {
            return;
        }
        let Some(checked) = body.checked.as_ref().map(Rc::clone) else {
            return;
        };
        let body_file = body.file;
        let send_name = body.syntax.name.text.clone();
        let param_info: Vec<(String, Span)> = body
            .syntax
            .parameters
            .iter()
            .map(|p| (p.name.text.clone(), p.name.span))
            .collect();
        let Some(let_names) = body_cache.let_names.get(body_idx) else {
            return;
        };

        if !self.meter.charge(checked.locals.len().max(1)) {
            return;
        }
        let mut step_env = Env {
            component: None,
            locals: vec![None; checked.locals.len()],
            ..Env::default()
        };
        for (i, (name, span)) in param_info.into_iter().enumerate() {
            if !self.meter.charge(1) {
                return;
            }
            let ty = checked.locals.get(i).cloned();
            step_env.runtime_locals.insert(i, (name, ty, span, body_file));
        }

        let mut resolved_mutations: Vec<(usize, MediaAsset)> = Vec::new();
        self.eval_send_steps(
            &checked.steps,
            &checked.awaited,
            let_names,
            &mut step_env,
            &send_name,
            body_file,
            &mut resolved_mutations,
            evaluated_sources,
            used_keys,
            body_cache,
        );
        // Release our shared `Rc` handle before mutating `self.bodies[body_idx]`
        // in place via `Rc::make_mut` so refcount is 1 (zero AST clone).
        drop(checked);

        if !resolved_mutations.is_empty()
            && let Some(checked_mut) = self.bodies.get_mut(body_idx).and_then(|body| body.checked.as_mut())
        {
            let checked_mut = Rc::make_mut(checked_mut);
            for (mutation, value) in resolved_mutations {
                if !self.meter.charge(1) {
                    return;
                }
                if let Some(waits) = checked_mut.awaited.get_mut(mutation) {
                    waits.media_asset = Some(value);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_send_steps(
        &mut self,
        steps: &[Step],
        awaited: &[crate::checked::Awaited],
        let_names: &HashMap<Span, String>,
        env: &mut Env<'_>,
        send_name: &str,
        body_file: usize,
        resolved_mutations: &mut Vec<(usize, MediaAsset)>,
        evaluated_sources: &mut BTreeSet<usize>,
        used_keys: &mut HashMap<String, usize>,
        body_cache: &MediaBodyCache,
    ) {
        for step in steps {
            if !self.meter.charge(1) {
                return;
            }
            match step {
                Step::Let { local, value, span, ty } => match self.eval_expr(env, value, body_file) {
                    Ok(val) => {
                        if let Some(slot) = env.locals.get_mut(*local) {
                            *slot = Some(val);
                        }
                    }
                    Err(EvalError::Runtime { name, ty: err_ty, at, file }) => {
                        let label = let_names.get(span).cloned().unwrap_or(name);
                        env.runtime_locals.insert(*local, (label, err_ty.or_else(|| Some(ty.clone())), at, file));
                    }
                    Err(EvalError::FiniteSelector { .. }) => {
                        let label = let_names.get(span).cloned().unwrap_or_else(|| format!("let_{local}"));
                        env.runtime_locals.insert(*local, (label, Some(ty.clone()), *span, body_file));
                    }
                    Err(EvalError::Unsupported { name, at, file }) => {
                        if self.meter.out() {
                            return;
                        }
                        let label = let_names.get(span).cloned().unwrap_or(name);
                        env.runtime_locals.insert(*local, (label, Some(ty.clone()), at, file));
                    }
                    Err(
                        EvalError::Refused
                        | EvalError::FiniteProp { .. }
                        | EvalError::FiniteComponentState { .. }
                        | EvalError::FiniteComponentDerive { .. }
                        | EvalError::FiniteRowItem { .. }
                        | EvalError::UnreachableBranch,
                    ) => {
                        if self.meter.out() {
                            return;
                        }
                    }
                },
                Step::SendInto { span, mutation, ext, arguments } => {
                    let local = awaited.get(*mutation).map_or(0, |a| a.local);
                    let step_name = let_names
                        .get(span)
                        .cloned()
                        .unwrap_or_else(|| format!("step_{mutation}"));
                    if self.is_media_maker(ext.0) {
                        let before_steps = self.media_steps.len();
                        let child_key = allocate_media_key(used_keys, send_name, &step_name);
                        match self.eval_media_asset(
                            ext.0,
                            arguments,
                            env,
                            &child_key,
                            send_name,
                            Some(step_name.as_str()),
                            &step_name,
                            body_file,
                            *span,
                            used_keys,
                            body_cache,
                        ) {
                            Ok(asset) => {
                                let count = self.media_steps.len().saturating_sub(before_steps);
                                if count > 0 {
                                    self.media_summary.push(MediaSummaryRow {
                                        owner: send_name.to_owned(),
                                        subject: step_name,
                                        when: MediaWhen::Asset,
                                        pictures: count,
                                    });
                                }
                                let Ok(copy) = self.clone_media_asset(&asset) else {
                                    return;
                                };
                                resolved_mutations.push((*mutation, copy));
                                match asset {
                                    MediaAsset::Constant(val) => {
                                        if let Some(slot) = env.locals.get_mut(local) {
                                            *slot = Some(val);
                                        }
                                    }
                                    table @ MediaAsset::Table { .. } => {
                                        env.local_media_assets.insert(local, table);
                                    }
                                }
                            }
                            Err(EvalError::Runtime { .. } | EvalError::Unsupported { .. }) => {
                                self.truncate_media_steps(before_steps);
                                if self.meter.out() {
                                    return;
                                }
                                self.media_summary.push(MediaSummaryRow {
                                    owner: send_name.to_owned(),
                                    subject: step_name.clone(),
                                    when: MediaWhen::Request,
                                    pictures: 1,
                                });
                                let ty = awaited.get(*mutation).map(|a| a.ty.clone());
                                env.runtime_locals.insert(local, (step_name, ty, *span, body_file));
                            }
                            Err(
                                EvalError::Refused
                                | EvalError::FiniteSelector { .. }
                                | EvalError::FiniteProp { .. }
                                | EvalError::FiniteComponentState { .. }
                                | EvalError::FiniteComponentDerive { .. }
                                | EvalError::FiniteRowItem { .. }
                                | EvalError::UnreachableBranch,
                            ) => {
                                self.truncate_media_steps(before_steps);
                                if self.meter.out() {
                                    return;
                                }
                            }
                        }
                    } else if self.source_uses_media(ext.0) {
                        let before_steps = self.media_steps.len();
                        let before_refusals = self.refusals.len();
                        let child_key = allocate_media_key(used_keys, send_name, &step_name);
                        match self.eval_media_asset(
                            ext.0,
                            arguments,
                            env,
                            &child_key,
                            send_name,
                            Some(step_name.as_str()),
                            &step_name,
                            body_file,
                            *span,
                            used_keys,
                            body_cache,
                        ) {
                            Ok(asset) => {
                                let count = self.media_steps.len().saturating_sub(before_steps);
                                if count > 0 {
                                    self.media_summary.push(MediaSummaryRow {
                                        owner: send_name.to_owned(),
                                        subject: step_name,
                                        when: MediaWhen::Asset,
                                        pictures: count,
                                    });
                                }
                                self.collect_source_chain(ext.0, evaluated_sources);
                                let Ok(copy) = self.clone_media_asset(&asset) else {
                                    return;
                                };
                                resolved_mutations.push((*mutation, copy));
                                match asset {
                                    MediaAsset::Constant(val) => {
                                        if let Some(slot) = env.locals.get_mut(local) {
                                            *slot = Some(val);
                                        }
                                    }
                                    table @ MediaAsset::Table { .. } => {
                                        env.local_media_assets.insert(local, table);
                                    }
                                }
                            }
                            Err(EvalError::Runtime { name, ty, at, file }) => {
                                self.truncate_media_steps(before_steps);
                                if self.meter.out() {
                                    return;
                                }
                                self.refuse_media_runtime(file, at, &name, ty.as_ref());
                            }
                            Err(EvalError::Unsupported { name, at, file }) => {
                                self.truncate_media_steps(before_steps);
                                if !self.meter.out() && self.refusals.len() == before_refusals {
                                    self.refuse_media_unsupported(file, at, &name);
                                }
                            }
                            Err(
                                EvalError::Refused
                                | EvalError::FiniteSelector { .. }
                                | EvalError::FiniteProp { .. }
                                | EvalError::FiniteComponentState { .. }
                                | EvalError::FiniteComponentDerive { .. }
                                | EvalError::FiniteRowItem { .. }
                                | EvalError::UnreachableBranch,
                            ) => {
                                self.truncate_media_steps(before_steps);
                                if self.meter.out() {
                                    return;
                                }
                            }
                        }
                    } else {
                        let source_label = self
                            .externs
                            .get(ext.0)
                            .map_or(step_name.clone(), |info| format!("{}()", info.syntax.name.text));
                        let source_ty = awaited.get(*mutation).map(|a| a.ty.clone());
                        env.runtime_locals.insert(local, (source_label, source_ty, *span, body_file));
                    }
                }
                Step::If { condition, then, otherwise, .. } => match self.eval_expr(env, condition, body_file) {
                    Ok(MediaValue::Bool(true)) => {
                        self.eval_send_steps(then, awaited, let_names, env, send_name, body_file, resolved_mutations, evaluated_sources, used_keys, body_cache);
                    }
                    Ok(MediaValue::Bool(false)) => {
                        if let Some(other) = otherwise {
                            self.eval_send_steps(other, awaited, let_names, env, send_name, body_file, resolved_mutations, evaluated_sources, used_keys, body_cache);
                        }
                    }
                    _ => {
                        let Ok(mut then_env) = self.clone_media_env(env, false) else {
                            return;
                        };
                        self.eval_send_steps(then, awaited, let_names, &mut then_env, send_name, body_file, resolved_mutations, evaluated_sources, used_keys, body_cache);
                        if let Some(other) = otherwise {
                            let Ok(mut else_env) = self.clone_media_env(env, false) else {
                                return;
                            };
                            self.eval_send_steps(other, awaited, let_names, &mut else_env, send_name, body_file, resolved_mutations, evaluated_sources, used_keys, body_cache);
                        }
                    }
                },
                Step::Match { subject, cases, .. } => match self.eval_expr(env, subject, body_file) {
                    Ok(val) => {
                        for case in cases {
                            if !self.meter.charge(1) {
                                return;
                            }
                            if self.pattern_matches(&case.pattern, &val) {
                                self.eval_send_steps(&case.steps, awaited, let_names, env, send_name, body_file, resolved_mutations, evaluated_sources, used_keys, body_cache);
                                break;
                            }
                        }
                    }
                    _ => {
                        // Checked `match` cases are stored with `case none` before `case some`,
                        // so walk them in source order for deterministic, readable key numbering.
                        let mut order: Vec<usize> = (0..cases.len()).collect();
                        order.sort_by_key(|&i| cases.get(i).map(|case| case.span.start));
                        for i in order {
                            if !self.meter.charge(1) {
                                return;
                            }
                            let Some(case) = cases.get(i) else {
                                continue;
                            };
                            let Ok(mut case_env) = self.clone_media_env(env, false) else {
                                return;
                            };
                            self.eval_send_steps(&case.steps, awaited, let_names, &mut case_env, send_name, body_file, resolved_mutations, evaluated_sources, used_keys, body_cache);
                        }
                    }
                },
                _ => {}
            }
        }
    }

    fn collect_source_chain(&self, ext: usize, out: &mut BTreeSet<usize>) {
        let mut pending_externs = vec![ext];
        let mut pending_steps: Vec<&[Step]> = Vec::new();
        while !pending_externs.is_empty() || !pending_steps.is_empty() {
            while let Some(steps) = pending_steps.pop() {
                for step in steps {
                    if !self.meter.charge(1) {
                        return;
                    }
                    match step {
                        Step::SendInto { ext, .. } => pending_externs.push(ext.0),
                        Step::If { then, otherwise, .. } => {
                            if let Some(other) = otherwise {
                                pending_steps.push(other);
                            }
                            pending_steps.push(then);
                        }
                        Step::Match { cases, .. } => {
                            for case in cases {
                                pending_steps.push(&case.steps);
                            }
                        }
                        _ => {}
                    }
                }
            }
            while let Some(next) = pending_externs.pop() {
                if !self.meter.charge(1) {
                    return;
                }
                if !out.insert(next) {
                    continue;
                }
                if let Some(checked) = self
                    .bodies
                    .iter()
                    .find(|body| body.of == StepsOf::Extern(crate::checked::ExternId(next)))
                    .and_then(|body| body.checked.as_ref())
                {
                    pending_steps.push(&checked.steps);
                    break;
                }
            }
        }
    }

    fn collect_called_externs(&self, steps: &[Step], awaited: &[crate::checked::Awaited], out: &mut HashSet<usize>) {
        let mut pending_steps = vec![steps];
        while let Some(block) = pending_steps.pop() {
            for step in block {
                if !self.meter.charge(1) {
                    return;
                }
                match step {
                    Step::SendInto { mutation, ext, .. } => {
                        if awaited.get(*mutation).is_some_and(|waits| waits.media_asset.is_some()) {
                            continue;
                        }
                        let mut ordered = BTreeSet::new();
                        self.collect_source_chain(ext.0, &mut ordered);
                        out.extend(ordered);
                    }
                    Step::If { then, otherwise, .. } => {
                        if let Some(other) = otherwise {
                            pending_steps.push(other);
                        }
                        pending_steps.push(then);
                    }
                    Step::Match { cases, .. } => {
                        for case in cases {
                            pending_steps.push(&case.steps);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn format_read_call(&self, file: usize, index: usize, read: &crate::checked::ReadDecl) -> String {
        if let Some(asked) = self.components.get(self.root).and_then(|info| info.read_syntax.get(index))
            && let Some(text) = self.written_at(file, asked.call.span)
        {
            return text.trim().to_owned();
        }
        let source_name = self.externs.get(read.source.0).map_or("picture", |info| info.syntax.name.text.as_str());
        format!("{source_name}(…)")
    }

    fn refuse_media_runtime(&mut self, file: usize, at: Span, input_name: &str, ty: Option<&Ty>) {
        let param = if input_name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') && !input_name.is_empty() {
            input_name
        } else {
            "wish"
        };
        let param_ty = ty
            .filter(|ty| !super::types::is_poison(ty))
            .map(|ty| self.show(ty))
            .unwrap_or_else(|| "string".to_owned());
        let message = format!(
            "`{input_name}` is known only while the Experience runs, and a `{resource}` is asked again each time the Experience opens and each time `{input_name}` changes, so this would make a new picture each time. Make it once, with a send: `{send} make_picture({param}: {param_ty}): Picture  {needs} {server}`, then `{let_} made = picture(…)` and `made` as its last line. In the root write `{mutation} made: Picture`, and in an action `{send} made = make_picture({param}={input_name})`.",
            resource = words::RESOURCE,
            send = words::SEND,
            needs = words::NEEDS,
            server = words::SERVER,
            let_ = words::LET,
            mutation = words::MUTATION,
        );
        self.refuse(file, at, ids::MEDIA_RUNTIME_INPUT, message, ids::MEDIA_RUNTIME_INPUT.remedy());
    }

    /// Finite domain of `ty`, when `ty` is `boolean` or a non-empty `enum<...>`.
    fn finite_ty(&self, ty: &Ty) -> Option<MediaFiniteTy> {
        match ty {
            Ty::Boolean => Some(MediaFiniteTy::Boolean),
            Ty::Enum(enumeration) => self
                .sets
                .get(enumeration.set)
                .filter(|set| !set.members.is_empty())
                .map(|_| MediaFiniteTy::Enum(*enumeration)),
            _ => None,
        }
    }

    /// Every concrete `(key_segment, value)` of a finite domain, in declaration
    /// order (`true`, `false` for `boolean`; written member order for `enum`).
    fn finite_domain(&self, ty: MediaFiniteTy) -> Result<Vec<(String, MediaValue)>, EvalError> {
        match ty {
            MediaFiniteTy::Boolean => {
                if !self.meter.charge(2) {
                    return Err(EvalError::Refused);
                }
                Ok(vec![
                    ("true".to_owned(), MediaValue::Bool(true)),
                    ("false".to_owned(), MediaValue::Bool(false)),
                ])
            }
            MediaFiniteTy::Enum(enumeration) => {
                let Some(set) = self.sets.get(enumeration.set) else {
                    return Err(EvalError::Refused);
                };
                let mut out = Vec::with_capacity(set.members.len());
                for (index, member) in set.members.iter().enumerate() {
                    if !self.meter.charge(member.len().saturating_add(1)) {
                        return Err(EvalError::Refused);
                    }
                    out.push((
                        sanitize_case_segment(member),
                        MediaValue::Enum {
                            of: enumeration,
                            value: index,
                            word: member.clone(),
                        },
                    ));
                }
                Ok(out)
            }
        }
    }

    /// Evaluates a call to `picture(...)` or a `source server` chain at publish
    /// time: Level 1 when all inputs are fixed, or Level 2 expanding every
    /// combination of discovered finite-domain (`enum<...>` / `boolean`)
    /// selectors.
    #[allow(clippy::too_many_arguments)]
    fn eval_media_asset(
        &mut self,
        ext: usize,
        arguments: &[Argument],
        base_env: &Env<'_>,
        key_prefix: &str,
        resource_name: &str,
        let_name: Option<&str>,
        call_text: &str,
        call_file: usize,
        call_span: Span,
        used_keys: &mut HashMap<String, usize>,
        body_cache: &MediaBodyCache,
    ) -> Result<MediaAsset, EvalError> {
        let mut selectors: Vec<MediaSelector> = Vec::new();
        loop {
            if !self.meter.charge(1) {
                return Err(EvalError::Refused);
            }
            let before_steps = self.media_steps.len();
            if !self.meter.charge(used_keys.len().max(1)) {
                return Err(EvalError::Refused);
            }
            let mut trial_keys = used_keys.clone();

            if selectors.is_empty() {
                match self.eval_media_source_call(
                    ext,
                    arguments,
                    base_env,
                    key_prefix,
                    resource_name,
                    let_name,
                    call_text,
                    call_file,
                    call_span,
                    &mut trial_keys,
                    None,
                    body_cache,
                ) {
                    Ok(value) => {
                        *used_keys = trial_keys;
                        return Ok(MediaAsset::Constant(value));
                    }
                    Err(EvalError::FiniteSelector { selector }) => {
                        self.truncate_media_steps(before_steps);
                        selectors.push(selector);
                        continue;
                    }
                    Err(other) => {
                        self.truncate_media_steps(before_steps);
                        return Err(other);
                    }
                }
            }

            let mut domains: Vec<Vec<(String, MediaValue)>> = Vec::with_capacity(selectors.len());
            for selector in &selectors {
                if !self.meter.charge(1) {
                    self.truncate_media_steps(before_steps);
                    return Err(EvalError::Refused);
                }
                let domain = self.finite_domain(selector.finite_ty())?;
                if domain.is_empty() {
                    self.truncate_media_steps(before_steps);
                    return Err(EvalError::Refused);
                }
                domains.push(domain);
            }

            let mut indices = vec![0usize; domains.len()];
            let mut cases: Vec<MediaCase> = Vec::new();
            let mut added_selector: Option<MediaSelector> = None;

            loop {
                if !self.meter.charge(selectors.len().max(1)) {
                    self.truncate_media_steps(before_steps);
                    return Err(EvalError::Refused);
                }
                let mut case_env = self.clone_media_env(base_env, false)?;
                let mut combo_values: Vec<MediaValue> = Vec::with_capacity(selectors.len());
                let mut segments: Vec<&str> = Vec::with_capacity(selectors.len());
                for ((&selector, domain), &idx) in selectors.iter().zip(domains.iter()).zip(indices.iter()) {
                    let Some((seg, val)) = domain.get(idx) else {
                        self.truncate_media_steps(before_steps);
                        return Err(EvalError::Refused);
                    };
                    let val_copy = self.clone_media_value(val)?;
                    let stored_copy = self.clone_media_value(val)?;
                    case_env.selector_values.insert(selector, val_copy);
                    combo_values.push(stored_copy);
                    segments.push(seg.as_str());
                }

                let suffix = segments.join("/");
                if !self.meter.charge(key_prefix.len().saturating_add(suffix.len()).max(1)) {
                    self.truncate_media_steps(before_steps);
                    return Err(EvalError::Refused);
                }
                let case_prefix = if self.is_media_maker(ext) {
                    allocate_media_key(&mut trial_keys, key_prefix, &suffix)
                } else {
                    format!("{key_prefix}/{suffix}")
                };

                match self.eval_media_source_call(
                    ext,
                    arguments,
                    &case_env,
                    &case_prefix,
                    resource_name,
                    let_name,
                    call_text,
                    call_file,
                    call_span,
                    &mut trial_keys,
                    Some(before_steps),
                    body_cache,
                ) {
                    Ok(result) => {
                        cases.push(MediaCase { values: combo_values, result });
                    }
                    Err(EvalError::FiniteSelector { selector }) => {
                        self.truncate_media_steps(before_steps);
                        if selectors.contains(&selector) {
                            return Err(EvalError::Refused);
                        }
                        added_selector = Some(selector);
                        break;
                    }
                    Err(other) => {
                        self.truncate_media_steps(before_steps);
                        return Err(other);
                    }
                }

                // Advance odometer from the last selector backward.
                let mut advanced = false;
                for pos in (0..indices.len()).rev() {
                    if !self.meter.charge(1) {
                        self.truncate_media_steps(before_steps);
                        return Err(EvalError::Refused);
                    }
                    let limit = domains.get(pos).map_or(0, Vec::len);
                    if let Some(slot) = indices.get_mut(pos) {
                        let next = slot.saturating_add(1);
                        if next < limit {
                            *slot = next;
                            advanced = true;
                            break;
                        }
                        *slot = 0;
                    }
                }
                if !advanced {
                    break;
                }
            }

            if self.meter.out() {
                self.truncate_media_steps(before_steps);
                return Err(EvalError::Refused);
            }

            if let Some(new_selector) = added_selector {
                selectors.push(new_selector);
                continue;
            }

            *used_keys = trial_keys;
            return Ok(MediaAsset::Table { selectors, cases });
        }
    }

    fn refuse_media_unsupported(&mut self, file: usize, at: Span, written: &str) {
        let message = format!(
            "`{written}` is not worked out at publish, and every input to `picture(…)` beneath a `{source}` with `{needs} {server}` or in a `{resource}` must be known at publish. Write the value out directly, or move the picture call beneath a `{send}` with `{needs} {server}`.",
            source = words::SOURCE,
            needs = words::NEEDS,
            server = words::SERVER,
            resource = words::RESOURCE,
            send = words::SEND,
        );
        self.refuse(file, at, ids::MEDIA_RUNTIME_INPUT, message, ids::MEDIA_RUNTIME_INPUT.remedy());
    }

    fn unsupported(&self, file: usize, at: Span, fallback: &str) -> EvalError {
        EvalError::Unsupported {
            name: self.written_at(file, at).unwrap_or(fallback).to_owned(),
            at,
            file,
        }
    }

    /// Evaluates a call to `picture(...)` or a `source server` chain with steps.
    #[allow(clippy::too_many_arguments)]
    fn eval_media_source_call(
        &mut self,
        ext: usize,
        arguments: &[Argument],
        caller_env: &Env<'_>,
        key_prefix: &str,
        resource_name: &str,
        let_name: Option<&str>,
        call_text: &str,
        call_file: usize,
        call_span: Span,
        used_keys: &mut HashMap<String, usize>,
        dedup_from: Option<usize>,
        body_cache: &MediaBodyCache,
    ) -> Result<MediaValue, EvalError> {
        if !self.meter.charge(1) {
            return Err(EvalError::Refused);
        }
        if caller_env.depth >= MAX_EVAL_DEPTH {
            return Err(self.unsupported(call_file, call_span, call_text));
        }
        let param_count = self.externs.get(ext).map_or(0, |info| info.signature.parameters.len());
        if !self.meter.charge(param_count.max(1)) {
            return Err(EvalError::Refused);
        }
        let mut evaluated_args: Vec<Option<MediaValue>> = vec![None; param_count];
        for arg in arguments {
            if !self.meter.charge(1) {
                return Err(EvalError::Refused);
            }
            let To::Parameter(slot) = arg.to;
            let value = self.eval_expr(caller_env, &arg.value, call_file)?;
            if let Some(target) = evaluated_args.get_mut(slot) {
                *target = Some(value);
            }
        }
        if self.meter.out() {
            return Err(EvalError::Refused);
        }

        if self.is_media_picture(ext) {
            return self.eval_media_maker_step(
                MediaKind::Picture,
                &evaluated_args,
                key_prefix,
                resource_name,
                let_name,
                call_text,
                call_file,
                call_span,
                dedup_from,
            );
        }
        if self.is_media_video(ext) {
            return self.eval_media_maker_step(
                MediaKind::Video,
                &evaluated_args,
                key_prefix,
                resource_name,
                let_name,
                call_text,
                call_file,
                call_span,
                dedup_from,
            );
        }
        if self.is_media_model3d(ext) {
            return self.eval_media_maker_step(
                MediaKind::Model3d,
                &evaluated_args,
                key_prefix,
                resource_name,
                let_name,
                call_text,
                call_file,
                call_span,
                dedup_from,
            );
        }
        if self.is_media_audio(ext) {
            return self.eval_media_maker_step(
                MediaKind::Audio,
                &evaluated_args,
                key_prefix,
                resource_name,
                let_name,
                call_text,
                call_file,
                call_span,
                dedup_from,
            );
        }

        let Some(body_idx) = body_cache.by_extern.get(&ext).copied() else {
            let info = self.externs.get(ext);
            let name = info.map_or("source", |info| info.syntax.name.text.as_str()).to_owned();
            let ty = info.and_then(|info| info.answer.clone());
            return Err(EvalError::Runtime { name, ty, at: call_span, file: call_file });
        };
        let (body_file, checked) = match self.bodies.get(body_idx) {
            Some(body) => match &body.checked {
                Some(checked) => (body.file, Rc::clone(checked)),
                None => return Err(EvalError::Refused),
            },
            None => return Err(EvalError::Refused),
        };
        let Some(let_names) = body_cache.let_names.get(body_idx) else {
            return Err(EvalError::Refused);
        };

        if !self.meter.charge(checked.locals.len().max(1)) {
            return Err(EvalError::Refused);
        }
        let mut step_env = Env {
            component: None,
            locals: vec![None; checked.locals.len()],
            depth: caller_env.depth.saturating_add(1),
            ..Env::default()
        };
        for (i, val) in evaluated_args.into_iter().enumerate() {
            if !self.meter.charge(1) {
                return Err(EvalError::Refused);
            }
            if let Some(slot) = step_env.locals.get_mut(i) {
                *slot = val;
            }
        }
        if self.meter.out() {
            return Err(EvalError::Refused);
        }

        self.eval_steps(
            &checked.steps,
            &checked.awaited,
            let_names,
            &mut step_env,
            key_prefix,
            resource_name,
            call_text,
            body_file,
            used_keys,
            dedup_from,
            body_cache,
        )?;

        let Some(answer) = &checked.answer else {
            return Err(EvalError::Refused);
        };
        self.eval_expr(&step_env, answer, body_file)
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_steps(
        &mut self,
        steps: &[Step],
        awaited: &[crate::checked::Awaited],
        let_names: &HashMap<Span, String>,
        env: &mut Env<'_>,
        key_prefix: &str,
        resource_name: &str,
        call_text: &str,
        body_file: usize,
        used_keys: &mut HashMap<String, usize>,
        dedup_from: Option<usize>,
        body_cache: &MediaBodyCache,
    ) -> Result<(), EvalError> {
        for step in steps {
            if !self.meter.charge(1) {
                return Err(EvalError::Refused);
            }
            match step {
                Step::Let { local, value, span, ty } => match self.eval_expr(env, value, body_file) {
                    Ok(val) => {
                        if let Some(slot) = env.locals.get_mut(*local) {
                            *slot = Some(val);
                        }
                    }
                    Err(EvalError::Runtime { name, ty: err_ty, at, file }) => {
                        let label = match let_names.get(span) {
                            Some(found) => self.clone_media_text(found)?,
                            None => name,
                        };
                        env.runtime_locals.insert(*local, (label, err_ty.or_else(|| Some(ty.clone())), at, file));
                    }
                    Err(other) => return Err(other),
                },
                Step::SendInto { span, mutation, ext, arguments } => {
                    let local = awaited.get(*mutation).map_or(0, |a| a.local);
                    let step_name: Cow<'_, str> = match let_names.get(span) {
                        Some(found) => Cow::Borrowed(found.as_str()),
                        None => Cow::Owned(format!("step_{mutation}")),
                    };
                    if self.source_uses_media(ext.0) {
                        if !self.meter.charge(key_prefix.len().saturating_add(step_name.len()).max(1)) {
                            return Err(EvalError::Refused);
                        }
                        let child_key = allocate_media_key(used_keys, key_prefix, step_name.as_ref());
                        let val = self.eval_media_source_call(
                            ext.0,
                            arguments,
                            env,
                            &child_key,
                            resource_name,
                            Some(step_name.as_ref()),
                            call_text,
                            body_file,
                            *span,
                            used_keys,
                            dedup_from,
                            body_cache,
                        )?;
                        if let Some(slot) = env.locals.get_mut(local) {
                            *slot = Some(val);
                        }
                    } else {
                        // A non-media server source (such as `customer()`): record
                        // as runtime-only so any `picture(...)` reading it is
                        // refused with the exact variable or source name.
                        let source_label = match self.externs.get(ext.0) {
                            Some(info) => format!("{}()", info.syntax.name.text),
                            None => self.clone_media_text(step_name.as_ref())?,
                        };
                        let source_ty = awaited.get(*mutation).map(|a| a.ty.clone());
                        env.runtime_locals.insert(local, (source_label, source_ty, *span, body_file));
                    }
                }
                Step::If { span, condition, then, otherwise } => {
                    let cond = self.eval_expr(env, condition, body_file)?;
                    let MediaValue::Bool(taken) = cond else {
                        return Err(self.unsupported(body_file, *span, "if"));
                    };
                    if taken {
                        self.eval_steps(then, awaited, let_names, env, key_prefix, resource_name, call_text, body_file, used_keys, dedup_from, body_cache)?;
                    } else if let Some(other) = otherwise {
                        self.eval_steps(other, awaited, let_names, env, key_prefix, resource_name, call_text, body_file, used_keys, dedup_from, body_cache)?;
                    }
                }
                Step::Match { subject, cases, .. } => {
                    let val = self.eval_expr(env, subject, body_file)?;
                    for case in cases {
                        if !self.meter.charge(1) {
                            return Err(EvalError::Refused);
                        }
                        if self.pattern_matches(&case.pattern, &val) {
                            self.eval_steps(&case.steps, awaited, let_names, env, key_prefix, resource_name, call_text, body_file, used_keys, dedup_from, body_cache)?;
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        if self.meter.out() {
            return Err(EvalError::Refused);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_media_maker_step(
        &mut self,
        kind: MediaKind,
        args: &[Option<MediaValue>],
        key: &str,
        resource_name: &str,
        let_name: Option<&str>,
        call_text: &str,
        file_idx: usize,
        call_span: Span,
        dedup_from: Option<usize>,
    ) -> Result<MediaValue, EvalError> {
        // Parameters of `nuxie/media`'s `picture` and `video`:
        // 0: model: string
        // 1: prompt: option<string>
        // 2: settings?
        // 3: references?
        let model = match args.first().and_then(|v| v.as_ref()) {
            Some(MediaValue::Text { value, .. }) => self.clone_media_text(value)?,
            _ => return Err(EvalError::Refused),
        };
        let prompt = match args.get(1).and_then(|v| v.as_ref()) {
            Some(MediaValue::Some(inner)) => match inner.as_ref() {
                MediaValue::Text { value, .. } => Some(self.clone_media_text(value)?),
                _ => return Err(EvalError::Refused),
            },
            Some(MediaValue::Text { value, .. }) => Some(self.clone_media_text(value)?),
            Some(MediaValue::None) | None => None,
            _ => return Err(EvalError::Refused),
        };
        let mut settings = BTreeMap::new();
        if let Some(Some(val)) = args.get(2) {
            self.extract_settings(val, &mut settings)?;
        }
        let mut references = Vec::new();
        if let Some(Some(val)) = args.get(3) {
            self.extract_references(val, &mut references)?;
        }

        let recipe = match kind {
            MediaKind::Picture => picture_recipe(&model, &settings, prompt.as_deref(), &references),
            MediaKind::Video => video_recipe(&model, &settings, prompt.as_deref(), &references),
            MediaKind::Model3d => model3d_recipe(&model, &settings, prompt.as_deref(), &references),
            MediaKind::Audio => audio_recipe(&model, &settings, prompt.as_deref(), &references),
        };
        if !self.meter.charge(recipe.len().max(1)) {
            return Err(EvalError::Refused);
        }
        let shape = match kind {
            MediaKind::Picture => self.media_picture_shape_id(),
            MediaKind::Video => self.media_video_shape_id(),
            MediaKind::Model3d => self.media_model3d_shape_id(),
            MediaKind::Audio => self.media_audio_shape_id(),
        };
        let Some(shape) = shape else {
            return Err(EvalError::Refused);
        };
        let build_record = |address: String, poster: Option<String>, width: u32, height: u32, seconds: f64, step_index: usize| {
            match kind {
                MediaKind::Picture => MediaValue::Record {
                    shape,
                    fields: vec![
                        MediaValue::Text { value: address, media_step: Some(step_index) },
                        MediaValue::Number(f64::from(width)),
                        MediaValue::Number(f64::from(height)),
                    ],
                },
                MediaKind::Video => MediaValue::Record {
                    shape,
                    fields: vec![
                        MediaValue::Text { value: address, media_step: Some(step_index) },
                        MediaValue::Text { value: poster.unwrap_or_default(), media_step: Some(step_index) },
                        MediaValue::Number(f64::from(width)),
                        MediaValue::Number(f64::from(height)),
                        MediaValue::Number(seconds),
                    ],
                },
                MediaKind::Model3d => MediaValue::Record {
                    shape,
                    fields: vec![
                        MediaValue::Text { value: address, media_step: Some(step_index) },
                    ],
                },
                MediaKind::Audio => MediaValue::Record {
                    shape,
                    fields: vec![
                        MediaValue::Text { value: address, media_step: Some(step_index) },
                        MediaValue::Number(seconds),
                    ],
                },
            }
        };
        if let Some(start) = dedup_from
            && let Some(slice) = self.media_steps.get(start..)
        {
            for (offset, existing) in slice.iter().enumerate() {
                if !self.meter.charge(1) {
                    return Err(EvalError::Refused);
                }
                if existing.kind == kind && existing.recipe == recipe {
                    let step_index = start.saturating_add(offset);
                    let address = self.clone_media_text(&existing.address)?;
                    let poster = match &existing.poster {
                        Some(p) => Some(self.clone_media_text(p)?),
                        None => None,
                    };
                    return Ok(build_record(address, poster, existing.width, existing.height, existing.seconds, step_index));
                }
            }
        }
        let resolved: Option<ResolvedMedia<'a>> = self
            .resolved_media
            .iter()
            .find(|entry| {
                if entry.recipe != recipe {
                    return false;
                }
                let ext = entry.path.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase());
                match (kind, ext.as_deref()) {
                    (
                        MediaKind::Picture,
                        Some("mp4" | "mov" | "webm" | "glb" | "mp3" | "wav" | "ogg" | "m4a" | "aac" | "flac"),
                    ) => false,
                    (
                        MediaKind::Video,
                        Some("png" | "jpg" | "jpeg" | "webp" | "glb" | "mp3" | "wav" | "ogg" | "m4a" | "aac" | "flac"),
                    ) => false,
                    (MediaKind::Model3d, Some("glb")) => true,
                    (MediaKind::Model3d, _) => false,
                    (MediaKind::Audio, Some("mp3" | "wav" | "ogg" | "m4a" | "aac" | "flac")) => true,
                    (MediaKind::Audio, _) => false,
                    _ => true,
                }
            })
            .copied();
        let (address, poster, poster_width, poster_height, poster_bytes, width, height, seconds, chosen, bytes) =
            match resolved {
                Some(entry) => {
                    let (poster, pw, ph, pb) = if kind == MediaKind::Video {
                        match entry.poster {
                            Some(p) => (Some(p.path.to_owned()), p.width, p.height, p.bytes),
                            None => (Some(format!("{}.poster.jpg", entry.path)), 0, 0, 0),
                        }
                    } else {
                        (None, 0, 0, 0)
                    };
                    let resolved_seconds = if matches!(kind, MediaKind::Video | MediaKind::Audio) && entry.duration_ms > 0 {
                        entry.duration_ms as f64 / 1000.0
                    } else {
                        0.0
                    };
                    (
                        entry.path.to_owned(),
                        poster,
                        pw,
                        ph,
                        pb,
                        entry.width,
                        entry.height,
                        resolved_seconds,
                        Some(entry.chosen.to_owned()),
                        entry.bytes,
                    )
                }
                None => match kind {
                    MediaKind::Picture => (format!("{MEDIA_STANDIN_PREFIX}{key}"), None, 0, 0, 0, 0, 0, 0.0, None, 0),
                    MediaKind::Video => (
                        format!("{MEDIA_STANDIN_PREFIX}{key}.mp4"),
                        Some(format!("{MEDIA_STANDIN_PREFIX}{key}.poster.jpg")),
                        0,
                        0,
                        0,
                        0,
                        0,
                        0.0,
                        None,
                        0,
                    ),
                    MediaKind::Model3d => (format!("{MEDIA_STANDIN_PREFIX}{key}.glb"), None, 0, 0, 0, 0, 0, 0.0, None, 0),
                    MediaKind::Audio => (format!("{MEDIA_STANDIN_PREFIX}{key}.mp3"), None, 0, 0, 0, 0, 0, 0.0, None, 0),
                },
            };
        let revision = picture_revision(&recipe, chosen.as_deref());
        let file = self.files.get(file_idx).map_or_else(String::new, |source| source.path.to_owned());
        let step_index = self.media_steps.len();
        let step_address = self.clone_media_text(&address)?;
        let step_poster = match &poster {
            Some(p) => Some(self.clone_media_text(p)?),
            None => None,
        };
        self.push_media_step(
            MediaStep {
                kind,
                key: key.to_owned(),
                resource: resource_name.to_owned(),
                step: let_name.map(str::to_owned),
                call: call_text.to_owned(),
                file,
                line: call_span.start.line,
                model,
                prompt,
                settings,
                references,
                recipe,
                revision,
                address: step_address,
                poster: step_poster,
                poster_width,
                poster_height,
                poster_bytes,
                width,
                height,
                seconds,
                chosen,
                bytes,
            },
            file_idx,
            call_span,
        );

        Ok(build_record(address, poster, width, height, seconds, step_index))
    }

    fn extract_settings(&self, value: &MediaValue, out: &mut BTreeMap<String, MediaSetting>) -> Result<(), EvalError> {
        let target = match value {
            MediaValue::Some(inner) => inner.as_ref(),
            other => other,
        };
        let MediaValue::Record { shape, fields } = target else { return Ok(()) };
        let Some(decl) = self.shapes.get(shape.0) else { return Ok(()) };
        for (field_decl, field_val) in decl.fields.iter().zip(fields.iter()) {
            if !self.meter.charge(1) {
                return Err(EvalError::Refused);
            }
            let name = field_decl.name.text.clone();
            if let Some(setting) = self.value_to_setting(field_val)? {
                out.insert(name, setting);
            }
        }
        Ok(())
    }

    fn value_to_setting(&self, value: &MediaValue) -> Result<Option<MediaSetting>, EvalError> {
        if !self.meter.charge(1) {
            return Err(EvalError::Refused);
        }
        match value {
            MediaValue::Text { value, .. } => Ok(Some(MediaSetting::Text(self.clone_media_text(value)?))),
            MediaValue::Number(n) => Ok(Some(MediaSetting::Number(*n))),
            MediaValue::Bool(b) => Ok(Some(MediaSetting::Bool(*b))),
            MediaValue::None => Ok(Some(MediaSetting::Null)),
            MediaValue::Some(inner) => self.value_to_setting(inner),
            MediaValue::Enum { word, .. } => Ok(Some(MediaSetting::Text(self.clone_media_text(word)?))),
            MediaValue::List(items) => {
                let mut list = Vec::with_capacity(items.len());
                for item in items {
                    if let Some(setting) = self.value_to_setting(item)? {
                        list.push(setting);
                    }
                }
                Ok(Some(MediaSetting::List(list)))
            }
            MediaValue::Record { shape, fields } => {
                let Some(decl) = self.shapes.get(shape.0) else {
                    return Ok(None);
                };
                let mut map = BTreeMap::new();
                for (field_decl, field_val) in decl.fields.iter().zip(fields.iter()) {
                    if let Some(setting) = self.value_to_setting(field_val)? {
                        map.insert(field_decl.name.text.clone(), setting);
                    }
                }
                Ok(Some(MediaSetting::Object(map)))
            }
        }
    }

    fn extract_references(&self, value: &MediaValue, out: &mut Vec<MediaReference>) -> Result<(), EvalError> {
        let target = match value {
            MediaValue::Some(inner) => inner.as_ref(),
            other => other,
        };
        let MediaValue::Record { shape, fields } = target else { return Ok(()) };
        let Some(decl) = self.shapes.get(shape.0) else { return Ok(()) };
        for (field_decl, field_val) in decl.fields.iter().zip(fields.iter()) {
            self.collect_reference_field(&field_decl.name.text, field_val, out)?;
        }
        Ok(())
    }

    fn collect_reference_field(&self, field_name: &str, value: &MediaValue, out: &mut Vec<MediaReference>) -> Result<(), EvalError> {
        let mut work = vec![value];
        while let Some(current) = work.pop() {
            if !self.meter.charge(1) {
                return Err(EvalError::Refused);
            }
            match current {
                MediaValue::Text { media_step: Some(step_idx), .. } => {
                    if let Some(step) = self.media_steps.get(*step_idx) {
                        out.push(MediaReference {
                            field: field_name.to_owned(),
                            from_step: step.key.clone(),
                            from_revision: step.revision.clone(),
                        });
                    }
                }
                MediaValue::Some(inner) => work.push(inner),
                MediaValue::List(items) => {
                    for item in items.iter().rev() {
                        work.push(item);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Charges the full tree size of `value` to `self.meter`, stopping at the
    /// first node that exhausts the budget.
    fn charge_media_value(&self, value: &MediaValue) -> Result<(), EvalError> {
        let mut work = vec![value];
        while let Some(current) = work.pop() {
            match current {
                MediaValue::Text { value, .. } => {
                    if !self.meter.charge(value.len().max(1)) {
                        return Err(EvalError::Refused);
                    }
                }
                MediaValue::Number(_) | MediaValue::Bool(_) | MediaValue::None => {
                    if !self.meter.charge(1) {
                        return Err(EvalError::Refused);
                    }
                }
                MediaValue::Some(inner) => {
                    if !self.meter.charge(1) {
                        return Err(EvalError::Refused);
                    }
                    work.push(inner);
                }
                MediaValue::Enum { word, .. } => {
                    if !self.meter.charge(word.len().max(1)) {
                        return Err(EvalError::Refused);
                    }
                }
                MediaValue::List(items) => {
                    if !self.meter.charge(items.len().max(1)) {
                        return Err(EvalError::Refused);
                    }
                    for item in items {
                        work.push(item);
                    }
                }
                MediaValue::Record { fields, .. } => {
                    if !self.meter.charge(fields.len().max(1)) {
                        return Err(EvalError::Refused);
                    }
                    for field in fields {
                        work.push(field);
                    }
                }
            }
        }
        Ok(())
    }

    /// The one helper every place in the media checker goes through to copy a
    /// [`MediaValue`], charging its full size to `self.meter` before cloning.
    fn clone_media_value(&self, value: &MediaValue) -> Result<MediaValue, EvalError> {
        self.charge_media_value(value)?;
        Ok(value.clone())
    }

    /// Charges `text.len()` (at least 1) before copying text into or out of a
    /// [`MediaValue`].
    fn clone_media_text(&self, text: &str) -> Result<String, EvalError> {
        if !self.meter.charge(text.len().max(1)) {
            return Err(EvalError::Refused);
        }
        Ok(text.to_owned())
    }

    /// Copies a [`MediaAsset`] while charging every contained [`MediaValue`]
    /// to `self.meter`.
    fn clone_media_asset(&self, asset: &MediaAsset) -> Result<MediaAsset, EvalError> {
        match asset {
            MediaAsset::Constant(val) => Ok(MediaAsset::Constant(self.clone_media_value(val)?)),
            MediaAsset::Table { selectors, cases } => {
                if !self.meter.charge(selectors.len().saturating_add(cases.len()).max(1)) {
                    return Err(EvalError::Refused);
                }
                let mut copied_cases = Vec::with_capacity(cases.len());
                for case in cases {
                    if !self.meter.charge(case.values.len().max(1)) {
                        return Err(EvalError::Refused);
                    }
                    let mut values = Vec::with_capacity(case.values.len());
                    for val in &case.values {
                        values.push(self.clone_media_value(val)?);
                    }
                    let result = self.clone_media_value(&case.result)?;
                    copied_cases.push(MediaCase { values, result });
                }
                Ok(MediaAsset::Table { selectors: selectors.clone(), cases: copied_cases })
            }
        }
    }

    /// Clones an evaluation environment while charging every [`MediaValue`]
    /// held in `locals`, `local_media_assets`, `matched`, `selector_values`,
    /// and `prop_values` through [`Self::clone_media_value`].
    fn clone_media_env<'e>(&self, env: &Env<'e>, bump_depth: bool) -> Result<Env<'e>, EvalError> {
        let base = env
            .locals
            .len()
            .saturating_add(env.runtime_locals.len())
            .saturating_add(env.matched.len())
            .saturating_add(env.selector_values.len())
            .saturating_add(env.prop_values.len())
            .saturating_add(env.component_state_values.len())
            .saturating_add(env.component_derive_values.len())
            .saturating_add(env.row_item_values.len())
            .saturating_add(env.local_media_assets.len())
            .saturating_add(1);
        if !self.meter.charge(base) {
            return Err(EvalError::Refused);
        }
        let mut locals = Vec::with_capacity(env.locals.len());
        for slot in &env.locals {
            locals.push(match slot {
                Some(val) => Some(self.clone_media_value(val)?),
                None => None,
            });
        }
        let mut local_media_assets = HashMap::with_capacity(env.local_media_assets.len());
        for (id, asset) in &env.local_media_assets {
            local_media_assets.insert(*id, self.clone_media_asset(asset)?);
        }
        let mut matched = HashMap::with_capacity(env.matched.len());
        for (id, val) in &env.matched {
            matched.insert(*id, self.clone_media_value(val)?);
        }
        let mut selector_values = HashMap::with_capacity(env.selector_values.len());
        for (sel, val) in &env.selector_values {
            selector_values.insert(*sel, self.clone_media_value(val)?);
        }
        let mut prop_values = HashMap::with_capacity(env.prop_values.len());
        for (key, val) in &env.prop_values {
            prop_values.insert(*key, self.clone_media_value(val)?);
        }
        let mut component_state_values = HashMap::with_capacity(env.component_state_values.len());
        for (key, val) in &env.component_state_values {
            component_state_values.insert(*key, self.clone_media_value(val)?);
        }
        let mut component_derive_values = HashMap::with_capacity(env.component_derive_values.len());
        for (key, val) in &env.component_derive_values {
            component_derive_values.insert(*key, self.clone_media_value(val)?);
        }
        let mut row_item_values = HashMap::with_capacity(env.row_item_values.len());
        for (key, val) in &env.row_item_values {
            row_item_values.insert(*key, self.clone_media_value(val)?);
        }
        Ok(Env {
            component: env.component,
            locals,
            local_media_assets,
            action_lets: env.action_lets,
            action_runtime_locals: env.action_runtime_locals,
            runtime_locals: env.runtime_locals.clone(),
            matched,
            selector_values,
            prop_values,
            component_state_values,
            component_derive_values,
            row_item_values,
            allow_finite_props: env.allow_finite_props,
            prod_only: env.prod_only,
            depth: if bump_depth { env.depth.saturating_add(1) } else { env.depth },
        })
    }

    /// Looks up the active case of a Level-2 [`MediaAsset::Table`] using
    /// `env.selector_values`, returning `EvalError::FiniteSelector` for the
    /// first unbound selector.
    fn lookup_media_table(&self, env: &Env<'_>, selectors: &[MediaSelector], cases: &[MediaCase]) -> Result<MediaValue, EvalError> {
        if !self.meter.charge(selectors.len().max(1)) {
            return Err(EvalError::Refused);
        }
        let mut current: Vec<&MediaValue> = Vec::with_capacity(selectors.len());
        for selector in selectors {
            let Some(val) = env.selector_values.get(selector) else {
                return Err(EvalError::FiniteSelector { selector: *selector });
            };
            current.push(val);
        }
        for case in cases {
            if !self.meter.charge(1) {
                return Err(EvalError::Refused);
            }
            if case.values.len() != current.len() {
                continue;
            }
            let mut all_match = true;
            for (expected, actual) in case.values.iter().zip(current.iter()) {
                if !self.values_equal(expected, actual)? {
                    all_match = false;
                    break;
                }
            }
            if all_match {
                return self.clone_media_value(&case.result);
            }
        }
        Err(EvalError::Refused)
    }

    fn eval_expr(&self, env: &Env<'_>, expr: &Expr, file: usize) -> Result<MediaValue, EvalError> {
        self.eval_expr_at(env, expr, file, 0)
    }

    fn eval_expr_at(&self, env: &Env<'_>, expr: &Expr, file: usize, eval_depth: usize) -> Result<MediaValue, EvalError> {
        if !self.meter.charge(1) {
            return Err(EvalError::Refused);
        }
        if env.depth >= MAX_EVAL_DEPTH || eval_depth >= MAX_EMIT_DEPTH {
            return Err(self.unsupported(file, expr.span, "value"));
        }
        let next_depth = eval_depth.saturating_add(1);
        match &expr.kind {
            ExprKind::Text(text) => Ok(MediaValue::Text { value: self.clone_media_text(text)?, media_step: None }),
            ExprKind::Number(n) => Ok(MediaValue::Number(*n)),
            ExprKind::Boolean(b) => Ok(MediaValue::Bool(*b)),
            ExprKind::None => Ok(MediaValue::None),
            ExprKind::List(items) => {
                if !self.meter.charge(items.len()) {
                    return Err(EvalError::Refused);
                }
                let mut evaluated = Vec::with_capacity(items.len());
                for item in items {
                    evaluated.push(self.eval_expr_at(env, item, file, next_depth)?);
                }
                Ok(MediaValue::List(evaluated))
            }
            ExprKind::Template(parts) => {
                let mut out = String::new();
                for part in parts {
                    if !self.meter.charge(1) {
                        return Err(EvalError::Refused);
                    }
                    match part {
                        Part::Text(text) => {
                            if !self.meter.charge(text.len()) {
                                return Err(EvalError::Refused);
                            }
                            out.push_str(text);
                        }
                        Part::Value(inner) => {
                            let val = self.eval_expr_at(env, inner, file, next_depth)?;
                            self.charge_media_value(&val)?;
                            let Some(text) = val.as_template_text() else {
                                return Err(self.unsupported(file, inner.span, "value"));
                            };
                            if !self.meter.charge(text.len()) {
                                return Err(EvalError::Refused);
                            }
                            out.push_str(&text);
                        }
                    }
                }
                Ok(MediaValue::Text { value: out, media_step: None })
            }
            ExprKind::As(inner) => {
                let val = self.eval_expr_at(env, inner, file, next_depth)?;
                let coerce_inner = |target_ty: &Ty, v: MediaValue| -> MediaValue {
                    match (target_ty, v) {
                        (Ty::Text, MediaValue::Enum { word, .. }) => MediaValue::Text { value: word, media_step: None },
                        (Ty::Enum(target), MediaValue::Enum { of, word, value }) if *target != of => {
                            let new_idx = self.member_of(*target, &word).unwrap_or(value);
                            MediaValue::Enum { of: *target, value: new_idx, word }
                        }
                        (_, other) => other,
                    }
                };
                match (&expr.ty, &inner.ty) {
                    (Ty::Optional(target_inner), other) if !matches!(other, Ty::Optional(_)) => {
                        Ok(MediaValue::Some(Box::new(coerce_inner(target_inner, val))))
                    }
                    (Ty::Optional(target_inner), Ty::Optional(_)) => match val {
                        MediaValue::Some(boxed) => Ok(MediaValue::Some(Box::new(coerce_inner(target_inner, *boxed)))),
                        other => Ok(other),
                    },
                    (target_ty, _) => Ok(coerce_inner(target_ty, val)),
                }
            }
            ExprKind::Unwrap(inner) => match self.eval_expr_at(env, inner, file, next_depth)? {
                MediaValue::Some(v) => Ok(*v),
                other => Ok(other),
            },
            ExprKind::Not(inner) => match self.eval_expr_at(env, inner, file, next_depth)? {
                MediaValue::Bool(b) => Ok(MediaValue::Bool(!b)),
                _ => Err(self.unsupported(file, expr.span, "value")),
            },
            ExprKind::Negative(inner) => match self.eval_expr_at(env, inner, file, next_depth)? {
                MediaValue::Number(n) => Ok(MediaValue::Number(-n)),
                _ => Err(self.unsupported(file, expr.span, "value")),
            },
            ExprKind::Binary { operator, left, right } => {
                let lhs = self.eval_expr_at(env, left, file, next_depth)?;
                match (*operator, &lhs) {
                    (Operator::And, MediaValue::Bool(false)) => return Ok(MediaValue::Bool(false)),
                    (Operator::Or, MediaValue::Bool(true)) => return Ok(MediaValue::Bool(true)),
                    _ => {}
                }
                let rhs = self.eval_expr_at(env, right, file, next_depth)?;
                self.eval_binary(*operator, lhs, rhs, file, expr.span)
            }
            ExprKind::If { condition, then, otherwise } => match self.eval_expr_at(env, condition, file, next_depth)? {
                MediaValue::Bool(true) => self.eval_expr_at(env, then, file, next_depth),
                MediaValue::Bool(false) => self.eval_expr_at(env, otherwise, file, next_depth),
                _ => Err(self.unsupported(file, condition.span, "condition")),
            },
            ExprKind::Match { value, cases } => {
                let subject = self.eval_expr_at(env, value, file, next_depth)?;
                for case in cases {
                    if !self.meter.charge(1) {
                        return Err(EvalError::Refused);
                    }
                    if self.pattern_matches(&case.pattern, &subject) {
                        let mut next_env = self.clone_media_env(env, true)?;
                        if let Some(id) = case.declares {
                            let inner = match subject {
                                MediaValue::Some(v) => *v,
                                other => other,
                            };
                            next_env.matched.insert(id, inner);
                        }
                        return self.eval_expr_at(&next_env, &case.value, file, next_depth);
                    }
                }
                Err(self.unsupported(file, expr.span, "match"))
            }
            ExprKind::Field { of, field } => {
                let base = self.eval_expr_at(env, of, file, next_depth)?;
                match (base, field) {
                    (MediaValue::Record { fields, .. }, Field::Shape { index, .. }) => fields
                        .into_iter()
                        .nth(*index)
                        .ok_or_else(|| self.unsupported(file, expr.span, "field")),
                    _ => Err(self.unsupported(file, expr.span, "field")),
                }
            }
            ExprKind::Call(call) => self.eval_call(env, call, &expr.ty, expr.span, file, next_depth),
            ExprKind::Read(read) => self.eval_read(env, read, &expr.ty, expr.span, file, next_depth),
            ExprKind::Given { value, equal } => {
                let val = self.eval_expr_at(env, value, file, next_depth)?;
                let is_none = matches!(val, MediaValue::None);
                Ok(MediaValue::Bool(if *equal { is_none } else { !is_none }))
            }
            ExprKind::Index { .. } => Err(self.unsupported(file, expr.span, "index")),
            ExprKind::IsVariant { .. } => Err(self.unsupported(file, expr.span, "is")),
            ExprKind::Duration(_) => Err(self.unsupported(file, expr.span, "duration")),
            ExprKind::Refused => Err(EvalError::Refused),
        }
    }

    fn eval_call(&self, env: &Env<'_>, call: &Call, ty: &Ty, span: Span, file: usize, eval_depth: usize) -> Result<MediaValue, EvalError> {
        if !self.meter.charge(1) {
            return Err(EvalError::Refused);
        }
        match call {
            Call::Shape { shape, spread, fields } => {
                if !self.meter.charge(fields.len()) {
                    return Err(EvalError::Refused);
                }
                let src_fields = match spread {
                    Some(base) => match self.eval_expr_at(env, base, file, eval_depth)? {
                        MediaValue::Record { fields, .. } => Some(fields),
                        _ => return Err(EvalError::Refused),
                    },
                    None => None,
                };
                let mut evaluated = Vec::with_capacity(fields.len());
                for field in fields {
                    let value = match field {
                        crate::checked::ShapeField::Explicit(expr) => self.eval_expr_at(env, expr, file, eval_depth)?,
                        crate::checked::ShapeField::Copied { src_index, .. } => {
                            let Some(copied) = src_fields.as_ref().and_then(|src| src.get(*src_index)) else {
                                return Err(EvalError::Refused);
                            };
                            self.clone_media_value(copied)?
                        }
                    };
                    evaluated.push(value);
                }
                Ok(MediaValue::Record { shape: *shape, fields: evaluated })
            }
            Call::Function { function, arguments } => {
                let Some(info) = self.functions.get(function.0) else {
                    return Err(EvalError::Refused);
                };
                let Some(body) = &info.body else {
                    return Err(EvalError::Refused);
                };
                if !self.meter.charge(info.signature.parameters.len().saturating_add(arguments.len())) {
                    return Err(EvalError::Refused);
                }
                let mut fn_env = Env {
                    component: None,
                    locals: vec![None; info.signature.parameters.len()],
                    depth: env.depth.saturating_add(1),
                    ..Env::default()
                };
                for arg in arguments {
                    if !self.meter.charge(1) {
                        return Err(EvalError::Refused);
                    }
                    let To::Parameter(slot) = arg.to;
                    let val = self.eval_expr_at(env, &arg.value, file, eval_depth)?;
                    if let Some(target) = fn_env.locals.get_mut(slot) {
                        *target = Some(val);
                    }
                }
                self.eval_expr_at(&fn_env, body, info.file, eval_depth)
            }
            _ => Err(EvalError::Runtime {
                name: self.written_at(file, span).unwrap_or("value").to_owned(),
                ty: Some(ty.clone()),
                at: span,
                file,
            }),
        }
    }

    fn eval_read(&self, env: &Env<'_>, read: &Read, ty: &Ty, span: Span, file: usize, eval_depth: usize) -> Result<MediaValue, EvalError> {
        if !self.meter.charge(1) {
            return Err(EvalError::Refused);
        }
        match read {
            Read::Parameter(idx) | Read::Let(idx) => {
                if matches!(read, Read::Let(_))
                    && let Some(let_expr) = env.action_lets.and_then(|lets| lets.get(idx))
                {
                    let next_depth = eval_depth.saturating_add(1);
                    if next_depth >= MAX_EMIT_DEPTH {
                        return Err(self.unsupported(file, span, "value"));
                    }
                    return self.eval_expr_at(env, let_expr, file, next_depth);
                }
                if let Some(asset) = env.local_media_assets.get(idx) {
                    return match asset {
                        MediaAsset::Constant(val) => self.clone_media_value(val),
                        MediaAsset::Table { selectors, cases } => self.lookup_media_table(env, selectors, cases),
                    };
                }
                if let Some((name, local_ty, _, _)) = env
                    .runtime_locals
                    .get(idx)
                    .or_else(|| env.action_runtime_locals.and_then(|locals| locals.get(idx)))
                {
                    let effective_ty = local_ty.as_ref().unwrap_or(ty);
                    if let Some(finite_ty) = self.finite_ty(effective_ty) {
                        let selector = MediaSelector::Local { index: *idx, ty: finite_ty };
                        if let Some(bound) = env.selector_values.get(&selector) {
                            return self.clone_media_value(bound);
                        }
                        return Err(EvalError::FiniteSelector { selector });
                    }
                    return Err(EvalError::Runtime {
                        name: name.clone(),
                        ty: local_ty.clone().or_else(|| Some(ty.clone())),
                        at: span,
                        file,
                    });
                }
                let Some(val) = env.locals.get(*idx).and_then(|v| v.as_ref()) else {
                    if env.allow_finite_props && matches!(read, Read::Parameter(_)) {
                        if let Some(bound) = env.row_item_values.get(idx) {
                            return self.clone_media_value(bound);
                        }
                        if idx % 2 == 0
                            && let Some(Some(vals)) = self.view_row_media.get(*idx / 2)
                            && !vals.is_empty()
                        {
                            return Err(EvalError::FiniteRowItem { param: *idx });
                        }
                    }
                    return Err(EvalError::Runtime {
                        name: self.written_at(file, span).unwrap_or("value").to_owned(),
                        ty: Some(ty.clone()),
                        at: span,
                        file,
                    });
                };
                self.clone_media_value(val)
            }
            Read::Matched(id) => {
                if let Some(val) = env.matched.get(id) {
                    return self.clone_media_value(val);
                }
                if env.allow_finite_props
                    && let Some(Some(subject_expr)) = self.matched.get(*id)
                {
                    let next_depth = eval_depth.saturating_add(1);
                    if next_depth >= MAX_EMIT_DEPTH {
                        return Err(self.unsupported(file, span, "value"));
                    }
                    return match self.eval_expr_at(env, subject_expr, file, next_depth)? {
                        MediaValue::Some(inner) => Ok(*inner),
                        MediaValue::None => Err(EvalError::UnreachableBranch),
                        other => Ok(other),
                    };
                }
                Err(self.unsupported(file, span, "value"))
            }
            Read::Value { of, value } => {
                let word = self
                    .sets
                    .get(of.set)
                    .and_then(|set| set.members.get(*value))
                    .map_or("", String::as_str);
                Ok(MediaValue::Enum { of: *of, value: *value, word: self.clone_media_text(word)? })
            }
            Read::Derive(idx) => {
                let comp = env.component.unwrap_or(self.root);
                if comp == self.root
                    && let Some(finite_ty) = self.finite_ty(ty)
                {
                    let selector = MediaSelector::Derive { index: *idx, ty: finite_ty };
                    if let Some(bound) = env.selector_values.get(&selector) {
                        return self.clone_media_value(bound);
                    }
                } else if comp != self.root
                    && env.allow_finite_props
                    && let Some(bound) = env.component_derive_values.get(&(comp, *idx))
                {
                    return self.clone_media_value(bound);
                }
                let info = self.components.get(comp).ok_or(EvalError::Refused)?;
                let body = info.derive_values.get(*idx).and_then(|v| v.as_ref()).ok_or(EvalError::Refused)?;
                let mut next_env = self.clone_media_env(env, true)?;
                next_env.component = Some(comp);
                next_env.locals.clear();
                next_env.local_media_assets.clear();
                next_env.runtime_locals.clear();
                next_env.matched.clear();
                match self.eval_expr_at(&next_env, body, info.file, eval_depth) {
                    Ok(val) => Ok(val),
                    Err(err @ EvalError::Runtime { .. }) => {
                        if comp == self.root
                            && let Some(finite_ty) = self.finite_ty(ty)
                        {
                            Err(EvalError::FiniteSelector {
                                selector: MediaSelector::Derive { index: *idx, ty: finite_ty },
                            })
                        } else if comp != self.root
                            && env.allow_finite_props
                            && let Some(finite_ty) = self.finite_ty(ty)
                        {
                            Err(EvalError::FiniteComponentDerive {
                                component: comp,
                                index: *idx,
                                ty: finite_ty,
                            })
                        } else {
                            Err(err)
                        }
                    }
                    Err(other) => Err(other),
                }
            }
            Read::Fact(fact_id) => {
                let info = self.facts.get(fact_id.0).ok_or(EvalError::Refused)?;
                let body = info.value.as_ref().ok_or(EvalError::Refused)?;
                let next_env = Env {
                    component: None,
                    depth: env.depth.saturating_add(1),
                    ..Env::default()
                };
                self.eval_expr_at(&next_env, body, info.file, eval_depth)
            }
            Read::Asked(idx) => {
                let read = self
                    .components
                    .get(self.root)
                    .and_then(|root| root.reads.get(*idx))
                    .ok_or(EvalError::Refused)?;
                match &read.media_asset {
                    Some(MediaAsset::Constant(val)) => self.clone_media_value(val),
                    Some(MediaAsset::Table { selectors, cases }) => self.lookup_media_table(env, selectors, cases),
                    None => {
                        if let Some(finite_ty) = self.finite_ty(ty) {
                            let selector = MediaSelector::Asked { index: *idx, ty: finite_ty };
                            if let Some(bound) = env.selector_values.get(&selector) {
                                return self.clone_media_value(bound);
                            }
                            return Err(EvalError::FiniteSelector { selector });
                        }
                        Err(EvalError::Runtime {
                            name: read.name.text.clone(),
                            ty: Some(ty.clone()),
                            at: span,
                            file,
                        })
                    }
                }
            }
            Read::Prop(idx) => {
                let comp = env.component.unwrap_or(self.root);
                if let Some(bound) = env.prop_values.get(&(comp, *idx)) {
                    return self.clone_media_value(bound);
                }
                let props_map = if env.prod_only { &self.prod_media_props } else { &self.media_props };
                match props_map.get(&(comp, *idx)) {
                    Some(MediaPropValues::Known(vals)) => {
                        if vals.len() == 1
                            && let Some(only) = vals.first()
                        {
                            return self.clone_media_value(only);
                        }
                        if env.allow_finite_props && !vals.is_empty() {
                            return Err(EvalError::FiniteProp { component: comp, index: *idx });
                        }
                    }
                    Some(MediaPropValues::Dynamic) => {
                        if env.allow_finite_props && self.finite_ty(ty).is_some() {
                            return Err(EvalError::FiniteProp { component: comp, index: *idx });
                        }
                    }
                    None => {
                        // `None` means Bottom (no caller supplies this prop —
                        // e.g. unreachable after dead-branch pruning, or
                        // preview-only in `prod_only` mode), never Top
                        // (`Dynamic`). Only expand a finite domain when the
                        // component is actually reachable in non-`prod_only`
                        // mode (such as an entry-point root prop).
                        if !env.prod_only
                            && env.allow_finite_props
                            && self.media_reachable_components.contains(&comp)
                            && self.finite_ty(ty).is_some()
                        {
                            return Err(EvalError::FiniteProp { component: comp, index: *idx });
                        }
                    }
                }
                let name = self
                    .components
                    .get(comp)
                    .and_then(|info| info.props.get(*idx))
                    .map_or("prop", |prop| prop.name.text.as_str())
                    .to_owned();
                Err(EvalError::Runtime { name, ty: Some(ty.clone()), at: span, file })
            }
            Read::State(idx) => {
                let comp = env.component.unwrap_or(self.root);
                if comp == self.root
                    && let Some(finite_ty) = self.finite_ty(ty)
                {
                    let selector = MediaSelector::State { index: *idx, ty: finite_ty };
                    if let Some(bound) = env.selector_values.get(&selector) {
                        return self.clone_media_value(bound);
                    }
                    return Err(EvalError::FiniteSelector { selector });
                }
                if comp != self.root
                    && env.allow_finite_props
                    && let Some(finite_ty) = self.finite_ty(ty)
                {
                    if let Some(bound) = env.component_state_values.get(&(comp, *idx)) {
                        return self.clone_media_value(bound);
                    }
                    return Err(EvalError::FiniteComponentState {
                        component: comp,
                        index: *idx,
                        ty: finite_ty,
                    });
                }
                let name = self
                    .components
                    .get(comp)
                    .and_then(|info| info.state_syntax.get(*idx))
                    .map_or("state", |state| state.name.text.as_str())
                    .to_owned();
                Err(EvalError::Runtime { name, ty: Some(ty.clone()), at: span, file })
            }
            Read::Mutation(idx) => {
                let name = self
                    .components
                    .get(self.root)
                    .and_then(|info| info.mutation_syntax.get(*idx))
                    .map_or("mutation", |m| m.name.text.as_str())
                    .to_owned();
                Err(EvalError::Runtime { name, ty: Some(ty.clone()), at: span, file })
            }
            Read::Resource(id) => {
                let name = self
                    .resources
                    .get(id.0)
                    .map_or("resource", |res| res.syntax.name.text.as_str())
                    .to_owned();
                Err(EvalError::Runtime { name, ty: Some(ty.clone()), at: span, file })
            }
            Read::AppOpen => {
                let selector = MediaSelector::Here;
                if let Some(bound) = env.selector_values.get(&selector) {
                    return self.clone_media_value(bound);
                }
                Err(EvalError::FiniteSelector { selector })
            }
        }
    }

    /// Indexes folder picture assets (`AssetKind::Picture`) once under
    /// `self.meter`, keeping the first row for duplicate paths (matching
    /// `asset_row`'s first-row-wins semantics, `UNIV-8327`).
    pub(super) fn index_folder_pictures(&mut self) {
        self.folder_pictures = crate::hashed::HashMap::new();
        self.folder_videos = crate::hashed::HashMap::new();
        self.folder_model3ds = crate::hashed::HashMap::new();
        self.folder_audios = crate::hashed::HashMap::new();
        self.fn_proj_summaries.borrow_mut().clear();
        for (idx, asset) in self.meter.each(self.assets.iter().enumerate()) {
            match asset.kind {
                crate::AssetKind::Picture { .. } => {
                    if !self.meter.charge(asset.path.len().max(1)) {
                        return;
                    }
                    self.folder_pictures.entry(asset.path).or_insert(idx);
                }
                crate::AssetKind::Video { .. } => {
                    if !self.meter.charge(asset.path.len().max(1)) {
                        return;
                    }
                    self.folder_videos.entry(asset.path).or_insert(idx);
                }
                crate::AssetKind::Model3d => {
                    if !self.meter.charge(asset.path.len().max(1)) {
                        return;
                    }
                    self.folder_model3ds.entry(asset.path).or_insert(idx);
                }
                crate::AssetKind::Audio => {
                    if !self.meter.charge(asset.path.len().max(1)) {
                        return;
                    }
                    self.folder_audios.entry(asset.path).or_insert(idx);
                }
                _ => {}
            }
        }
    }

    fn has_folder_media(&self) -> bool {
        !self.folder_pictures.is_empty() || !self.folder_videos.is_empty()
    }

    fn folder_media_index(&self, path: &str) -> Option<usize> {
        self.folder_pictures.get(path).or_else(|| self.folder_videos.get(path)).copied()
    }

    fn folder_media_index_in(&self, file: usize, path: &str) -> Option<usize> {
        if let Some(pkg) = self
            .files
            .get(file)
            .filter(|info| info.external)
            .and_then(|info| info.package)
        {
            if path.starts_with(crate::library::PACKAGE_ASSET_PREFIX) {
                return self.folder_media_index(path);
            }
            let canonical = crate::library::package_asset_path(pkg, path);
            return self.folder_media_index(canonical.as_str());
        }
        self.folder_media_index(path)
    }

    fn folder_picture_in(&self, file: usize, path: &str) -> Option<(usize, String)> {
        if let Some(pkg) = self
            .files
            .get(file)
            .filter(|info| info.external)
            .and_then(|info| info.package)
        {
            if path.starts_with(crate::library::PACKAGE_ASSET_PREFIX) {
                return self.folder_pictures.get(path).map(|&idx| (idx, path.to_owned()));
            }
            let canonical = crate::library::package_asset_path(pkg, path);
            return self.folder_pictures.get(canonical.as_str()).map(|&idx| (idx, canonical));
        }
        self.folder_pictures.get(path).map(|&idx| (idx, path.to_owned()))
    }

    fn folder_video_in(&self, file: usize, path: &str) -> Option<(usize, String)> {
        if let Some(pkg) = self
            .files
            .get(file)
            .filter(|info| info.external)
            .and_then(|info| info.package)
        {
            if path.starts_with(crate::library::PACKAGE_ASSET_PREFIX) {
                return self.folder_videos.get(path).map(|&idx| (idx, path.to_owned()));
            }
            let canonical = crate::library::package_asset_path(pkg, path);
            return self.folder_videos.get(canonical.as_str()).map(|&idx| (idx, canonical));
        }
        self.folder_videos.get(path).map(|&idx| (idx, path.to_owned()))
    }

    /// Walks `val` (metered, bounded by `MAX_EMIT_DEPTH`) and inserts every
    /// matching folder picture or video asset index into `out`, resolving
    /// package-relative paths against `file`'s owning external package.
    fn collect_media_value_folder_pictures(&self, file: usize, val: &MediaValue, depth: usize, out: &mut BTreeSet<usize>) {
        self.collect_media_value_projected_folder_pictures(file, val, &[], depth, out);
    }

    /// Walks `val` along checked field-projection stack `proj` (innermost-last
    /// `(shape_id, field_index)`) and inserts matching folder picture indices
    /// into `out` (`UNIV-8327`), resolving package-relative paths against `file`.
    fn collect_media_value_projected_folder_pictures(
        &self,
        file: usize,
        val: &MediaValue,
        proj: &[(usize, usize)],
        depth: usize,
        out: &mut BTreeSet<usize>,
    ) {
        if !self.has_folder_media() || depth >= MAX_EMIT_DEPTH || !self.meter.charge(1) {
            return;
        }
        let next_depth = depth.saturating_add(1);
        if let Some((&(proj_shape, field_idx), rest)) = proj.split_last() {
            match val {
                MediaValue::Record { shape, fields } => {
                    if shape.0 == proj_shape
                        && let Some(field) = fields.get(field_idx)
                    {
                        self.collect_media_value_projected_folder_pictures(file, field, rest, next_depth, out);
                    }
                }
                MediaValue::Some(inner) => {
                    self.collect_media_value_projected_folder_pictures(file, inner, proj, next_depth, out);
                }
                MediaValue::List(items) => {
                    for item in items {
                        if !self.meter.charge(1) {
                            return;
                        }
                        self.collect_media_value_projected_folder_pictures(file, item, proj, next_depth, out);
                    }
                }
                _ => {}
            }
            return;
        }
        match val {
            MediaValue::Text { value, media_step: None } => {
                if self.meter.charge(value.len().max(1))
                    && let Some(idx) = self.folder_media_index_in(file, value.as_str())
                {
                    out.insert(idx);
                }
            }
            MediaValue::Enum { word, .. } => {
                if self.meter.charge(word.len().max(1))
                    && let Some(idx) = self.folder_media_index_in(file, word.as_str())
                {
                    out.insert(idx);
                }
            }
            MediaValue::Some(inner) => self.collect_media_value_projected_folder_pictures(file, inner, &[], next_depth, out),
            MediaValue::List(items) => {
                for item in items {
                    if !self.meter.charge(1) {
                        return;
                    }
                    self.collect_media_value_projected_folder_pictures(file, item, &[], next_depth, out);
                }
            }
            MediaValue::Record { fields, .. } => {
                for field in fields {
                    if !self.meter.charge(1) {
                        return;
                    }
                    self.collect_media_value_projected_folder_pictures(file, field, &[], next_depth, out);
                }
            }
            _ => {}
        }
    }

    /// Walks `val` along syntax field-name projection stack `field_proj`
    /// (innermost-last field names) and inserts matching folder picture indices
    /// into `out` (`UNIV-8327`).
    fn collect_media_value_syn_projected_folder_pictures(
        &self,
        file: usize,
        val: &MediaValue,
        field_proj: &[&str],
        depth: usize,
        out: &mut BTreeSet<usize>,
    ) {
        if !self.has_folder_media() || depth >= MAX_EMIT_DEPTH || !self.meter.charge(1) {
            return;
        }
        let next_depth = depth.saturating_add(1);
        if let Some((&wanted_field, rest)) = field_proj.split_last() {
            match val {
                MediaValue::Record { shape, fields } => {
                    if let Some(decl) = self.shapes.get(shape.0)
                        && self.meter.charge(decl.fields.len().max(1))
                        && let Some(field_idx) = decl.fields.iter().position(|f| f.name.text == wanted_field)
                        && let Some(field) = fields.get(field_idx)
                    {
                        self.collect_media_value_syn_projected_folder_pictures(file, field, rest, next_depth, out);
                    }
                }
                MediaValue::Some(inner) => {
                    self.collect_media_value_syn_projected_folder_pictures(file, inner, field_proj, next_depth, out);
                }
                MediaValue::List(items) => {
                    for item in items {
                        if !self.meter.charge(1) {
                            return;
                        }
                        self.collect_media_value_syn_projected_folder_pictures(file, item, field_proj, next_depth, out);
                    }
                }
                _ => {}
            }
            return;
        }
        self.collect_media_value_projected_folder_pictures(file, val, &[], next_depth, out);
    }

    /// Translates a syntax field-name projection stack (innermost-last) against
    /// a checked type `ty` (peeling `List` / `Optional` wrappers) into a
    /// checked `(shape_id, field_index)` projection stack (innermost-last).
    fn resolve_syn_field_proj(&self, ty: &Ty, field_proj: &[&str]) -> Option<Vec<(usize, usize)>> {
        if field_proj.is_empty() {
            return Some(Vec::new());
        }
        let mut cur_ty = ty;
        let mut forward: Vec<(usize, usize)> = Vec::with_capacity(field_proj.len());
        for &field_name in field_proj.iter().rev() {
            if !self.meter.charge(1) {
                return None;
            }
            let mut peel_depth = 0usize;
            while peel_depth < MAX_EMIT_DEPTH {
                if !self.meter.charge(1) {
                    return None;
                }
                match cur_ty {
                    Ty::List(inner) | Ty::Optional(inner) => {
                        cur_ty = inner;
                        peel_depth = peel_depth.saturating_add(1);
                    }
                    _ => break,
                }
            }
            let Ty::Shape(shape_id) = cur_ty else {
                return None;
            };
            let decl = self.shapes.get(shape_id.0)?;
            if !self.meter.charge(decl.fields.len().max(1)) {
                return None;
            }
            let field_idx = decl.fields.iter().position(|f| f.name.text == field_name)?;
            let field_decl = decl.fields.get(field_idx)?;
            forward.push((shape_id.0, field_idx));
            cur_ty = &field_decl.ty;
        }
        forward.reverse();
        Some(forward)
    }

    /// Looks up production folder pictures for `(comp, prop_idx)` along checked
    /// field-projection stack `proj` (innermost-last `(shape_id, field_idx)`).
    fn lookup_prop_folder_pictures(
        &self,
        comp: usize,
        prop_idx: usize,
        proj: &[(usize, usize)],
        out: &mut BTreeSet<usize>,
    ) {
        let Some(by_path) = self.prop_folder_pictures.get(&(comp, prop_idx)) else {
            return;
        };
        if let Some(pics) = by_path.get(proj) {
            for &idx in pics {
                if !self.meter.charge(1) {
                    return;
                }
                out.insert(idx);
            }
            return;
        }
        if proj.is_empty() {
            for pics in by_path.values() {
                if !self.meter.charge(1) {
                    return;
                }
                for &idx in pics {
                    if !self.meter.charge(1) {
                        return;
                    }
                    out.insert(idx);
                }
            }
        } else if let Some(fallback) = by_path.get(&[][..]) {
            for &idx in fallback {
                if !self.meter.charge(1) {
                    return;
                }
                out.insert(idx);
            }
        }
    }

    /// Enumerates all leaf string/enum field-projection paths reachable inside
    /// `ty` (peeling `List`/`Optional` wrappers), returning each path in both
    /// checked `(shape_id, field_idx)` and syntax field-name forms (both
    /// innermost-last). Returns `None` if the type exceeds `MAX_PROP_CANDIDATES`
    /// leaf paths or `MAX_EMIT_DEPTH` nesting, signaling the caller to fall back
    /// to a flattened `[]` entry.
    fn collect_ty_picture_field_paths<'b>(
        &'b self,
        ty: &'b Ty,
    ) -> Option<Vec<(Vec<(usize, usize)>, Vec<&'b str>)>> {
        let mut out: Vec<(Vec<(usize, usize)>, Vec<&'b str>)> = Vec::new();
        let mut work: Vec<(&'b Ty, Vec<(usize, usize)>, Vec<&'b str>, Vec<usize>)> =
            vec![(ty, Vec::new(), Vec::new(), Vec::new())];
        while let Some((mut cur_ty, checked_fwd, syn_fwd, seen_shapes)) = work.pop() {
            if !self.meter.charge(1) {
                return None;
            }
            let mut peel_depth = 0usize;
            while peel_depth < MAX_EMIT_DEPTH {
                if !self.meter.charge(1) {
                    return None;
                }
                match cur_ty {
                    Ty::List(inner) | Ty::Optional(inner) => {
                        cur_ty = inner;
                        peel_depth = peel_depth.saturating_add(1);
                    }
                    _ => break,
                }
            }
            match cur_ty {
                Ty::Text | Ty::Enum(_) => {
                    if out.len() >= MAX_PROP_CANDIDATES {
                        return None;
                    }
                    let mut checked_proj = checked_fwd;
                    checked_proj.reverse();
                    let mut syn_proj = syn_fwd;
                    syn_proj.reverse();
                    out.push((checked_proj, syn_proj));
                }
                Ty::Shape(shape_id) => {
                    if checked_fwd.len() >= MAX_EMIT_DEPTH || seen_shapes.contains(&shape_id.0) {
                        return None;
                    }
                    let Some(decl) = self.shapes.get(shape_id.0) else {
                        continue;
                    };
                    let mut next_seen = seen_shapes;
                    next_seen.push(shape_id.0);
                    for (field_idx, field) in decl.fields.iter().enumerate() {
                        if !self.meter.charge(1) {
                            return None;
                        }
                        if out.len().saturating_add(work.len()) >= MAX_PROP_CANDIDATES {
                            return None;
                        }
                        let mut next_checked = checked_fwd.clone();
                        next_checked.push((shape_id.0, field_idx));
                        let mut next_syn = syn_fwd.clone();
                        next_syn.push(field.name.text.as_str());
                        work.push((&field.ty, next_checked, next_syn, next_seen.clone()));
                    }
                }
                _ => {}
            }
        }
        Some(out)
    }

    /// Returns true if `expr` reads a `prop` or `derive` of `caller` (directly
    /// or via an enclosing `for`/`match` local), so caller-scoped folder
    /// picture indices from `prop_folder_pictures` are propagated intact across
    /// component/package boundaries rather than re-resolving raw string values
    /// in `caller`'s own file scope.
    fn syn_expr_reads_prop(
        &self,
        caller: usize,
        expr: &'a syn::Expr,
        row_local_sources: &[(&'a str, ScanRowPicSource<'a>)],
        depth: usize,
    ) -> bool {
        if depth >= MAX_EMIT_DEPTH || !self.meter.charge(1) {
            return false;
        }
        let next_depth = depth.saturating_add(1);
        match &expr.kind {
            syn::ExprKind::Name(name) => {
                for (pos, (local_name, source)) in row_local_sources.iter().enumerate().rev() {
                    if !self.meter.charge(1) {
                        return false;
                    }
                    if *local_name == name.as_str() {
                        return match source {
                            ScanRowPicSource::Expr(src_expr) => self.syn_expr_reads_prop(
                                caller,
                                src_expr,
                                &row_local_sources[..pos],
                                next_depth,
                            ),
                            ScanRowPicSource::Values(_) | ScanRowPicSource::Empty => false,
                        };
                    }
                }
                self.components
                    .get(caller)
                    .and_then(|info| info.members.get(name.as_str()))
                    .is_some_and(|m| matches!(m, Member::Prop(_) | Member::Derive(_)))
            }
            syn::ExprKind::Field { of, .. }
            | syn::ExprKind::Index { of, .. }
            | syn::ExprKind::Not(of)
            | syn::ExprKind::Negative(of) => {
                self.syn_expr_reads_prop(caller, of, row_local_sources, next_depth)
            }
            syn::ExprKind::List(items) => {
                for item in items {
                    if !self.meter.charge(1) {
                        return false;
                    }
                    if self.syn_expr_reads_prop(caller, item, row_local_sources, next_depth) {
                        return true;
                    }
                }
                false
            }
            syn::ExprKind::Call { arguments, .. } => {
                for arg in arguments {
                    if !self.meter.charge(1) {
                        return false;
                    }
                    if self.syn_expr_reads_prop(caller, &arg.value, row_local_sources, next_depth) {
                        return true;
                    }
                }
                false
            }
            syn::ExprKind::Binary { left, right, .. } => {
                self.syn_expr_reads_prop(caller, left, row_local_sources, next_depth)
                    || self.syn_expr_reads_prop(caller, right, row_local_sources, next_depth)
            }
            syn::ExprKind::If { condition, then, otherwise } => {
                self.syn_expr_reads_prop(caller, condition, row_local_sources, next_depth)
                    || self.syn_expr_reads_prop(caller, then, row_local_sources, next_depth)
                    || self.syn_expr_reads_prop(caller, otherwise, row_local_sources, next_depth)
            }
            syn::ExprKind::Match { value, cases, .. } => {
                if self.syn_expr_reads_prop(caller, value, row_local_sources, next_depth) {
                    return true;
                }
                for case in cases {
                    if !self.meter.charge(1) {
                        return false;
                    }
                    if self.syn_expr_reads_prop(caller, &case.value, row_local_sources, next_depth) {
                        return true;
                    }
                }
                false
            }
            syn::ExprKind::Template(parts) => {
                for part in parts {
                    if !self.meter.charge(1) {
                        return false;
                    }
                    if let syn::TemplatePart::Value(inner) = part
                        && self.syn_expr_reads_prop(caller, inner, row_local_sources, next_depth)
                    {
                        return true;
                    }
                }
                false
            }
            syn::ExprKind::Lambda { value, .. } => {
                self.syn_expr_reads_prop(caller, value, row_local_sources, next_depth)
            }
            _ => false,
        }
    }

    /// Walks a production prop-argument syntax expression when full static
    /// evaluation returned `None` (e.g. a dynamic state, derive, helper call,
    /// dynamic loop item, ternary, or multi-hop dynamic prop), threading
    /// `field_proj` (innermost-last field names) so unrelated shape fields are
    /// never pulled in (`UNIV-8327`).
    #[allow(clippy::too_many_arguments)]
    fn collect_syn_expr_folder_pictures<'b>(
        &'b self,
        caller: usize,
        expr: &'a syn::Expr,
        row_local_sources: &[(&'a str, ScanRowPicSource<'a>)],
        field_proj: &mut Vec<&'b str>,
        depth: usize,
        out: &mut BTreeSet<usize>,
    ) {
        if !self.has_folder_media() || depth >= MAX_EMIT_DEPTH || !self.meter.charge(1) {
            return;
        }
        let caller_file = self.components.get(caller).map_or(0, |info| info.file);
        let next_depth = depth.saturating_add(1);
        match &expr.kind {
            syn::ExprKind::Text(text) => {
                if field_proj.is_empty()
                    && self.meter.charge(text.len().max(1))
                    && let Some(idx) = self.folder_media_index_in(caller_file, text.as_str())
                {
                    out.insert(idx);
                }
            }
            syn::ExprKind::Name(name) => {
                for (pos, (local_name, source)) in row_local_sources.iter().enumerate().rev() {
                    if !self.meter.charge(1) {
                        return;
                    }
                    if *local_name == name.as_str() {
                        match source {
                            ScanRowPicSource::Values(vals) => {
                                for val in vals.iter() {
                                    if !self.meter.charge(1) {
                                        return;
                                    }
                                    self.collect_media_value_syn_projected_folder_pictures(
                                        caller_file, val, field_proj, 0, out,
                                    );
                                }
                            }
                            ScanRowPicSource::Expr(src_expr) => {
                                self.collect_syn_expr_folder_pictures(
                                    caller,
                                    src_expr,
                                    &row_local_sources[..pos],
                                    field_proj,
                                    next_depth,
                                    out,
                                );
                            }
                            ScanRowPicSource::Empty => {}
                        }
                        return;
                    }
                }
                if let Some(info) = self.components.get(caller)
                    && let Some(member) = info.members.get(name.as_str())
                {
                    match member {
                        Member::Prop(prop_idx) => {
                            if field_proj.is_empty() {
                                self.lookup_prop_folder_pictures(caller, *prop_idx, &[], out);
                            } else if let Some(prop) = info.props.get(*prop_idx)
                                && let Some(proj) = self.resolve_syn_field_proj(&prop.ty, field_proj)
                            {
                                self.lookup_prop_folder_pictures(caller, *prop_idx, &proj, out);
                            }
                        }
                        Member::State(state_idx) => {
                            if field_proj.is_empty() {
                                self.collect_state_folder_pictures(caller, *state_idx, Vec::new(), out);
                            } else if let Some(Some(state_ty)) = info.state_types.get(*state_idx)
                                && let Some(proj) = self.resolve_syn_field_proj(state_ty, field_proj)
                            {
                                self.collect_state_folder_pictures(caller, *state_idx, proj, out);
                            }
                        }
                        Member::Derive(derive_idx) => {
                            if let Some(Some(val)) = info.derive_values.get(*derive_idx)
                                && let Some(proj) = self.resolve_syn_field_proj(&val.ty, field_proj)
                            {
                                self.collect_checked_expr_folder_pictures_projected(
                                    caller,
                                    ExprOrigin::View,
                                    val,
                                    proj,
                                    out,
                                );
                            }
                        }
                        Member::Read(read_idx) => {
                            if let Some(asset) = self
                                .components
                                .get(self.root)
                                .and_then(|root| root.reads.get(*read_idx))
                                .and_then(|read| read.media_asset.as_ref())
                            {
                                match asset {
                                    MediaAsset::Constant(val) => {
                                        self.collect_media_value_syn_projected_folder_pictures(
                                            caller_file, val, field_proj, 0, out,
                                        );
                                    }
                                    MediaAsset::Table { cases, .. } => {
                                        for case in cases {
                                            if !self.meter.charge(1) {
                                                return;
                                            }
                                            self.collect_media_value_syn_projected_folder_pictures(
                                                caller_file,
                                                &case.result,
                                                field_proj,
                                                0,
                                                out,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                    return;
                }
                let cx = self.cx(Site::Component(caller));
                if let super::expr::Found::Item(super::Item::Fact(fact_id)) =
                    self.find(&cx, name.as_str(), super::expr::Space::Value)
                    && let Some(Some(val)) = self.facts.get(fact_id).map(|info| &info.value)
                    && let Some(proj) = self.resolve_syn_field_proj(&val.ty, field_proj)
                {
                    self.collect_checked_expr_folder_pictures_projected(
                        caller,
                        ExprOrigin::View,
                        val,
                        proj,
                        out,
                    );
                }
            }
            syn::ExprKind::List(items) => {
                for item in items {
                    if !self.meter.charge(1) {
                        return;
                    }
                    self.collect_syn_expr_folder_pictures(
                        caller,
                        item,
                        row_local_sources,
                        field_proj,
                        next_depth,
                        out,
                    );
                }
            }
            syn::ExprKind::Field { of, name, .. } => {
                if field_proj.len() < MAX_EMIT_DEPTH {
                    field_proj.push(name.text.as_str());
                    self.collect_syn_expr_folder_pictures(
                        caller,
                        of,
                        row_local_sources,
                        field_proj,
                        next_depth,
                        out,
                    );
                    field_proj.pop();
                }
            }
            syn::ExprKind::Index { of, .. } => {
                self.collect_syn_expr_folder_pictures(
                    caller,
                    of,
                    row_local_sources,
                    field_proj,
                    next_depth,
                    out,
                );
            }
            syn::ExprKind::Call { name, arguments } => {
                let cx = self.cx(Site::Component(caller));
                match self.find(&cx, name.text.as_str(), super::expr::Space::Value) {
                    super::expr::Found::Item(super::Item::Shape(shape_idx)) => {
                        if let Some(wanted) = field_proj.pop() {
                            if let Some(decl) = self.shapes.get(shape_idx)
                                && self.meter.charge(arguments.len().saturating_add(decl.fields.len()).max(1))
                            {
                                if let Some(arg) = arguments.iter().find(|arg| arg_named(arg) == Some(wanted)) {
                                    self.collect_syn_expr_folder_pictures(
                                        caller,
                                        &arg.value,
                                        row_local_sources,
                                        field_proj,
                                        next_depth,
                                        out,
                                    );
                                } else if let Some(pos) = decl.fields.iter().position(|f| f.name.text == wanted)
                                    && let Some(checked_default) = decl.defaults.get(pos).and_then(Option::as_deref)
                                    && let Some(checked_proj) = self.resolve_syn_field_proj(&checked_default.ty, field_proj)
                                {
                                    self.collect_checked_default_folder_pictures(
                                        caller,
                                        decl.file,
                                        checked_default,
                                        checked_proj,
                                        out,
                                    );
                                }
                            }
                            field_proj.push(wanted);
                        } else {
                            let mut supplied = HashSet::new();
                            for arg in arguments {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                if let Some(arg_name) = arg_named(arg) {
                                    supplied.insert(arg_name);
                                }
                                self.collect_syn_expr_folder_pictures(
                                    caller,
                                    &arg.value,
                                    row_local_sources,
                                    field_proj,
                                    next_depth,
                                    out,
                                );
                            }
                            if let Some(decl) = self.shapes.get(shape_idx) {
                                for (idx, field) in self.meter.each(decl.fields.iter().enumerate()) {
                                    if !supplied.contains(field.name.text.as_str())
                                        && let Some(checked_default) = decl.defaults.get(idx).and_then(Option::as_deref)
                                    {
                                        self.collect_checked_default_folder_pictures(
                                            caller,
                                            decl.file,
                                            checked_default,
                                            Vec::new(),
                                            out,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    super::expr::Found::Item(super::Item::Function(fn_id)) => {
                        if let Some(fn_info) = self.functions.get(fn_id)
                            && let Some(body) = fn_info.body.as_ref()
                            && let Some(proj) = self.resolve_syn_field_proj(&body.ty, field_proj)
                        {
                            let summary = self.summarize_fn_proj(fn_id, &proj);
                            for &idx in &summary.direct_pics {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                out.insert(idx);
                            }
                            for (param_idx, remaining_proj) in summary.param_flows {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                let param_name = fn_info
                                    .signature
                                    .parameters
                                    .get(param_idx)
                                    .map(|p| p.name.text.as_str());
                                let target_arg = if self.meter.charge(arguments.len().max(1)) {
                                    param_name
                                        .and_then(|pname| {
                                            arguments.iter().find(|arg| {
                                                arg.name.as_ref().is_some_and(|n| n.text == pname)
                                            })
                                        })
                                        .or_else(|| {
                                            arguments.get(param_idx).filter(|arg| arg.name.is_none())
                                        })
                                } else {
                                    None
                                };
                                let Some(arg) = target_arg else {
                                    continue;
                                };
                                let mut next_field_proj: Vec<&'b str> =
                                    Vec::with_capacity(remaining_proj.len());
                                let mut ok = true;
                                for &(shape_id, field_idx) in &remaining_proj {
                                    if !self.meter.charge(1) {
                                        return;
                                    }
                                    if let Some(field) =
                                        self.shapes.get(shape_id).and_then(|s| s.fields.get(field_idx))
                                    {
                                        next_field_proj.push(field.name.text.as_str());
                                    } else {
                                        ok = false;
                                        break;
                                    }
                                }
                                if ok {
                                    self.collect_syn_expr_folder_pictures(
                                        caller,
                                        &arg.value,
                                        row_local_sources,
                                        &mut next_field_proj,
                                        next_depth,
                                        out,
                                    );
                                }
                            }
                        }
                    }
                    _ => {
                        for arg in arguments {
                            if !self.meter.charge(1) {
                                return;
                            }
                            self.collect_syn_expr_folder_pictures(
                                caller,
                                &arg.value,
                                row_local_sources,
                                field_proj,
                                next_depth,
                                out,
                            );
                        }
                    }
                }
            }
            syn::ExprKind::Binary { operator, left, right } => match operator {
                Operator::Otherwise => {
                    self.collect_syn_expr_folder_pictures(
                        caller,
                        left,
                        row_local_sources,
                        field_proj,
                        next_depth,
                        out,
                    );
                    self.collect_syn_expr_folder_pictures(
                        caller,
                        right,
                        row_local_sources,
                        field_proj,
                        next_depth,
                        out,
                    );
                }
                Operator::Add if field_proj.is_empty() => {
                    self.collect_syn_expr_folder_pictures(
                        caller,
                        left,
                        row_local_sources,
                        field_proj,
                        next_depth,
                        out,
                    );
                    self.collect_syn_expr_folder_pictures(
                        caller,
                        right,
                        row_local_sources,
                        field_proj,
                        next_depth,
                        out,
                    );
                }
                _ => {}
            },
            syn::ExprKind::If { then, otherwise, .. } => {
                self.collect_syn_expr_folder_pictures(
                    caller,
                    then,
                    row_local_sources,
                    field_proj,
                    next_depth,
                    out,
                );
                self.collect_syn_expr_folder_pictures(
                    caller,
                    otherwise,
                    row_local_sources,
                    field_proj,
                    next_depth,
                    out,
                );
            }
            syn::ExprKind::Match { value, cases, .. } => {
                for case in cases {
                    if !self.meter.charge(1) {
                        return;
                    }
                    if let syn::Pattern::Some(bound) = &case.pattern {
                        if !self.meter.charge(row_local_sources.len().max(1)) {
                            return;
                        }
                        let mut next_locals = Vec::with_capacity(row_local_sources.len().saturating_add(1));
                        next_locals.extend_from_slice(row_local_sources);
                        next_locals.push((bound.text.as_str(), ScanRowPicSource::Expr(value)));
                        self.collect_syn_expr_folder_pictures(
                            caller,
                            &case.value,
                            &next_locals,
                            field_proj,
                            next_depth,
                            out,
                        );
                    } else {
                        self.collect_syn_expr_folder_pictures(
                            caller,
                            &case.value,
                            row_local_sources,
                            field_proj,
                            next_depth,
                            out,
                        );
                    }
                }
            }
            syn::ExprKind::Template(parts) if field_proj.is_empty() => {
                for part in parts {
                    if !self.meter.charge(1) {
                        return;
                    }
                    if let syn::TemplatePart::Value(val) = part {
                        self.collect_syn_expr_folder_pictures(
                            caller,
                            val,
                            row_local_sources,
                            field_proj,
                            next_depth,
                            out,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    /// Computes and caches the folder-picture & parameter-flow summary for
    /// calling top-level helper `fn_idx` under checked field projection `proj`
    /// (innermost-last `(shape_id, field_idx)`). Runs iteratively with a
    /// metered delta-propagating worklist so arbitrary helper chains (>32 hops),
    /// exponential diamonds, and recursive functions converge in linear work
    /// without stack recursion (`UNIV-8327`).
    fn summarize_fn_proj(&self, fn_idx: usize, proj: &[(usize, usize)]) -> FnProjSummary {
        let root_key = (fn_idx, proj.to_vec());
        if let Some(cached) = self.fn_proj_summaries.borrow().get(&root_key) {
            return cached.clone();
        }
        if !self.has_folder_media() {
            return FnProjSummary::default();
        }

        struct FnWorkState<'b> {
            summary: FnProjSummary,
            seen_exprs: HashSet<(usize, Vec<(usize, usize)>)>,
            pending_exprs: Vec<(&'b Expr, Vec<(usize, usize)>)>,
            pending_calls: BTreeMap<(usize, Vec<(usize, usize)>), Vec<&'b [Argument]>>,
            unpropagated_pics: Vec<usize>,
            unpropagated_flows: Vec<(usize, Vec<(usize, usize)>)>,
        }

        type FnKey = (usize, Vec<(usize, usize)>);
        let mut states: BTreeMap<FnKey, FnWorkState<'_>> = BTreeMap::new();
        let mut waiters: BTreeMap<FnKey, BTreeSet<FnKey>> = BTreeMap::new();
        let mut dirty: VecDeque<FnKey> = VecDeque::new();
        let mut in_dirty: HashSet<FnKey> = HashSet::new();

        let mut init_state = FnWorkState {
            summary: FnProjSummary::default(),
            seen_exprs: HashSet::new(),
            pending_exprs: Vec::new(),
            pending_calls: BTreeMap::new(),
            unpropagated_pics: Vec::new(),
            unpropagated_flows: Vec::new(),
        };
        if let Some(Some(body)) = self.functions.get(fn_idx).map(|info| &info.body) {
            init_state.pending_exprs.push((body, root_key.1.clone()));
        }
        states.insert(root_key.clone(), init_state);
        in_dirty.insert(root_key.clone());
        dirty.push_back(root_key.clone());

        while let Some(key) = dirty.pop_front() {
            in_dirty.remove(&key);
            if !self.meter.charge(1) {
                return FnProjSummary::default();
            }

            let mut pending = states
                .get_mut(&key)
                .map(|st| std::mem::take(&mut st.pending_exprs))
                .unwrap_or_default();

            while let Some((cur_expr, mut cur_proj)) = pending.pop() {
                if !self.meter.charge(1) {
                    return FnProjSummary::default();
                }
                let already_seen = states.get_mut(&key).is_none_or(|st| {
                    !st.seen_exprs.insert((cur_expr as *const Expr as usize, cur_proj.clone()))
                });
                if already_seen {
                    continue;
                }
                match &cur_expr.kind {
                    ExprKind::Text(text) => {
                        let fn_file = self.functions.get(key.0).map_or(0, |info| info.file);
                        if cur_proj.is_empty()
                            && self.meter.charge(text.len().max(1))
                            && let Some(idx) = self.folder_media_index_in(fn_file, text.as_str())
                            && let Some(st) = states.get_mut(&key)
                            && st.summary.direct_pics.insert(idx)
                        {
                            st.unpropagated_pics.push(idx);
                        }
                    }
                    ExprKind::Read(Read::Value { of, value }) => {
                        let fn_file = self.functions.get(key.0).map_or(0, |info| info.file);
                        if cur_proj.is_empty()
                            && let Some(member) = self.sets.get(of.set).and_then(|set| set.members.get(*value))
                            && self.meter.charge(member.len().max(1))
                            && let Some(idx) = self.folder_media_index_in(fn_file, member.as_str())
                            && let Some(st) = states.get_mut(&key)
                            && st.summary.direct_pics.insert(idx)
                        {
                            st.unpropagated_pics.push(idx);
                        }
                    }
                    ExprKind::Read(Read::Parameter(param_idx)) => {
                        if let Some(st) = states.get_mut(&key)
                            && st.summary.param_flows.insert((*param_idx, cur_proj.clone()))
                        {
                            st.unpropagated_flows.push((*param_idx, cur_proj));
                        }
                    }
                    ExprKind::Read(Read::Fact(fact_id)) => {
                        if let Some(Some(val)) = self.facts.get(fact_id.0).map(|info| &info.value) {
                            pending.push((val, cur_proj));
                        }
                    }
                    ExprKind::Read(Read::Matched(case_id)) => {
                        if let Some(Some(subject)) = self.matched.get(*case_id) {
                            pending.push((subject, cur_proj));
                        }
                    }
                    ExprKind::Field { of, field } => {
                        if let Field::Shape { shape, index } = field
                            && cur_proj.len() < MAX_EMIT_DEPTH
                        {
                            cur_proj.push((shape.0, *index));
                            pending.push((of, cur_proj));
                        }
                    }
                    ExprKind::Call(Call::Shape { shape, spread, fields }) => {
                        if let Some((proj_shape, field_idx)) = cur_proj.pop() {
                            if proj_shape == shape.0
                                && let Some(field) = fields.get(field_idx)
                            {
                                match field {
                                    crate::checked::ShapeField::Explicit(expr) => pending.push((expr, cur_proj)),
                                    crate::checked::ShapeField::Copied { src_shape, src_index, .. } => {
                                        if let Some(base) = spread.as_deref()
                                            && cur_proj.len() < MAX_EMIT_DEPTH
                                        {
                                            cur_proj.push((src_shape.0, *src_index));
                                            pending.push((base, cur_proj));
                                        }
                                    }
                                }
                            }
                        } else {
                            if let Some(base) = spread.as_deref() {
                                if !self.meter.charge(1) {
                                    return FnProjSummary::default();
                                }
                                pending.push((base, Vec::new()));
                            }
                            for field in fields {
                                if let crate::checked::ShapeField::Explicit(expr) = field {
                                    if !self.meter.charge(1) {
                                        return FnProjSummary::default();
                                    }
                                    pending.push((expr, Vec::new()));
                                }
                            }
                        }
                    }
                    ExprKind::Call(Call::Function { function, arguments }) => {
                        let callee_key: FnKey = (function.0, cur_proj);
                        let cached = self.fn_proj_summaries.borrow().get(&callee_key).cloned();
                        if let Some(summary) = cached {
                            if let Some(st) = states.get_mut(&key) {
                                for &idx in &summary.direct_pics {
                                    if !self.meter.charge(1) {
                                        return FnProjSummary::default();
                                    }
                                    if st.summary.direct_pics.insert(idx) {
                                        st.unpropagated_pics.push(idx);
                                    }
                                }
                            }
                            for (param_idx, rem_proj) in summary.param_flows {
                                if !self.meter.charge(arguments.len().max(1)) {
                                    return FnProjSummary::default();
                                }
                                if let Some(arg) = arguments
                                    .iter()
                                    .find(|arg| arg.to == To::Parameter(param_idx))
                                {
                                    pending.push((&arg.value, rem_proj));
                                }
                            }
                        } else {
                            if !states.contains_key(&callee_key) {
                                let mut callee_state = FnWorkState {
                                    summary: FnProjSummary::default(),
                                    seen_exprs: HashSet::new(),
                                    pending_exprs: Vec::new(),
                                    pending_calls: BTreeMap::new(),
                                    unpropagated_pics: Vec::new(),
                                    unpropagated_flows: Vec::new(),
                                };
                                if let Some(Some(body)) = self.functions.get(function.0).map(|info| &info.body) {
                                    callee_state.pending_exprs.push((body, callee_key.1.clone()));
                                }
                                states.insert(callee_key.clone(), callee_state);
                                if in_dirty.insert(callee_key.clone()) {
                                    dirty.push_back(callee_key.clone());
                                }
                            }
                            waiters.entry(callee_key.clone()).or_default().insert(key.clone());
                            if let Some(st) = states.get_mut(&key) {
                                st.pending_calls
                                    .entry(callee_key.clone())
                                    .or_default()
                                    .push(arguments.as_slice());
                            }
                            // Apply any already-discovered summary from the callee immediately.
                            let existing_pics: Vec<usize> = states
                                .get(&callee_key)
                                .map(|st| st.summary.direct_pics.iter().copied().collect())
                                .unwrap_or_default();
                            let existing_flows: Vec<(usize, Vec<(usize, usize)>)> = states
                                .get(&callee_key)
                                .map(|st| st.summary.param_flows.iter().cloned().collect())
                                .unwrap_or_default();
                            if let Some(st) = states.get_mut(&key) {
                                for idx in existing_pics {
                                    if !self.meter.charge(1) {
                                        return FnProjSummary::default();
                                    }
                                    if st.summary.direct_pics.insert(idx) {
                                        st.unpropagated_pics.push(idx);
                                    }
                                }
                            }
                            for (param_idx, rem_proj) in existing_flows {
                                if !self.meter.charge(arguments.len().max(1)) {
                                    return FnProjSummary::default();
                                }
                                if let Some(arg) = arguments
                                    .iter()
                                    .find(|arg| arg.to == To::Parameter(param_idx))
                                {
                                    pending.push((&arg.value, rem_proj));
                                }
                            }
                        }
                    }
                    ExprKind::List(items) => {
                        for item in items {
                            if !self.meter.charge(1) {
                                return FnProjSummary::default();
                            }
                            pending.push((item, cur_proj.clone()));
                        }
                    }
                    ExprKind::Unwrap(of) | ExprKind::As(of) | ExprKind::Index { of, .. } => {
                        pending.push((of, cur_proj));
                    }
                    ExprKind::If { then, otherwise, .. } => {
                        pending.push((then, cur_proj.clone()));
                        pending.push((otherwise, cur_proj));
                    }
                    ExprKind::Match { cases, .. } => {
                        for case in cases {
                            if !self.meter.charge(1) {
                                return FnProjSummary::default();
                            }
                            pending.push((&case.value, cur_proj.clone()));
                        }
                    }
                    ExprKind::Binary { operator, left, right } => match operator {
                        Operator::Otherwise => {
                            pending.push((left, cur_proj.clone()));
                            pending.push((right, cur_proj));
                        }
                        Operator::Add if cur_proj.is_empty() => {
                            pending.push((left, Vec::new()));
                            pending.push((right, Vec::new()));
                        }
                        _ => {}
                    },
                    ExprKind::Template(parts) if cur_proj.is_empty() => {
                        for part in parts {
                            if !self.meter.charge(1) {
                                return FnProjSummary::default();
                            }
                            if let Part::Value(val) = part {
                                pending.push((val, Vec::new()));
                            }
                        }
                    }
                    _ => {}
                }
            }

            let (new_pics, new_flows) = match states.get_mut(&key) {
                Some(st) => (
                    std::mem::take(&mut st.unpropagated_pics),
                    std::mem::take(&mut st.unpropagated_flows),
                ),
                None => (Vec::new(), Vec::new()),
            };
            if !new_pics.is_empty() || !new_flows.is_empty() {
                let waiting_callers: Vec<FnKey> = waiters
                    .get(&key)
                    .map(|set| set.iter().cloned().collect())
                    .unwrap_or_default();
                for waiter_key in waiting_callers {
                    if !self.meter.charge(1) {
                        return FnProjSummary::default();
                    }
                    let Some(waiter) = states.get_mut(&waiter_key) else {
                        continue;
                    };
                    let mut wake = false;
                    for &idx in &new_pics {
                        if !self.meter.charge(1) {
                            return FnProjSummary::default();
                        }
                        if waiter.summary.direct_pics.insert(idx) {
                            waiter.unpropagated_pics.push(idx);
                            wake = true;
                        }
                    }
                    if !new_flows.is_empty()
                        && let Some(call_sites) = waiter.pending_calls.get(&key)
                    {
                        for &args in call_sites {
                            if !self.meter.charge(1) {
                                return FnProjSummary::default();
                            }
                            for (param_idx, rem_proj) in &new_flows {
                                if !self.meter.charge(args.len().max(1)) {
                                    return FnProjSummary::default();
                                }
                                if let Some(arg) = args
                                    .iter()
                                    .find(|arg| arg.to == To::Parameter(*param_idx))
                                {
                                    waiter.pending_exprs.push((&arg.value, rem_proj.clone()));
                                    wake = true;
                                }
                            }
                        }
                    }
                    if wake && in_dirty.insert(waiter_key.clone()) {
                        dirty.push_back(waiter_key);
                    }
                }
            }
        }

        let result = states
            .get(&root_key)
            .map(|st| st.summary.clone())
            .unwrap_or_default();
        if !self.meter.out() {
            let mut cache = self.fn_proj_summaries.borrow_mut();
            for (k, st) in states {
                if !self.meter.charge(1) {
                    break;
                }
                cache.insert(k, st.summary);
            }
        }
        result
    }

    /// Collects production folder pictures flowing into a component `state` slot
    /// (optionally projected along `proj`, innermost-last `(shape_id, field_idx)`)
    /// from its initializer and every action assignment (including `let` locals
    /// and action-to-action parameter arguments, `UNIV-8327`).
    fn collect_state_folder_pictures(
        &self,
        component: usize,
        state_idx: usize,
        proj: Vec<(usize, usize)>,
        out: &mut BTreeSet<usize>,
    ) {
        if !self.has_folder_media() {
            return;
        }
        let Some(info) = self.components.get(component) else {
            return;
        };
        let mut seeds: Vec<(usize, ExprOrigin, &Expr, Vec<(usize, usize)>)> = Vec::new();
        if let Some(Some(start)) = info.state_values.get(state_idx) {
            seeds.push((component, ExprOrigin::View, start, proj.clone()));
        }
        for (action_idx, action) in info.actions.iter().enumerate() {
            if !self.meter.charge(1) {
                return;
            }
            let mut step_work: Vec<&Step> = action.steps.iter().collect();
            while let Some(step) = step_work.pop() {
                if !self.meter.charge(1) {
                    return;
                }
                match step {
                    Step::Assign { state, value, .. } if *state == state_idx => {
                        seeds.push((component, ExprOrigin::Action(action_idx), value, proj.clone()));
                    }
                    Step::If { then, otherwise, .. } => {
                        for s in then {
                            if !self.meter.charge(1) {
                                return;
                            }
                            step_work.push(s);
                        }
                        if let Some(other) = otherwise {
                            for s in other {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                step_work.push(s);
                            }
                        }
                    }
                    Step::Match { cases, .. } => {
                        for case in cases {
                            if !self.meter.charge(1) {
                                return;
                            }
                            for s in &case.steps {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                step_work.push(s);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        self.collect_checked_expr_seeds_folder_pictures(seeds, Some((component, state_idx, proj)), out);
    }

    /// Evaluates a checked compile-time fixed default expression (`prop` or
    /// `shape` field default) with an empty `Env::default()` and collects
    /// folder pictures along `proj` from the evaluated value, peeling outer
    /// shape/list constructors so an unsupported sibling field cannot block
    /// evaluation of a projected picture field before falling back to
    /// structural collection.
    fn collect_checked_default_folder_pictures(
        &self,
        component: usize,
        file: usize,
        checked_default: &Expr,
        proj: Vec<(usize, usize)>,
        out: &mut BTreeSet<usize>,
    ) {
        let env = Env::default();
        let mut work: Vec<(&Expr, Vec<(usize, usize)>)> = vec![(checked_default, proj)];
        while let Some((mut cur, mut cur_proj)) = work.pop() {
            if !self.meter.charge(1) {
                return;
            }
            while let ExprKind::As(inner) | ExprKind::Unwrap(inner) = &cur.kind {
                if !self.meter.charge(1) {
                    return;
                }
                cur = inner;
            }
            if let ExprKind::Field { of, field: Field::Shape { shape, index } } = &cur.kind
                && cur_proj.len() < MAX_EMIT_DEPTH
            {
                cur_proj.push((shape.0, *index));
                work.push((of, cur_proj));
                continue;
            }
            if let Some(&(proj_shape, field_idx)) = cur_proj.last()
                && let ExprKind::Call(Call::Shape { shape, spread, fields }) = &cur.kind
                && shape.0 == proj_shape
            {
                if let Some(field) = fields.get(field_idx) {
                    cur_proj.pop();
                    match field {
                        crate::checked::ShapeField::Explicit(expr) => work.push((expr, cur_proj)),
                        crate::checked::ShapeField::Copied { src_shape, src_index, .. } => {
                            if let Some(base) = spread.as_deref()
                                && cur_proj.len() < MAX_EMIT_DEPTH
                            {
                                cur_proj.push((src_shape.0, *src_index));
                                work.push((base, cur_proj));
                            }
                        }
                    }
                }
                continue;
            }
            if let Ok(val) = self.eval_expr(&env, cur, file) {
                self.collect_media_value_projected_folder_pictures(file, &val, &cur_proj, 0, out);
                continue;
            }
            match &cur.kind {
                ExprKind::List(items) => {
                    for item in self.meter.each(items) {
                        work.push((item, cur_proj.clone()));
                    }
                    continue;
                }
                ExprKind::Call(Call::Shape { spread, fields, .. }) if cur_proj.is_empty() => {
                    if let Some(base) = spread.as_deref() {
                        work.push((base, Vec::new()));
                    }
                    for field in self.meter.each(fields) {
                        if let crate::checked::ShapeField::Explicit(expr) = field {
                            work.push((expr, Vec::new()));
                        }
                    }
                    continue;
                }
                _ => {}
            }
            self.collect_checked_expr_folder_pictures_projected(
                component,
                ExprOrigin::View,
                cur,
                cur_proj,
                out,
            );
        }
    }

    /// Walks one checked expression under `origin` (metered, cycle-safe) and
    /// inserts all reachable production folder picture indices into `out`.
    fn collect_checked_expr_folder_pictures<'b>(
        &'b self,
        component: usize,
        origin: ExprOrigin,
        expr: &'b Expr,
        out: &mut BTreeSet<usize>,
    ) {
        self.collect_checked_expr_folder_pictures_projected(component, origin, expr, Vec::new(), out);
    }

    /// Walks one checked expression under `origin` along `proj` (innermost-last
    /// `(shape_id, field_index)`) and inserts reachable production folder
    /// picture indices into `out` (`UNIV-8327`).
    fn collect_checked_expr_folder_pictures_projected<'b>(
        &'b self,
        component: usize,
        origin: ExprOrigin,
        expr: &'b Expr,
        proj: Vec<(usize, usize)>,
        out: &mut BTreeSet<usize>,
    ) {
        if !self.has_folder_media() {
            return;
        }
        self.collect_checked_expr_seeds_folder_pictures(vec![(component, origin, expr, proj)], None, out);
    }

    fn collect_checked_expr_seeds_folder_pictures<'b>(
        &'b self,
        mut work: Vec<(usize, ExprOrigin, &'b Expr, Vec<(usize, usize)>)>,
        already_visited_state: Option<(usize, usize, Vec<(usize, usize)>)>,
        found: &mut BTreeSet<usize>,
    ) {
        #[derive(Clone, PartialEq, Eq, Hash)]
        enum Visited {
            Expr(usize, ExprOrigin, usize, Vec<(usize, usize)>),
            State(usize, usize, Vec<(usize, usize)>),
            Derive(usize, usize, Vec<(usize, usize)>),
            Fact(usize, Vec<(usize, usize)>),
            Matched(usize, Vec<(usize, usize)>),
            RowSource(usize, Vec<(usize, usize)>),
            ActionLet(usize, usize, usize, Vec<(usize, usize)>),
            ActionParam(usize, usize, usize, Vec<(usize, usize)>),
        }
        let mut visited: HashSet<Visited> = HashSet::new();
        if let Some((comp, state_idx, proj)) = already_visited_state {
            visited.insert(Visited::State(comp, state_idx, proj));
        }
        while let Some((cur_comp, origin, cur_expr, mut proj)) = work.pop() {
            if !self.meter.charge(1) {
                return;
            }
            if !visited.insert(Visited::Expr(
                cur_comp,
                origin,
                cur_expr as *const Expr as usize,
                proj.clone(),
            )) {
                continue;
            }
            match &cur_expr.kind {
                ExprKind::Text(text) => {
                    let cur_file = self.components.get(cur_comp).map_or(0, |info| info.file);
                    if proj.is_empty()
                        && self.meter.charge(text.len().max(1))
                        && let Some(idx) = self.folder_media_index_in(cur_file, text.as_str())
                    {
                        found.insert(idx);
                    }
                }
                ExprKind::Read(Read::Value { of, value }) => {
                    let cur_file = self.components.get(cur_comp).map_or(0, |info| info.file);
                    if proj.is_empty()
                        && let Some(member) = self.sets.get(of.set).and_then(|set| set.members.get(*value))
                        && self.meter.charge(member.len().max(1))
                        && let Some(idx) = self.folder_media_index_in(cur_file, member.as_str())
                    {
                        found.insert(idx);
                    }
                }
                ExprKind::Read(Read::Prop(prop_idx)) => {
                    self.lookup_prop_folder_pictures(cur_comp, *prop_idx, &proj, found);
                }
                ExprKind::Read(Read::State(state_idx)) => {
                    if visited.insert(Visited::State(cur_comp, *state_idx, proj.clone()))
                        && let Some(info) = self.components.get(cur_comp)
                    {
                        if let Some(Some(start)) = info.state_values.get(*state_idx) {
                            work.push((cur_comp, ExprOrigin::View, start, proj.clone()));
                        }
                        for (action_idx, action) in info.actions.iter().enumerate() {
                            if !self.meter.charge(1) {
                                return;
                            }
                            let mut step_work: Vec<&Step> = action.steps.iter().collect();
                            while let Some(step) = step_work.pop() {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                match step {
                                    Step::Assign { state, value, .. } if *state == *state_idx => {
                                        work.push((cur_comp, ExprOrigin::Action(action_idx), value, proj.clone()));
                                    }
                                    Step::If { then, otherwise, .. } => {
                                        for s in then {
                                            if !self.meter.charge(1) {
                                                return;
                                            }
                                            step_work.push(s);
                                        }
                                        if let Some(other) = otherwise {
                                            for s in other {
                                                if !self.meter.charge(1) {
                                                    return;
                                                }
                                                step_work.push(s);
                                            }
                                        }
                                    }
                                    Step::Match { cases, .. } => {
                                        for case in cases {
                                            if !self.meter.charge(1) {
                                                return;
                                            }
                                            for s in &case.steps {
                                                if !self.meter.charge(1) {
                                                    return;
                                                }
                                                step_work.push(s);
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                ExprKind::Read(Read::Let(local_idx)) => {
                    if let ExprOrigin::Action(action_idx) = origin
                        && visited.insert(Visited::ActionLet(cur_comp, action_idx, *local_idx, proj.clone()))
                        && let Some(action) = self
                            .components
                            .get(cur_comp)
                            .and_then(|info| info.actions.get(action_idx))
                    {
                        let mut step_work: Vec<&Step> = action.steps.iter().collect();
                        while let Some(step) = step_work.pop() {
                            if !self.meter.charge(1) {
                                return;
                            }
                            match step {
                                Step::Let { local, value, .. } if *local == *local_idx => {
                                    work.push((cur_comp, ExprOrigin::Action(action_idx), value, proj.clone()));
                                }
                                Step::If { then, otherwise, .. } => {
                                    for s in then {
                                        if !self.meter.charge(1) {
                                            return;
                                        }
                                        step_work.push(s);
                                    }
                                    if let Some(other) = otherwise {
                                        for s in other {
                                            if !self.meter.charge(1) {
                                                return;
                                            }
                                            step_work.push(s);
                                        }
                                    }
                                }
                                Step::Match { cases, .. } => {
                                    for case in cases {
                                        if !self.meter.charge(1) {
                                            return;
                                        }
                                        for s in &case.steps {
                                            if !self.meter.charge(1) {
                                                return;
                                            }
                                            step_work.push(s);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                ExprKind::Read(Read::Derive(derive_idx)) => {
                    if visited.insert(Visited::Derive(cur_comp, *derive_idx, proj.clone()))
                        && let Some(Some(val)) =
                            self.components.get(cur_comp).and_then(|info| info.derive_values.get(*derive_idx))
                    {
                        work.push((cur_comp, ExprOrigin::View, val, proj));
                    }
                }
                ExprKind::Read(Read::Fact(fact_id)) => {
                    if visited.insert(Visited::Fact(fact_id.0, proj.clone()))
                        && let Some(Some(val)) = self.facts.get(fact_id.0).map(|info| &info.value)
                    {
                        work.push((cur_comp, ExprOrigin::View, val, proj));
                    }
                }
                ExprKind::Read(Read::Matched(case_id)) => {
                    if visited.insert(Visited::Matched(*case_id, proj.clone()))
                        && let Some(Some(subject)) = self.matched.get(*case_id)
                    {
                        work.push((cur_comp, origin, subject, proj));
                    }
                }
                ExprKind::Read(Read::Parameter(param_idx)) => match origin {
                    ExprOrigin::View => {
                        if param_idx.is_multiple_of(2) {
                            let row_idx = *param_idx / 2;
                            if let Some(Some(vals)) = self.view_row_media.get(row_idx) {
                                let cur_file = self.components.get(cur_comp).map_or(0, |info| info.file);
                                for val in vals {
                                    if !self.meter.charge(1) {
                                        return;
                                    }
                                    self.collect_media_value_projected_folder_pictures(cur_file, val, &proj, 0, found);
                                }
                            } else if visited.insert(Visited::RowSource(row_idx, proj.clone()))
                                && let Some(Some(list_expr)) = self.view_row_sources.get(row_idx)
                            {
                                work.push((cur_comp, ExprOrigin::View, list_expr, proj));
                            }
                        }
                    }
                    ExprOrigin::Action(action_idx) => {
                        if visited.insert(Visited::ActionParam(cur_comp, action_idx, *param_idx, proj.clone()))
                            && let Some(info) = self.components.get(cur_comp)
                        {
                            for (caller_idx, action) in info.actions.iter().enumerate() {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                let mut step_work: Vec<&Step> = action.steps.iter().collect();
                                while let Some(step) = step_work.pop() {
                                    if !self.meter.charge(1) {
                                        return;
                                    }
                                    match step {
                                        Step::Action { action: callee, arguments, .. }
                                            if *callee == action_idx =>
                                        {
                                            if let Some(arg) = arguments.get(*param_idx) {
                                                work.push((
                                                    cur_comp,
                                                    ExprOrigin::Action(caller_idx),
                                                    arg,
                                                    proj.clone(),
                                                ));
                                            }
                                        }
                                        Step::If { then, otherwise, .. } => {
                                            for s in then {
                                                if !self.meter.charge(1) {
                                                    return;
                                                }
                                                step_work.push(s);
                                            }
                                            if let Some(other) = otherwise {
                                                for s in other {
                                                    if !self.meter.charge(1) {
                                                        return;
                                                    }
                                                    step_work.push(s);
                                                }
                                            }
                                        }
                                        Step::Match { cases, .. } => {
                                            for case in cases {
                                                if !self.meter.charge(1) {
                                                    return;
                                                }
                                                for s in &case.steps {
                                                    if !self.meter.charge(1) {
                                                        return;
                                                    }
                                                    step_work.push(s);
                                                }
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                },
                ExprKind::Field { of, field } => {
                    if let Field::Shape { shape, index } = field
                        && proj.len() < MAX_EMIT_DEPTH
                    {
                        proj.push((shape.0, *index));
                        work.push((cur_comp, origin, of, proj));
                    }
                }
                ExprKind::Call(Call::Shape { shape, spread, fields }) => {
                    if let Some((proj_shape, field_idx)) = proj.pop() {
                        if proj_shape == shape.0
                            && let Some(field) = fields.get(field_idx)
                        {
                            match field {
                                crate::checked::ShapeField::Explicit(expr) => work.push((cur_comp, origin, expr, proj)),
                                crate::checked::ShapeField::Copied { src_shape, src_index, .. } => {
                                    if let Some(base) = spread.as_deref()
                                        && proj.len() < MAX_EMIT_DEPTH
                                    {
                                        proj.push((src_shape.0, *src_index));
                                        work.push((cur_comp, origin, base, proj));
                                    }
                                }
                            }
                        }
                    } else {
                        if let Some(base) = spread.as_deref() {
                            if !self.meter.charge(1) {
                                return;
                            }
                            work.push((cur_comp, origin, base, Vec::new()));
                        }
                        for field in fields {
                            if let crate::checked::ShapeField::Explicit(expr) = field {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                work.push((cur_comp, origin, expr, Vec::new()));
                            }
                        }
                    }
                }
                ExprKind::Call(Call::Function { function, arguments }) => {
                    let summary = self.summarize_fn_proj(function.0, &proj);
                    for &idx in &summary.direct_pics {
                        if !self.meter.charge(1) {
                            return;
                        }
                        found.insert(idx);
                    }
                    for (param_idx, rem_proj) in summary.param_flows {
                        if !self.meter.charge(arguments.len().max(1)) {
                            return;
                        }
                        if let Some(arg) = arguments
                            .iter()
                            .find(|arg| arg.to == To::Parameter(param_idx))
                        {
                            work.push((cur_comp, origin, &arg.value, rem_proj));
                        }
                    }
                }
                ExprKind::List(items) => {
                    for item in items {
                        if !self.meter.charge(1) {
                            return;
                        }
                        work.push((cur_comp, origin, item, proj.clone()));
                    }
                }
                ExprKind::Unwrap(of) | ExprKind::As(of) | ExprKind::Index { of, .. } => {
                    work.push((cur_comp, origin, of, proj));
                }
                ExprKind::If { then, otherwise, .. } => {
                    work.push((cur_comp, origin, then, proj.clone()));
                    work.push((cur_comp, origin, otherwise, proj));
                }
                ExprKind::Match { cases, .. } => {
                    for case in cases {
                        if !self.meter.charge(1) {
                            return;
                        }
                        work.push((cur_comp, origin, &case.value, proj.clone()));
                    }
                }
                ExprKind::Binary { operator, left, right } => match operator {
                    Operator::Otherwise => {
                        work.push((cur_comp, origin, left, proj.clone()));
                        work.push((cur_comp, origin, right, proj));
                    }
                    Operator::Add if proj.is_empty() => {
                        work.push((cur_comp, origin, left, Vec::new()));
                        work.push((cur_comp, origin, right, Vec::new()));
                    }
                    _ => {}
                },
                ExprKind::Template(parts) if proj.is_empty() => {
                    for part in parts {
                        if !self.meter.charge(1) {
                            return;
                        }
                        if let Part::Value(val) = part {
                            work.push((cur_comp, origin, val, Vec::new()));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Collects folder pictures flowing into one `CheckedPicture::Runtime`
    /// `image <expr>` for any reachable component (production or preview),
    /// validates picture limits against production budgets only for
    /// production-reachable components, and retains them in
    /// `self.runtime_folder_pictures` for `scene.assets`. Unshown `text "..."`
    /// literals and unreachable components are never visited (`UNIV-8327`).
    pub(in crate::check) fn collect_runtime_image_folder_pictures(
        &mut self,
        component: usize,
        file: usize,
        span: Span,
        expr: &Expr,
    ) -> Option<Vec<String>> {
        if self.folder_pictures.is_empty() || !self.media_reachable_components.contains(&component) {
            return Some(Vec::new());
        }
        let in_prod = self.media_prod_reachable_components.contains(&component);
        let mut found: BTreeSet<usize> = BTreeSet::new();
        self.collect_checked_expr_folder_pictures(component, ExprOrigin::View, expr, &mut found);
        let mut collected = Vec::new();
        for asset_idx in found {
            if !self.meter.charge(1) {
                return Some(collected);
            }
            let Some(asset) = self.assets.get(asset_idx) else {
                continue;
            };
            let crate::AssetKind::Picture { width, height } = asset.kind else {
                continue;
            };
            let (path, width, height) = if in_prod {
                let checked =
                    self.check_picture_limits(file, span, asset.path, width, height, asset.bytes)?;
                checked
            } else {
                // Preview-only components retain their runtime folder pictures
                // in `scene.assets` for editor previews without counting them
                // against production `asset.too_large` / `MAX_ASSETS_BYTES`
                // limits.
                (asset.path.to_owned(), width, height)
            };
            collected.push(path.clone());
            if self.runtime_folder_picture_indices.insert(asset_idx) {
                self.runtime_folder_pictures.push(crate::checked::Picture {
                    path,
                    width,
                    height,
                    fit: crate::checked::ImageFit::Fill,
                });
            }
        }
        Some(collected)
    }

    fn collect_media_value_video_posters(
        &self,
        val: &MediaValue,
        proj: &[(usize, usize)],
        depth: usize,
        found: &mut BTreeSet<usize>,
    ) {
        if depth > MAX_EMIT_DEPTH || !self.meter.charge(1) {
            return;
        }
        match val {
            MediaValue::Text { value, media_step: Some(step_idx) } if proj.is_empty() => {
                if let Some(step) = self.media_steps.get(*step_idx)
                    && step.kind == MediaKind::Video
                    && step.poster.as_deref() == Some(value.as_str())
                {
                    found.insert(*step_idx);
                }
            }
            MediaValue::Record { shape, fields } => {
                if let Some((&(proj_shape, field_idx), rest)) = proj.split_last() {
                    if proj_shape == shape.0
                        && let Some(field) = fields.get(field_idx)
                    {
                        self.collect_media_value_video_posters(field, rest, depth.saturating_add(1), found);
                    }
                } else {
                    for field in fields {
                        self.collect_media_value_video_posters(field, &[], depth.saturating_add(1), found);
                    }
                }
            }
            MediaValue::List(items) => {
                for item in items {
                    self.collect_media_value_video_posters(item, proj, depth.saturating_add(1), found);
                }
            }
            MediaValue::Some(inner) => {
                self.collect_media_value_video_posters(inner, proj, depth.saturating_add(1), found);
            }
            _ => {}
        }
    }

    /// Collects publish-time video steps whose `.poster` is explicitly
    /// reachable through a mixed runtime `image <expr>` or `video poster=<expr>`
    /// expression (for example `custom == "" ? film.poster : custom`), without
    /// pulling in unrelated videos' posters for an unrelated `image avatar_url`.
    pub(in crate::check) fn collect_runtime_video_poster_steps(
        &mut self,
        component: usize,
        expr: &Expr,
    ) {
        if !self.media_steps.iter().any(|s| s.kind == MediaKind::Video)
            || !self.media_reachable_components.contains(&component)
        {
            return;
        }
        let mut found: BTreeSet<usize> = BTreeSet::new();
        self.collect_checked_expr_video_posters(component, expr, &mut found);
        self.runtime_video_poster_steps.extend(found);
    }

    fn collect_checked_expr_video_posters<'b>(
        &'b self,
        component: usize,
        expr: &'b Expr,
        found: &mut BTreeSet<usize>,
    ) {
        #[derive(Clone, PartialEq, Eq, Hash)]
        enum Visited {
            Expr(usize, ExprOrigin, usize, Vec<(usize, usize)>),
            State(usize, usize, Vec<(usize, usize)>),
            Derive(usize, usize, Vec<(usize, usize)>),
            Fact(usize, Vec<(usize, usize)>),
            Matched(usize, Vec<(usize, usize)>),
            ActionLet(usize, usize, usize, Vec<(usize, usize)>),
        }
        let mut visited: HashSet<Visited> = HashSet::new();
        let mut work: Vec<(usize, ExprOrigin, &'b Expr, Vec<(usize, usize)>)> =
            vec![(component, ExprOrigin::View, expr, Vec::new())];
        while let Some((cur_comp, origin, cur_expr, mut proj)) = work.pop() {
            if !self.meter.charge(1) {
                return;
            }
            if !visited.insert(Visited::Expr(
                cur_comp,
                origin,
                cur_expr as *const Expr as usize,
                proj.clone(),
            )) {
                continue;
            }
            if proj.is_empty()
                && let Some(candidates) = self.resolve_media_images(cur_comp, cur_expr)
            {
                for candidate in candidates {
                    if let ResolvedPictureCandidate::VideoPosterStep(step_idx) = candidate {
                        found.insert(step_idx);
                    }
                }
                continue;
            }
            match &cur_expr.kind {
                ExprKind::Read(Read::Prop(prop_idx)) => {
                    if let Some(MediaPropValues::Known(vals)) = self.media_props.get(&(cur_comp, *prop_idx)) {
                        for val in vals {
                            self.collect_media_value_video_posters(val, &proj, 0, found);
                        }
                    } else {
                        let mut visited_props: HashSet<(usize, usize)> = HashSet::new();
                        self.collect_prop_caller_video_posters(cur_comp, *prop_idx, found, &mut visited_props, 0);
                    }
                }
                ExprKind::Read(Read::State(state_idx)) => {
                    if visited.insert(Visited::State(cur_comp, *state_idx, proj.clone()))
                        && let Some(info) = self.components.get(cur_comp)
                    {
                        if let Some(Some(start)) = info.state_values.get(*state_idx) {
                            work.push((cur_comp, ExprOrigin::View, start, proj.clone()));
                        }
                        for (action_idx, action) in info.actions.iter().enumerate() {
                            if !self.meter.charge(1) {
                                return;
                            }
                            let mut step_work: Vec<&Step> = action.steps.iter().collect();
                            while let Some(step) = step_work.pop() {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                match step {
                                    Step::Assign { state, value, .. } if *state == *state_idx => {
                                        work.push((cur_comp, ExprOrigin::Action(action_idx), value, proj.clone()));
                                    }
                                    Step::If { then, otherwise, .. } => {
                                        step_work.extend(then.iter());
                                        if let Some(other) = otherwise {
                                            step_work.extend(other.iter());
                                        }
                                    }
                                    Step::Match { cases, .. } => {
                                        for case in cases {
                                            step_work.extend(case.steps.iter());
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                ExprKind::Read(Read::Let(local_idx)) => {
                    if let ExprOrigin::Action(action_idx) = origin
                        && visited.insert(Visited::ActionLet(cur_comp, action_idx, *local_idx, proj.clone()))
                        && let Some(action) = self
                            .components
                            .get(cur_comp)
                            .and_then(|info| info.actions.get(action_idx))
                    {
                        let mut step_work: Vec<&Step> = action.steps.iter().collect();
                        while let Some(step) = step_work.pop() {
                            if !self.meter.charge(1) {
                                return;
                            }
                            match step {
                                Step::Let { local, value, .. } if *local == *local_idx => {
                                    work.push((cur_comp, ExprOrigin::Action(action_idx), value, proj.clone()));
                                }
                                Step::If { then, otherwise, .. } => {
                                    step_work.extend(then.iter());
                                    if let Some(other) = otherwise {
                                        step_work.extend(other.iter());
                                    }
                                }
                                Step::Match { cases, .. } => {
                                    for case in cases {
                                        step_work.extend(case.steps.iter());
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                ExprKind::Read(Read::Derive(derive_idx)) => {
                    if visited.insert(Visited::Derive(cur_comp, *derive_idx, proj.clone()))
                        && let Some(Some(val)) =
                            self.components.get(cur_comp).and_then(|info| info.derive_values.get(*derive_idx))
                    {
                        work.push((cur_comp, ExprOrigin::View, val, proj));
                    }
                }
                ExprKind::Read(Read::Fact(fact_id)) => {
                    if visited.insert(Visited::Fact(fact_id.0, proj.clone()))
                        && let Some(Some(val)) = self.facts.get(fact_id.0).map(|info| &info.value)
                    {
                        work.push((cur_comp, ExprOrigin::View, val, proj));
                    }
                }
                ExprKind::Read(Read::Matched(case_id)) => {
                    if visited.insert(Visited::Matched(*case_id, proj.clone()))
                        && let Some(Some(subject)) = self.matched.get(*case_id)
                    {
                        work.push((cur_comp, origin, subject, proj));
                    }
                }
                ExprKind::Field { of, field } => {
                    if let Field::Shape { shape, index } = field
                        && proj.len() < MAX_EMIT_DEPTH
                    {
                        proj.push((shape.0, *index));
                        work.push((cur_comp, origin, of, proj));
                    }
                }
                ExprKind::Call(Call::Shape { shape, spread, fields }) => {
                    if let Some((proj_shape, field_idx)) = proj.pop() {
                        if proj_shape == shape.0
                            && let Some(field) = fields.get(field_idx)
                        {
                            match field {
                                crate::checked::ShapeField::Explicit(expr) => work.push((cur_comp, origin, expr, proj)),
                                crate::checked::ShapeField::Copied { src_shape, src_index, .. } => {
                                    if let Some(base) = spread.as_deref()
                                        && proj.len() < MAX_EMIT_DEPTH
                                    {
                                        proj.push((src_shape.0, *src_index));
                                        work.push((cur_comp, origin, base, proj));
                                    }
                                }
                            }
                        }
                    } else {
                        if let Some(base) = spread.as_deref() {
                            work.push((cur_comp, origin, base, Vec::new()));
                        }
                        for field in fields {
                            if let crate::checked::ShapeField::Explicit(expr) = field {
                                work.push((cur_comp, origin, expr, Vec::new()));
                            }
                        }
                    }
                }
                ExprKind::List(items) => {
                    for item in items {
                        work.push((cur_comp, origin, item, proj.clone()));
                    }
                }
                ExprKind::Unwrap(of) | ExprKind::As(of) | ExprKind::Index { of, .. } => {
                    work.push((cur_comp, origin, of, proj));
                }
                ExprKind::If { then, otherwise, .. } => {
                    work.push((cur_comp, origin, then, proj.clone()));
                    work.push((cur_comp, origin, otherwise, proj));
                }
                ExprKind::Match { cases, .. } => {
                    for case in cases {
                        work.push((cur_comp, origin, &case.value, proj.clone()));
                    }
                }
                ExprKind::Binary { operator: Operator::Otherwise, left, right } => {
                    work.push((cur_comp, origin, left, proj.clone()));
                    work.push((cur_comp, origin, right, proj));
                }
                _ => {}
            }
        }
    }

    fn collect_prop_caller_video_posters(
        &self,
        target_comp: usize,
        prop_idx: usize,
        found: &mut BTreeSet<usize>,
        visited_props: &mut HashSet<(usize, usize)>,
        depth: usize,
    ) {
        if depth > MAX_EMIT_DEPTH || !self.meter.charge(1) || !visited_props.insert((target_comp, prop_idx)) {
            return;
        }
        let Some(prop_name) = self
            .components
            .get(target_comp)
            .and_then(|info| info.prop_syntax.get(prop_idx))
            .map(|field| field.name.text.as_str())
        else {
            return;
        };
        for &caller in &self.media_reachable_components {
            let nodes = if caller == self.root {
                self.table
                    .as_ref()
                    .and_then(|table| table.view)
                    .or_else(|| self.components.get(caller).and_then(|info| info.view_syntax))
            } else {
                self.components.get(caller).and_then(|info| info.view_syntax)
            };
            let Some(nodes) = nodes else {
                continue;
            };
            self.scan_nodes_for_prop_video_posters(
                caller,
                target_comp,
                prop_name,
                nodes,
                found,
                visited_props,
                depth.saturating_add(1),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_nodes_for_prop_video_posters(
        &self,
        caller: usize,
        target_comp: usize,
        prop_name: &str,
        nodes: &'a [syn::Node],
        found: &mut BTreeSet<usize>,
        visited_props: &mut HashSet<(usize, usize)>,
        depth: usize,
    ) {
        if depth > MAX_EMIT_DEPTH || !self.meter.charge(1) {
            return;
        }
        let next_depth = depth.saturating_add(1);
        for node in nodes {
            if !self.meter.charge(1) {
                return;
            }
            match node {
                syn::Node::Element(element) => {
                    if self.component_in_reach(caller, element.tag.text.as_str()) == Some(target_comp) {
                        let mut matched_arg = false;
                        for arg in element.arguments.as_deref().unwrap_or(&[]) {
                            if arg_named(arg) == Some(prop_name) {
                                matched_arg = true;
                                self.collect_syn_expr_video_posters(caller, &arg.value, found, visited_props, next_depth);
                            }
                        }
                        for attr in &element.attributes {
                            if attr.name.text.as_str() == prop_name {
                                matched_arg = true;
                                self.collect_syn_expr_video_posters(caller, &attr.value, found, visited_props, next_depth);
                            }
                        }
                        if !matched_arg
                            && let Some(default_expr) = self
                                .components
                                .get(target_comp)
                                .and_then(|info| info.prop_syntax.iter().find(|f| f.name.text.as_str() == prop_name))
                                .and_then(|f| f.default.as_ref())
                        {
                            self.collect_syn_expr_video_posters(target_comp, default_expr, found, visited_props, next_depth);
                        }
                    }
                    self.scan_nodes_for_prop_video_posters(
                        caller,
                        target_comp,
                        prop_name,
                        &element.children,
                        found,
                        visited_props,
                        next_depth,
                    );
                }
                syn::Node::If { then, otherwise, .. } | syn::Node::IfCase { then, otherwise, .. } => {
                    self.scan_nodes_for_prop_video_posters(caller, target_comp, prop_name, then, found, visited_props, next_depth);
                    if let Some(other) = otherwise {
                        self.scan_nodes_for_prop_video_posters(
                            caller,
                            target_comp,
                            prop_name,
                            &other.nodes,
                            found,
                            visited_props,
                            next_depth,
                        );
                    }
                }
                syn::Node::Match { cases, .. } => {
                    for case in cases {
                        self.scan_nodes_for_prop_video_posters(
                            caller,
                            target_comp,
                            prop_name,
                            &case.nodes,
                            found,
                            visited_props,
                            next_depth,
                        );
                    }
                }
                syn::Node::For { body, .. } => {
                    self.scan_nodes_for_prop_video_posters(caller, target_comp, prop_name, body, found, visited_props, next_depth);
                }
            }
        }
    }

    fn collect_syn_expr_video_posters(
        &self,
        comp: usize,
        syn_expr: &'a syn::Expr,
        found: &mut BTreeSet<usize>,
        visited_props: &mut HashSet<(usize, usize)>,
        depth: usize,
    ) {
        if depth > MAX_EMIT_DEPTH || !self.meter.charge(1) {
            return;
        }
        let mut locals = Vec::new();
        if let Some(vals) = self.eval_syn_media_expr(SynMediaScope::Component(comp), syn_expr, &mut locals, false, 0) {
            for val in &vals {
                self.collect_media_value_video_posters(val, &[], 0, found);
            }
            return;
        }
        let next_depth = depth.saturating_add(1);
        match &syn_expr.kind {
            syn::ExprKind::If { then, otherwise, .. } => {
                self.collect_syn_expr_video_posters(comp, then, found, visited_props, next_depth);
                self.collect_syn_expr_video_posters(comp, otherwise, found, visited_props, next_depth);
            }
            syn::ExprKind::Match { cases, .. } => {
                for case in cases {
                    self.collect_syn_expr_video_posters(comp, &case.value, found, visited_props, next_depth);
                }
            }
            syn::ExprKind::Binary { operator: syn::Operator::Otherwise, left, right } => {
                self.collect_syn_expr_video_posters(comp, left, found, visited_props, next_depth);
                self.collect_syn_expr_video_posters(comp, right, found, visited_props, next_depth);
            }
            syn::ExprKind::List(items) => {
                for item in items {
                    self.collect_syn_expr_video_posters(comp, item, found, visited_props, next_depth);
                }
            }
            syn::ExprKind::Index { of, .. } => {
                self.collect_syn_expr_video_posters(comp, of, found, visited_props, next_depth);
            }
            syn::ExprKind::Call { arguments, .. } => {
                for arg in arguments {
                    self.collect_syn_expr_video_posters(comp, &arg.value, found, visited_props, next_depth);
                }
            }
            syn::ExprKind::Name(name) => {
                if let Some(info) = self.components.get(comp) {
                    if let Some(Member::Prop(p_idx)) = info.members.get(name.as_str()) {
                        if let Some(MediaPropValues::Known(vals)) = self.media_props.get(&(comp, *p_idx)) {
                            for val in vals {
                                self.collect_media_value_video_posters(val, &[], 0, found);
                            }
                        } else {
                            self.collect_prop_caller_video_posters(comp, *p_idx, found, visited_props, next_depth);
                        }
                    } else if let Some(Member::Derive(d_idx)) = info.members.get(name.as_str())
                        && let Some(Some(checked_val)) = info.derive_values.get(*d_idx)
                    {
                        self.collect_checked_expr_video_posters(comp, checked_val, found);
                    } else if let Some(Member::State(s_idx)) = info.members.get(name.as_str())
                        && let Some(Some(checked_val)) = info.state_values.get(*s_idx)
                    {
                        self.collect_checked_expr_video_posters(comp, checked_val, found);
                    }
                }
            }
            _ => {}
        }
    }

    /// Collects folder videos flowing into one `VideoSource::Runtime`
    /// `video <expr>` for any reachable component (production or preview),
    /// walking props, `derive`, `fact`, records/fields, lists/indexing,
    /// helper functions, and nested `if`/`match` action steps with full parity
    /// with `collect_runtime_image_folder_pictures`, validates video limits
    /// against production budgets only for production-reachable components, and
    /// retains them in `self.runtime_folder_videos` for `scene.assets`
    /// (`UNIV-8051`, `UNIV-8367`).
    pub(in crate::check) fn collect_runtime_video_folder_assets(
        &mut self,
        component: usize,
        file: usize,
        span: Span,
        expr: &Expr,
    ) -> Option<Vec<String>> {
        if self.folder_videos.is_empty() || !self.media_reachable_components.contains(&component) {
            return Some(Vec::new());
        }
        let in_prod = self.media_prod_reachable_components.contains(&component);
        let mut found: BTreeSet<usize> = BTreeSet::new();
        self.collect_checked_expr_folder_pictures(component, ExprOrigin::View, expr, &mut found);
        let mut collected = Vec::new();
        for asset_idx in found {
            if !self.meter.charge(1) {
                return Some(collected);
            }
            let Some(asset) = self.assets.get(asset_idx) else {
                continue;
            };
            let crate::AssetKind::Video { width, height } = asset.kind else {
                continue;
            };
            let (path, width, height) = if in_prod {
                let checked = self.check_video_limits(file, span, asset.path, width, height, asset.bytes)?;
                checked
            } else {
                (asset.path.to_owned(), width, height)
            };
            collected.push(path.clone());
            if self.runtime_folder_video_indices.insert(asset_idx) {
                self.runtime_folder_videos.push(crate::checked::VideoAsset { path, width, height });
            }
        }
        Some(collected)
    }

    fn media_prop_values_equal(&self, a: Option<&MediaPropValues>, b: Option<&MediaPropValues>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(MediaPropValues::Dynamic), Some(MediaPropValues::Dynamic)) => true,
            (Some(MediaPropValues::Known(xs)), Some(MediaPropValues::Known(ys))) if xs.len() == ys.len() => {
                xs.iter().zip(ys.iter()).all(|(x, y)| self.values_equal(x, y).unwrap_or(false))
            }
            _ => false,
        }
    }

    fn merge_media_prop_entry(
        &self,
        map: &mut BTreeMap<(usize, usize), MediaPropValues>,
        key: (usize, usize),
        evaluated: Option<Vec<MediaValue>>,
    ) {
        match (map.get_mut(&key), evaluated) {
            (None, Some(vals)) if !vals.is_empty() && vals.len() <= MAX_PROP_CANDIDATES => {
                let mut deduped = Vec::with_capacity(vals.len());
                for val in vals {
                    if !self.meter.charge(1) {
                        return;
                    }
                    let already = deduped
                        .iter()
                        .any(|held| self.values_equal(held, &val).unwrap_or(false));
                    if !already {
                        deduped.push(val);
                    }
                }
                map.insert(key, MediaPropValues::Known(deduped));
            }
            (None, _) => {
                map.insert(key, MediaPropValues::Dynamic);
            }
            (Some(MediaPropValues::Known(existing)), Some(vals)) if !vals.is_empty() => {
                let mut overflow = false;
                for val in vals {
                    if !self.meter.charge(1) {
                        return;
                    }
                    let already = existing
                        .iter()
                        .any(|held| self.values_equal(held, &val).unwrap_or(false));
                    if !already {
                        if existing.len() >= MAX_PROP_CANDIDATES {
                            overflow = true;
                            break;
                        }
                        existing.push(val);
                    }
                }
                if overflow {
                    map.insert(key, MediaPropValues::Dynamic);
                }
            }
            (Some(slot), _) => {
                *slot = MediaPropValues::Dynamic;
            }
        }
    }

    fn is_monotone_media_prop_update(
        &self,
        old: Option<&MediaPropValues>,
        new: Option<&MediaPropValues>,
    ) -> bool {
        match (old, new) {
            (None, Some(_)) | (_, Some(MediaPropValues::Dynamic)) => true,
            (Some(MediaPropValues::Known(old_vals)), Some(MediaPropValues::Known(new_vals))) => {
                for old_v in old_vals {
                    if !self.meter.charge(1) {
                        return false;
                    }
                    if !new_vals.iter().any(|new_v| self.values_equal(old_v, new_v).unwrap_or(false)) {
                        return false;
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn join_media_prop_into(
        &mut self,
        prod: bool,
        key: (usize, usize),
        incoming: &MediaPropValues,
    ) -> bool {
        let existing = if prod {
            self.prod_media_props.get(&key)
        } else {
            self.media_props.get(&key)
        };
        match (existing, incoming) {
            (Some(MediaPropValues::Dynamic), _) => false,
            (None | Some(MediaPropValues::Known(_)), MediaPropValues::Dynamic) => {
                if prod {
                    self.prod_media_props.insert(key, MediaPropValues::Dynamic);
                } else {
                    self.media_props.insert(key, MediaPropValues::Dynamic);
                }
                true
            }
            (None, MediaPropValues::Known(vals)) => {
                let mut copied = Vec::with_capacity(vals.len());
                let mut overflow = false;
                for val in vals {
                    if !self.meter.charge(1) {
                        return false;
                    }
                    let Ok(cloned) = self.clone_media_value(val) else {
                        overflow = true;
                        break;
                    };
                    copied.push(cloned);
                }
                let next = if overflow { MediaPropValues::Dynamic } else { MediaPropValues::Known(copied) };
                if prod {
                    self.prod_media_props.insert(key, next);
                } else {
                    self.media_props.insert(key, next);
                }
                true
            }
            (Some(MediaPropValues::Known(existing_vals)), MediaPropValues::Known(vals)) => {
                let mut to_add: Vec<MediaValue> = Vec::new();
                let mut overflow = false;
                for val in vals {
                    if !self.meter.charge(1) {
                        return false;
                    }
                    let already = existing_vals
                        .iter()
                        .chain(to_add.iter())
                        .any(|held| self.values_equal(held, val).unwrap_or(false));
                    if !already {
                        if existing_vals.len().saturating_add(to_add.len()) >= MAX_PROP_CANDIDATES {
                            overflow = true;
                            break;
                        }
                        let Ok(cloned) = self.clone_media_value(val) else {
                            overflow = true;
                            break;
                        };
                        to_add.push(cloned);
                    }
                }
                if overflow {
                    if prod {
                        self.prod_media_props.insert(key, MediaPropValues::Dynamic);
                    } else {
                        self.media_props.insert(key, MediaPropValues::Dynamic);
                    }
                    return true;
                }
                if to_add.is_empty() {
                    return false;
                }
                let map = if prod { &mut self.prod_media_props } else { &mut self.media_props };
                if let Some(MediaPropValues::Known(slot)) = map.get_mut(&key) {
                    slot.extend(to_add);
                }
                true
            }
        }
    }

    fn recompute_merged_media_prop(
        &self,
        key: (usize, usize),
        contributors: &BTreeSet<usize>,
        per_caller: &BTreeMap<usize, BTreeMap<(usize, usize), MediaPropValues>>,
    ) -> Option<MediaPropValues> {
        let mut merged: Option<MediaPropValues> = None;
        for &caller in contributors {
            if !self.meter.charge(1) {
                return merged;
            }
            let Some(entry) = per_caller.get(&caller).and_then(|m| m.get(&key)) else {
                continue;
            };
            match (&mut merged, entry) {
                (_, MediaPropValues::Dynamic) => return Some(MediaPropValues::Dynamic),
                (None, MediaPropValues::Known(vals)) => {
                    let mut copied = Vec::with_capacity(vals.len());
                    for val in vals {
                        if !self.meter.charge(1) {
                            return None;
                        }
                        let Ok(cloned) = self.clone_media_value(val) else {
                            return Some(MediaPropValues::Dynamic);
                        };
                        copied.push(cloned);
                    }
                    merged = Some(MediaPropValues::Known(copied));
                }
                (Some(MediaPropValues::Known(existing)), MediaPropValues::Known(vals)) => {
                    for val in vals {
                        if !self.meter.charge(1) {
                            return merged;
                        }
                        let already = existing
                            .iter()
                            .any(|held| self.values_equal(held, val).unwrap_or(false));
                        if !already {
                            if existing.len() >= MAX_PROP_CANDIDATES {
                                return Some(MediaPropValues::Dynamic);
                            }
                            let Ok(cloned) = self.clone_media_value(val) else {
                                return Some(MediaPropValues::Dynamic);
                            };
                            existing.push(cloned);
                        }
                    }
                }
                (Some(MediaPropValues::Dynamic), _) => return Some(MediaPropValues::Dynamic),
            }
        }
        merged
    }

    fn is_monotone_prop_pics_update(
        &self,
        old: Option<&PropFolderPictures>,
        new: Option<&PropFolderPictures>,
    ) -> bool {
        match (old, new) {
            (None, Some(_)) => true,
            (Some(old_map), Some(new_map)) => {
                for (path, old_set) in old_map {
                    if !self.meter.charge(old_set.len().max(1)) {
                        return false;
                    }
                    if !new_map.get(path).is_some_and(|new_set| old_set.is_subset(new_set)) {
                        return false;
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn recompute_merged_prod_pics(
        &self,
        key: (usize, usize),
        contributors: &BTreeSet<usize>,
        per_caller: &BTreeMap<usize, BTreeMap<(usize, usize), PropFolderPictures>>,
    ) -> PropFolderPictures {
        let mut merged: PropFolderPictures = BTreeMap::new();
        for &caller in contributors {
            if !self.meter.charge(1) {
                return merged;
            }
            let Some(by_path) = per_caller.get(&caller).and_then(|m| m.get(&key)) else {
                continue;
            };
            for (path, pics) in by_path {
                if !self.meter.charge(1) {
                    return merged;
                }
                let entry = merged.entry(path.clone()).or_default();
                for &idx in pics {
                    if !self.meter.charge(1) {
                        return merged;
                    }
                    entry.insert(idx);
                }
            }
        }
        merged
    }

    /// Pre-scans component uses reachable from the root component and top-level
    /// `preview` blocks using a deterministic metered worklist with O(1)
    /// incremental monotone joins to record props whose every call site hands
    /// publish-time media or static folder picture value(s), keeping production
    /// reachability and folder pictures strictly isolated from preview-only
    /// callers (`UNIV-8020` Level 3, `UNIV-8327`).
    fn collect_media_props(&mut self) {
        if self.media_steps.is_empty()
            && !self.has_folder_media()
            && self.folder_model3ds.is_empty()
            && self.folder_audios.is_empty()
        {
            return;
        }
        const PREVIEW_CALLER: usize = usize::MAX;
        let component_count = self.components.len();
        let has_previews = !self.preview_files.is_empty();

        self.media_props = BTreeMap::new();
        self.prod_media_props = BTreeMap::new();
        self.prop_folder_pictures = BTreeMap::new();
        self.media_reachable_components = BTreeSet::new();
        self.media_prod_reachable_components = BTreeSet::new();

        let mut per_caller_bindings: BTreeMap<usize, BTreeMap<(usize, usize), MediaPropValues>> = BTreeMap::new();
        let mut per_caller_prod_bindings: BTreeMap<usize, BTreeMap<(usize, usize), MediaPropValues>> = BTreeMap::new();
        let mut per_caller_prod_pics: BTreeMap<usize, BTreeMap<(usize, usize), PropFolderPictures>> = BTreeMap::new();
        let mut contributors: BTreeMap<(usize, usize), BTreeSet<usize>> = BTreeMap::new();
        let mut dirty: BTreeSet<usize> = BTreeSet::new();

        if self.root < component_count {
            self.media_prod_reachable_components.insert(self.root);
            self.media_reachable_components.insert(self.root);
            dirty.insert(self.root);
        }

        // Previews depend only on file-level syntax (never component props),
        // so scan them once up front into preview-inclusive `bindings` ONLY.
        if has_previews {
            let mut preview_bindings: BTreeMap<(usize, usize), MediaPropValues> = BTreeMap::new();
            for &file in &self.preview_files {
                if !self.meter.charge(1) {
                    return;
                }
                let Some(syntax) = self.files.get(file).map(|info| info.syntax) else {
                    continue;
                };
                for preview in &syntax.previews {
                    if !self.meter.charge(1) {
                        return;
                    }
                    let [syn::Node::Element(element)] = preview.nodes.as_slice() else {
                        continue;
                    };
                    let cx = self.cx(Site::File(file));
                    let super::expr::Found::Item(super::Item::Component(target)) =
                        self.find(&cx, element.tag.text.as_str(), super::expr::Space::Value)
                    else {
                        continue;
                    };
                    if target == self.root || self.components.get(target).is_some_and(|info| info.file != file) {
                        continue;
                    }
                    self.media_reachable_components.insert(target);
                    dirty.insert(target);
                    let mut row_locals = ScanRowLocals::default();
                    self.record_use_media_props(
                        SynMediaScope::File(file),
                        target,
                        element.arguments.as_deref().unwrap_or(&[]),
                        &element.attributes,
                        &mut row_locals,
                        has_previews,
                        &mut preview_bindings,
                        None,
                        None,
                    );
                }
            }
            for (key, value) in &preview_bindings {
                if !self.meter.charge(1) {
                    return;
                }
                contributors.entry(*key).or_default().insert(PREVIEW_CALLER);
                self.media_props.insert(*key, value.clone());
            }
            if !preview_bindings.is_empty() {
                per_caller_bindings.insert(PREVIEW_CALLER, preview_bindings);
            }
        }

        while let Some(caller) = dirty.pop_first() {
            if !self.meter.charge(1) {
                return;
            }
            let nodes = if caller == self.root {
                self.table
                    .as_ref()
                    .and_then(|table| table.view)
                    .or_else(|| self.components.get(caller).and_then(|info| info.view_syntax))
            } else {
                self.components.get(caller).and_then(|info| info.view_syntax)
            };
            let Some(nodes) = nodes else {
                continue;
            };
            let in_prod = self.media_prod_reachable_components.contains(&caller);
            let mut callees: BTreeSet<usize> = BTreeSet::new();
            let mut next_bindings: BTreeMap<(usize, usize), MediaPropValues> = BTreeMap::new();
            let mut next_prod_bindings: BTreeMap<(usize, usize), MediaPropValues> = BTreeMap::new();
            let mut next_prod_pics: BTreeMap<(usize, usize), PropFolderPictures> = BTreeMap::new();
            let mut row_locals = ScanRowLocals::default();
            self.scan_view_uses_for_media(
                caller,
                nodes,
                &mut row_locals,
                has_previews,
                0,
                &mut callees,
                &mut next_bindings,
                in_prod.then_some(&mut next_prod_bindings),
                in_prod.then_some(&mut next_prod_pics),
            );
            if self.meter.out() {
                return;
            }

            for target in callees {
                if !self.meter.charge(1) {
                    return;
                }
                let newly_all = self.media_reachable_components.insert(target);
                let newly_prod = in_prod && self.media_prod_reachable_components.insert(target);
                if newly_all || newly_prod {
                    dirty.insert(target);
                }
            }

            let old_bindings = per_caller_bindings.remove(&caller);
            let old_prod_bindings = per_caller_prod_bindings.remove(&caller);
            let old_prod_pics = per_caller_prod_pics.remove(&caller);

            let mut touched: BTreeSet<(usize, usize)> = BTreeSet::new();
            if let Some(old) = &old_bindings {
                for &key in old.keys() {
                    if !self.meter.charge(1) {
                        return;
                    }
                    touched.insert(key);
                }
            }
            if let Some(old) = &old_prod_bindings {
                for &key in old.keys() {
                    if !self.meter.charge(1) {
                        return;
                    }
                    touched.insert(key);
                }
            }
            if let Some(old) = &old_prod_pics {
                for &key in old.keys() {
                    if !self.meter.charge(1) {
                        return;
                    }
                    touched.insert(key);
                }
            }
            for &key in next_bindings.keys() {
                if !self.meter.charge(1) {
                    return;
                }
                touched.insert(key);
            }
            for &key in next_prod_bindings.keys() {
                if !self.meter.charge(1) {
                    return;
                }
                touched.insert(key);
            }
            for &key in next_prod_pics.keys() {
                if !self.meter.charge(1) {
                    return;
                }
                touched.insert(key);
            }

            for &key in &touched {
                if !self.meter.charge(1) {
                    return;
                }
                let still_contributes = next_bindings.contains_key(&key)
                    || next_prod_bindings.contains_key(&key)
                    || next_prod_pics.contains_key(&key);
                if still_contributes {
                    contributors.entry(key).or_default().insert(caller);
                } else if let Some(set) = contributors.get_mut(&key) {
                    set.remove(&caller);
                }
            }
            if !next_bindings.is_empty() {
                per_caller_bindings.insert(caller, next_bindings);
            }
            if !next_prod_bindings.is_empty() {
                per_caller_prod_bindings.insert(caller, next_prod_bindings);
            }
            if !next_prod_pics.is_empty() {
                per_caller_prod_pics.insert(caller, next_prod_pics);
            }

            for key in touched {
                if !self.meter.charge(1) {
                    return;
                }
                let mut key_changed = false;

                let old_all = old_bindings.as_ref().and_then(|m| m.get(&key));
                let new_all = per_caller_bindings.get(&caller).and_then(|m| m.get(&key));
                if !self.media_prop_values_equal(old_all, new_all) {
                    if let Some(incoming) = new_all
                        && self.is_monotone_media_prop_update(old_all, Some(incoming))
                    {
                        if self.join_media_prop_into(false, key, incoming) {
                            key_changed = true;
                        }
                    } else if let Some(key_contributors) = contributors.get(&key) {
                        let merged_all =
                            self.recompute_merged_media_prop(key, key_contributors, &per_caller_bindings);
                        if !self.media_prop_values_equal(self.media_props.get(&key), merged_all.as_ref()) {
                            key_changed = true;
                            match merged_all {
                                Some(val) => {
                                    self.media_props.insert(key, val);
                                }
                                None => {
                                    self.media_props.remove(&key);
                                }
                            }
                        }
                    }
                }

                let old_prod = old_prod_bindings.as_ref().and_then(|m| m.get(&key));
                let new_prod = per_caller_prod_bindings.get(&caller).and_then(|m| m.get(&key));
                if !self.media_prop_values_equal(old_prod, new_prod) {
                    if let Some(incoming) = new_prod
                        && self.is_monotone_media_prop_update(old_prod, Some(incoming))
                    {
                        if self.join_media_prop_into(true, key, incoming) {
                            key_changed = true;
                        }
                    } else if let Some(key_contributors) = contributors.get(&key) {
                        let merged_prod =
                            self.recompute_merged_media_prop(key, key_contributors, &per_caller_prod_bindings);
                        if !self.media_prop_values_equal(self.prod_media_props.get(&key), merged_prod.as_ref()) {
                            key_changed = true;
                            match merged_prod {
                                Some(val) => {
                                    self.prod_media_props.insert(key, val);
                                }
                                None => {
                                    self.prod_media_props.remove(&key);
                                }
                            }
                        }
                    }
                }

                let old_pics = old_prod_pics.as_ref().and_then(|m| m.get(&key));
                let new_pics = per_caller_prod_pics.get(&caller).and_then(|m| m.get(&key));
                if old_pics != new_pics {
                    if let Some(incoming) = new_pics
                        && self.is_monotone_prop_pics_update(old_pics, Some(incoming))
                    {
                        let entry = self.prop_folder_pictures.entry(key).or_default();
                        for (path, pics) in incoming {
                            if !self.meter.charge(1) {
                                return;
                            }
                            let set = entry.entry(path.clone()).or_default();
                            for &idx in pics {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                if set.insert(idx) {
                                    key_changed = true;
                                }
                            }
                        }
                    } else if let Some(key_contributors) = contributors.get(&key) {
                        let merged_pics =
                            self.recompute_merged_prod_pics(key, key_contributors, &per_caller_prod_pics);
                        let pics_opt = (!merged_pics.is_empty()).then_some(merged_pics);
                        if self.prop_folder_pictures.get(&key) != pics_opt.as_ref() {
                            key_changed = true;
                            match pics_opt {
                                Some(pics) => {
                                    self.prop_folder_pictures.insert(key, pics);
                                }
                                None => {
                                    self.prop_folder_pictures.remove(&key);
                                }
                            }
                        }
                    }
                }

                if self.meter.out() {
                    return;
                }
                if key_changed {
                    dirty.insert(key.0);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_view_uses_for_media(
        &self,
        caller: usize,
        nodes: &'a [syn::Node],
        row_locals: &mut ScanRowLocals<'a>,
        has_previews: bool,
        depth: usize,
        callees: &mut BTreeSet<usize>,
        bindings: &mut BTreeMap<(usize, usize), MediaPropValues>,
        mut prod_bindings: Option<&mut BTreeMap<(usize, usize), MediaPropValues>>,
        mut prod_prop_pictures: Option<&mut BTreeMap<(usize, usize), PropFolderPictures>>,
    ) {
        if depth >= MAX_EMIT_DEPTH {
            return;
        }
        let next_depth = depth.saturating_add(1);
        let track_prod = prod_bindings.is_some() || prod_prop_pictures.is_some();
        for node in nodes {
            if !self.meter.charge(1) {
                return;
            }
            match node {
                syn::Node::Element(element) => {
                    let tag = element.tag.text.as_str();
                    if let Some(target) = self.component_in_reach(caller, tag) {
                        callees.insert(target);
                        self.record_use_media_props(
                            SynMediaScope::Component(caller),
                            target,
                            element.arguments.as_deref().unwrap_or(&[]),
                            &element.attributes,
                            row_locals,
                            has_previews,
                            bindings,
                            prod_bindings.as_deref_mut(),
                            prod_prop_pictures.as_deref_mut(),
                        );
                    }
                    self.scan_view_uses_for_media(
                        caller,
                        &element.children,
                        row_locals,
                        has_previews,
                        next_depth,
                        callees,
                        bindings,
                        prod_bindings.as_deref_mut(),
                        prod_prop_pictures.as_deref_mut(),
                    );
                }
                syn::Node::If { condition, then, otherwise, .. } => {
                    let cond_all = self.eval_syn_media_expr(
                        SynMediaScope::Component(caller),
                        condition,
                        &mut row_locals.all,
                        false,
                        0,
                    );
                    let cond_prod = if track_prod && has_previews {
                        self.eval_syn_media_expr(
                            SynMediaScope::Component(caller),
                            condition,
                            &mut row_locals.prod,
                            true,
                            0,
                        )
                    } else {
                        None
                    };
                    let then_unreachable_all = matches!(cond_all.as_deref(), Some([MediaValue::Bool(false)]));
                    let then_unreachable_prod = !track_prod
                        || then_unreachable_all
                        || (has_previews && matches!(cond_prod.as_deref(), Some([MediaValue::Bool(false)])));
                    if !(then_unreachable_all && then_unreachable_prod) {
                        self.scan_view_uses_for_media(
                            caller,
                            then,
                            row_locals,
                            has_previews,
                            next_depth,
                            callees,
                            bindings,
                            if then_unreachable_prod { None } else { prod_bindings.as_deref_mut() },
                            if then_unreachable_prod { None } else { prod_prop_pictures.as_deref_mut() },
                        );
                    }
                    if let Some(other) = otherwise {
                        let else_unreachable_all = matches!(cond_all.as_deref(), Some([MediaValue::Bool(true)]));
                        let else_unreachable_prod = !track_prod
                            || else_unreachable_all
                            || (has_previews && matches!(cond_prod.as_deref(), Some([MediaValue::Bool(true)])));
                        if !(else_unreachable_all && else_unreachable_prod) {
                            self.scan_view_uses_for_media(
                                caller,
                                &other.nodes,
                                row_locals,
                                has_previews,
                                next_depth,
                                callees,
                                bindings,
                                if else_unreachable_prod { None } else { prod_bindings.as_deref_mut() },
                                if else_unreachable_prod { None } else { prod_prop_pictures.as_deref_mut() },
                            );
                        }
                    }
                }
                syn::Node::IfCase { then, otherwise, .. } => {
                    self.scan_view_uses_for_media(
                        caller,
                        then,
                        row_locals,
                        has_previews,
                        next_depth,
                        callees,
                        bindings,
                        prod_bindings.as_deref_mut(),
                        prod_prop_pictures.as_deref_mut(),
                    );
                    if let Some(other) = otherwise {
                        self.scan_view_uses_for_media(
                            caller,
                            &other.nodes,
                            row_locals,
                            has_previews,
                            next_depth,
                            callees,
                            bindings,
                            prod_bindings.as_deref_mut(),
                            prod_prop_pictures.as_deref_mut(),
                        );
                    }
                }
                syn::Node::Match { value, cases, .. } => {
                    let subject_all = self.eval_syn_media_expr(
                        SynMediaScope::Component(caller),
                        value,
                        &mut row_locals.all,
                        false,
                        0,
                    );
                    let subject_prod = if track_prod && has_previews {
                        self.eval_syn_media_expr(
                            SynMediaScope::Component(caller),
                            value,
                            &mut row_locals.prod,
                            true,
                            0,
                        )
                    } else {
                        None
                    };
                    for case in cases {
                        if !self.meter.charge(1) {
                            return;
                        }
                        if let syn::Pattern::Some(name) = &case.pattern {
                            let inner_all = self.extract_some_candidates(subject_all.as_deref());
                            let inner_prod = if track_prod && has_previews {
                                self.extract_some_candidates(subject_prod.as_deref())
                            } else {
                                Vec::new()
                            };
                            // An unreachable `some(name)` arm on a statically known
                            // `none`-only subject must contribute Bottom (nothing),
                            // never `Dynamic`, so later `some(...)` callers grow
                            // monotonically without triggering O(N^2) rescans.
                            let some_unreachable_all = subject_all.is_some() && inner_all.is_empty();
                            let some_unreachable_prod = !track_prod
                                || some_unreachable_all
                                || (has_previews && subject_prod.is_some() && inner_prod.is_empty());
                            if some_unreachable_all && some_unreachable_prod {
                                continue;
                            }
                            let reads_prop = self.syn_expr_reads_prop(
                                caller,
                                value,
                                row_locals.prod_sources.as_slice(),
                                0,
                            );
                            let pic_source = if some_unreachable_prod || !self.has_folder_media() {
                                ScanRowPicSource::Empty
                            } else if reads_prop {
                                ScanRowPicSource::Expr(value)
                            } else if has_previews {
                                if subject_prod.is_some() {
                                    ScanRowPicSource::Values(Rc::new(inner_prod.clone()))
                                } else {
                                    ScanRowPicSource::Expr(value)
                                }
                            } else if subject_all.is_some() {
                                ScanRowPicSource::Values(Rc::new(inner_all.clone()))
                            } else {
                                ScanRowPicSource::Expr(value)
                            };
                            // Always push (even empty) to shadow outer bindings of the same name.
                            row_locals.all.push((name.text.as_str(), inner_all));
                            if !some_unreachable_prod && has_previews {
                                row_locals.prod.push((name.text.as_str(), inner_prod));
                            }
                            row_locals.prod_sources.push((name.text.as_str(), pic_source));
                            self.scan_view_uses_for_media(
                                caller,
                                &case.nodes,
                                row_locals,
                                has_previews,
                                next_depth,
                                callees,
                                bindings,
                                if some_unreachable_prod { None } else { prod_bindings.as_deref_mut() },
                                if some_unreachable_prod { None } else { prod_prop_pictures.as_deref_mut() },
                            );
                            row_locals.prod_sources.pop();
                            if !some_unreachable_prod && has_previews {
                                row_locals.prod.pop();
                            }
                            row_locals.all.pop();
                        } else {
                            self.scan_view_uses_for_media(
                                caller,
                                &case.nodes,
                                row_locals,
                                has_previews,
                                next_depth,
                                callees,
                                bindings,
                                prod_bindings.as_deref_mut(),
                                prod_prop_pictures.as_deref_mut(),
                            );
                        }
                    }
                }
                syn::Node::For { item, index, list, body, .. } => {
                    let list_all = self.eval_syn_media_expr(
                        SynMediaScope::Component(caller),
                        list,
                        &mut row_locals.all,
                        false,
                        0,
                    );
                    let list_prod = if track_prod && has_previews {
                        self.eval_syn_media_expr(
                            SynMediaScope::Component(caller),
                            list,
                            &mut row_locals.prod,
                            true,
                            0,
                        )
                    } else {
                        None
                    };
                    let item_vals_all = self.extract_list_item_candidates(list_all);
                    let item_vals_prod = if track_prod && has_previews {
                        self.extract_list_item_candidates(list_prod)
                    } else {
                        None
                    };
                    let for_unreachable_all = matches!(&item_vals_all, Some(vals) if vals.is_empty());
                    let for_unreachable_prod = !track_prod
                        || for_unreachable_all
                        || (has_previews && matches!(&item_vals_prod, Some(vals) if vals.is_empty()));
                    if for_unreachable_all && for_unreachable_prod {
                        continue;
                    }
                    let vals_all = item_vals_all.unwrap_or_default();
                    let vals_prod = item_vals_prod.unwrap_or_default();
                    let reads_prop = self.syn_expr_reads_prop(
                        caller,
                        list,
                        row_locals.prod_sources.as_slice(),
                        0,
                    );
                    let pic_source = if for_unreachable_prod || !self.has_folder_media() {
                        ScanRowPicSource::Empty
                    } else if reads_prop {
                        ScanRowPicSource::Expr(list)
                    } else if has_previews {
                        if !vals_prod.is_empty() {
                            ScanRowPicSource::Values(Rc::new(vals_prod.clone()))
                        } else {
                            ScanRowPicSource::Expr(list)
                        }
                    } else if !vals_all.is_empty() {
                        ScanRowPicSource::Values(Rc::new(vals_all.clone()))
                    } else {
                        ScanRowPicSource::Expr(list)
                    };
                    // Always shadow `item` (and `index`, if given) so dynamic `for`
                    // variables never accidentally capture outer members.
                    row_locals.all.push((item.text.as_str(), vals_all));
                    if !for_unreachable_prod && has_previews {
                        row_locals.prod.push((item.text.as_str(), vals_prod));
                    }
                    row_locals.prod_sources.push((item.text.as_str(), pic_source));
                    if let Some(idx_name) = index {
                        row_locals.all.push((idx_name.text.as_str(), Vec::new()));
                        if !for_unreachable_prod && has_previews {
                            row_locals.prod.push((idx_name.text.as_str(), Vec::new()));
                        }
                        row_locals.prod_sources.push((idx_name.text.as_str(), ScanRowPicSource::Empty));
                    }
                    self.scan_view_uses_for_media(
                        caller,
                        body,
                        row_locals,
                        has_previews,
                        next_depth,
                        callees,
                        bindings,
                        if for_unreachable_prod { None } else { prod_bindings.as_deref_mut() },
                        if for_unreachable_prod { None } else { prod_prop_pictures.as_deref_mut() },
                    );
                    if index.is_some() {
                        row_locals.prod_sources.pop();
                        if !for_unreachable_prod && has_previews {
                            row_locals.prod.pop();
                        }
                        row_locals.all.pop();
                    }
                    row_locals.prod_sources.pop();
                    if !for_unreachable_prod && has_previews {
                        row_locals.prod.pop();
                    }
                    row_locals.all.pop();
                }
            }
        }
    }

    fn extract_some_candidates(&self, subject: Option<&[MediaValue]>) -> Vec<MediaValue> {
        let mut inner_vals = Vec::new();
        if let Some(subj_vals) = subject {
            for v in subj_vals {
                if !self.meter.charge(1) {
                    return Vec::new();
                }
                if let MediaValue::Some(inner) = v {
                    let already = inner_vals
                        .iter()
                        .any(|held| self.values_equal(held, inner).unwrap_or(false));
                    if !already
                        && inner_vals.len() < MAX_PROP_CANDIDATES
                        && let Ok(copied) = self.clone_media_value(inner)
                    {
                        inner_vals.push(copied);
                    }
                }
            }
        }
        inner_vals
    }

    fn extract_list_item_candidates(&self, list_vals: Option<Vec<MediaValue>>) -> Option<Vec<MediaValue>> {
        let list_vals = list_vals?;
        if list_vals.is_empty() {
            return None;
        }
        let mut item_vals = Vec::new();
        for lv in list_vals {
            if !self.meter.charge(1) {
                return None;
            }
            let MediaValue::List(elems) = lv else {
                return None;
            };
            for elem in elems {
                if !self.meter.charge(1) {
                    return None;
                }
                let already = item_vals
                    .iter()
                    .any(|held| self.values_equal(held, &elem).unwrap_or(false));
                if !already {
                    if item_vals.len() >= MAX_PROP_CANDIDATES {
                        return None;
                    }
                    item_vals.push(elem);
                }
            }
        }
        Some(item_vals)
    }

    fn component_in_reach(&self, caller: usize, name: &str) -> Option<usize> {
        let cx = self.cx(Site::Component(caller));
        match self.find(&cx, name, super::expr::Space::Value) {
            super::expr::Found::Item(super::Item::Component(used)) => Some(used),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_use_media_props(
        &self,
        scope: SynMediaScope,
        target: usize,
        arguments: &'a [syn::Argument],
        attributes: &'a [syn::Attribute],
        row_locals: &mut ScanRowLocals<'a>,
        has_previews: bool,
        bindings: &mut BTreeMap<(usize, usize), MediaPropValues>,
        mut prod_bindings: Option<&mut BTreeMap<(usize, usize), MediaPropValues>>,
        mut prod_prop_pictures: Option<&mut BTreeMap<(usize, usize), PropFolderPictures>>,
    ) {
        let Some(target_info) = self.components.get(target) else { return };
        if !self.meter.charge(arguments.len().saturating_add(attributes.len()).max(1)) {
            return;
        }
        let mut by_name: BTreeMap<&'a str, &'a syn::Expr> = BTreeMap::new();
        for arg in arguments {
            if let Some(name) = arg_named(arg) {
                by_name.entry(name).or_insert(&arg.value);
            }
        }
        for attr in attributes {
            by_name.entry(attr.name.text.as_str()).or_insert(&attr.value);
        }
        for (prop_idx, prop) in target_info.props.iter().enumerate() {
            if !self.meter.charge(1) {
                return;
            }
            let prop_name = prop.name.text.as_str();
            let given = by_name.get(prop_name).copied();
            let default_expr = target_info.prop_syntax.get(prop_idx).and_then(|f| f.default.as_ref());
            let checked_default = target_info.prop_defaults.get(prop_idx).and_then(Option::as_deref);
            let eval_default = |prod_only: bool| -> Option<Vec<MediaValue>> {
                if let Some(checked) = checked_default
                    && let Ok(val) = self.eval_expr(&Env::default(), checked, target_info.file)
                {
                    return Some(vec![val]);
                }
                default_expr.and_then(|expr| {
                    let mut empty_locals = Vec::new();
                    self.eval_syn_media_expr(SynMediaScope::File(target_info.file), expr, &mut empty_locals, prod_only, 0)
                        .map(|vals| {
                            vals.into_iter()
                                .map(|v| self.coerce_syn_media_value(&prop.ty, v, 0))
                                .collect::<Vec<_>>()
                        })
                })
            };
            let evaluated = match given {
                Some(expr) => self.eval_syn_media_expr(scope, expr, &mut row_locals.all, false, 0).map(|vals| {
                    vals.into_iter()
                        .map(|v| self.coerce_syn_media_value(&prop.ty, v, 0))
                        .collect::<Vec<_>>()
                }),
                None if default_expr.is_some() => eval_default(false),
                None if matches!(prop.ty, Ty::Optional(_)) => Some(vec![MediaValue::None]),
                None => None,
            };
            let key = (target, prop_idx);
            if prod_bindings.is_some() || prod_prop_pictures.is_some() {
                let prod_evaluated = if has_previews {
                    match given {
                        Some(expr) => self
                            .eval_syn_media_expr(scope, expr, &mut row_locals.prod, true, 0)
                            .map(|vals| {
                                vals.into_iter()
                                    .map(|v| self.coerce_syn_media_value(&prop.ty, v, 0))
                                    .collect::<Vec<_>>()
                            }),
                        None if default_expr.is_some() => eval_default(true),
                        None if matches!(prop.ty, Ty::Optional(_)) => Some(vec![MediaValue::None]),
                        None => None,
                    }
                } else {
                    evaluated.clone()
                };
                if let Some(prod_pics) = prod_prop_pictures.as_deref_mut()
                    && self.has_folder_media()
                {
                    let val_file = if given.is_some() {
                        match scope {
                            SynMediaScope::Component(caller) => self.components.get(caller).map_or(0, |info| info.file),
                            SynMediaScope::File(file) => file,
                        }
                    } else {
                        target_info.file
                    };
                    let preserve_prop_ownership = matches!(
                        (scope, given),
                        (SynMediaScope::Component(caller), Some(expr))
                            if self.syn_expr_reads_prop(caller, expr, row_locals.prod_sources.as_slice(), 0)
                    );
                    if let Some(paths) = self.collect_ty_picture_field_paths(&prop.ty) {
                        for (checked_proj, mut syn_proj) in paths {
                            if !self.meter.charge(1) {
                                return;
                            }
                            let mut found_pics = BTreeSet::new();
                            if !preserve_prop_ownership
                                && let Some(vals) = &prod_evaluated
                            {
                                for val in vals {
                                    if !self.meter.charge(1) {
                                        return;
                                    }
                                    self.collect_media_value_projected_folder_pictures(
                                        val_file,
                                        val,
                                        &checked_proj,
                                        0,
                                        &mut found_pics,
                                    );
                                }
                            } else if let (SynMediaScope::Component(caller), Some(expr)) = (scope, given) {
                                self.collect_syn_expr_folder_pictures(
                                    caller,
                                    expr,
                                    row_locals.prod_sources.as_slice(),
                                    &mut syn_proj,
                                    0,
                                    &mut found_pics,
                                );
                            } else if given.is_none()
                                && let Some(checked) = checked_default
                            {
                                self.collect_checked_default_folder_pictures(
                                    target,
                                    target_info.file,
                                    checked,
                                    checked_proj.clone(),
                                    &mut found_pics,
                                );
                            }
                            if !found_pics.is_empty() {
                                prod_pics
                                    .entry(key)
                                    .or_default()
                                    .entry(checked_proj)
                                    .or_default()
                                    .extend(found_pics);
                            }
                        }
                    } else {
                        let mut found_pics = BTreeSet::new();
                        if !preserve_prop_ownership
                            && let Some(vals) = &prod_evaluated
                        {
                            for val in vals {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                self.collect_media_value_folder_pictures(val_file, val, 0, &mut found_pics);
                            }
                        } else if let (SynMediaScope::Component(caller), Some(expr)) = (scope, given) {
                            let mut field_proj = Vec::new();
                            self.collect_syn_expr_folder_pictures(
                                caller,
                                expr,
                                row_locals.prod_sources.as_slice(),
                                &mut field_proj,
                                0,
                                &mut found_pics,
                            );
                        } else if given.is_none()
                            && let Some(checked) = checked_default
                        {
                            self.collect_checked_default_folder_pictures(
                                target,
                                target_info.file,
                                checked,
                                Vec::new(),
                                &mut found_pics,
                            );
                        }
                        if !found_pics.is_empty() {
                            prod_pics
                                .entry(key)
                                .or_default()
                                .entry(Vec::new())
                                .or_default()
                                .extend(found_pics);
                        }
                    }
                }
                if let Some(prod_map) = prod_bindings.as_deref_mut() {
                    self.merge_media_prop_entry(prod_map, key, prod_evaluated);
                }
            }
            self.merge_media_prop_entry(bindings, key, evaluated);
        }
    }

    fn coerce_syn_media_value(&self, ty: &Ty, val: MediaValue, depth: usize) -> MediaValue {
        if !self.meter.charge(1) || depth >= MAX_EMIT_DEPTH {
            return val;
        }
        let next_depth = depth.saturating_add(1);
        match ty {
            Ty::Optional(inner) => match val {
                MediaValue::None => MediaValue::None,
                MediaValue::Some(v) => MediaValue::Some(Box::new(self.coerce_syn_media_value(inner, *v, next_depth))),
                other => MediaValue::Some(Box::new(self.coerce_syn_media_value(inner, other, next_depth))),
            },
            Ty::Enum(enum_id) => match val {
                MediaValue::Text { value, media_step: None } => {
                    if !self.meter.charge(value.len().max(1)) {
                        return MediaValue::Text { value, media_step: None };
                    }
                    let found = self
                        .sets
                        .get(enum_id.set)
                        .and_then(|set| set.values.get(value.as_str()).copied());
                    if let Some(idx) = found {
                        MediaValue::Enum { of: *enum_id, value: idx, word: value }
                    } else {
                        MediaValue::Text { value, media_step: None }
                    }
                }
                other => other,
            },
            Ty::Text => match val {
                MediaValue::Enum { word, .. } => MediaValue::Text { value: word, media_step: None },
                other => other,
            },
            Ty::List(elem_ty) => match val {
                MediaValue::List(items) => {
                    if !self.meter.charge(items.len().max(1)) {
                        return MediaValue::List(items);
                    }
                    let mut coerced = Vec::with_capacity(items.len());
                    for item in items {
                        coerced.push(self.coerce_syn_media_value(elem_ty, item, next_depth));
                    }
                    MediaValue::List(coerced)
                }
                other => other,
            },
            Ty::Shape(shape_id) => match val {
                MediaValue::Record { shape, fields } if shape == *shape_id => {
                    if let Some(decl) = self.shapes.get(shape.0)
                        && decl.fields.len() == fields.len()
                        && self.meter.charge(fields.len().max(1))
                    {
                        let mut coerced = Vec::with_capacity(fields.len());
                        for (field_decl, field_val) in decl.fields.iter().zip(fields) {
                            coerced.push(self.coerce_syn_media_value(&field_decl.ty, field_val, next_depth));
                        }
                        MediaValue::Record { shape, fields: coerced }
                    } else {
                        MediaValue::Record { shape, fields }
                    }
                }
                other => other,
            },
            _ => val,
        }
    }

    fn coerce_syn_binary_operands(
        &self,
        op: Operator,
        lhs: MediaValue,
        rhs: MediaValue,
        depth: usize,
    ) -> (MediaValue, MediaValue) {
        if !self.meter.charge(1) || depth >= MAX_EMIT_DEPTH {
            return (lhs, rhs);
        }
        let next_depth = depth.saturating_add(1);
        match op {
            Operator::Equal | Operator::NotEqual => match (lhs, rhs) {
                (MediaValue::Enum { of, value, word }, rhs @ MediaValue::Text { media_step: None, .. }) => {
                    let rhs = self.coerce_syn_media_value(&Ty::Enum(of), rhs, next_depth);
                    (MediaValue::Enum { of, value, word }, rhs)
                }
                (lhs @ MediaValue::Text { media_step: None, .. }, MediaValue::Enum { of, value, word }) => {
                    let lhs = self.coerce_syn_media_value(&Ty::Enum(of), lhs, next_depth);
                    (lhs, MediaValue::Enum { of, value, word })
                }
                (MediaValue::Some(inner), rhs) if !matches!(rhs, MediaValue::Some(_) | MediaValue::None) => {
                    let (inner, rhs) = self.coerce_syn_binary_operands(op, *inner, rhs, next_depth);
                    (MediaValue::Some(Box::new(inner)), MediaValue::Some(Box::new(rhs)))
                }
                (lhs, MediaValue::Some(inner)) if !matches!(lhs, MediaValue::Some(_) | MediaValue::None) => {
                    let (lhs, inner) = self.coerce_syn_binary_operands(op, lhs, *inner, next_depth);
                    (MediaValue::Some(Box::new(lhs)), MediaValue::Some(Box::new(inner)))
                }
                (MediaValue::Some(a), MediaValue::Some(b)) => {
                    let (a, b) = self.coerce_syn_binary_operands(op, *a, *b, next_depth);
                    (MediaValue::Some(Box::new(a)), MediaValue::Some(Box::new(b)))
                }
                (MediaValue::List(a), MediaValue::List(b)) if a.len() == b.len() => {
                    if !self.meter.charge(a.len().max(1)) {
                        return (MediaValue::List(a), MediaValue::List(b));
                    }
                    let mut lhs_out = Vec::with_capacity(a.len());
                    let mut rhs_out = Vec::with_capacity(b.len());
                    for (x, y) in a.into_iter().zip(b) {
                        let (x, y) = self.coerce_syn_binary_operands(op, x, y, next_depth);
                        lhs_out.push(x);
                        rhs_out.push(y);
                    }
                    (MediaValue::List(lhs_out), MediaValue::List(rhs_out))
                }
                (
                    MediaValue::Record { shape: shape_a, fields: fields_a },
                    MediaValue::Record { shape: shape_b, fields: fields_b },
                ) if shape_a == shape_b && fields_a.len() == fields_b.len() => {
                    if !self.meter.charge(fields_a.len().max(1)) {
                        return (
                            MediaValue::Record { shape: shape_a, fields: fields_a },
                            MediaValue::Record { shape: shape_b, fields: fields_b },
                        );
                    }
                    let mut lhs_out = Vec::with_capacity(fields_a.len());
                    let mut rhs_out = Vec::with_capacity(fields_b.len());
                    for (x, y) in fields_a.into_iter().zip(fields_b) {
                        let (x, y) = self.coerce_syn_binary_operands(op, x, y, next_depth);
                        lhs_out.push(x);
                        rhs_out.push(y);
                    }
                    (
                        MediaValue::Record { shape: shape_a, fields: lhs_out },
                        MediaValue::Record { shape: shape_b, fields: rhs_out },
                    )
                }
                pair => pair,
            },
            Operator::Add => match (lhs, rhs) {
                (MediaValue::Enum { word, .. }, rhs @ MediaValue::Text { .. }) => {
                    (MediaValue::Text { value: word, media_step: None }, rhs)
                }
                (lhs @ MediaValue::Text { .. }, MediaValue::Enum { word, .. }) => {
                    (lhs, MediaValue::Text { value: word, media_step: None })
                }
                (MediaValue::Enum { word: a, .. }, MediaValue::Enum { word: b, .. }) => (
                    MediaValue::Text { value: a, media_step: None },
                    MediaValue::Text { value: b, media_step: None },
                ),
                pair => pair,
            },
            _ => (lhs, rhs),
        }
    }

    fn push_unique_media_value(&self, out: &mut Vec<MediaValue>, val: MediaValue) -> bool {
        if !self.meter.charge(1) {
            return false;
        }
        let already = out.iter().any(|held| self.values_equal(held, &val).unwrap_or(false));
        if already {
            return true;
        }
        if out.len() >= MAX_PROP_CANDIDATES {
            return false;
        }
        out.push(val);
        true
    }

    /// Lightweight evaluator on syntax expressions for component prop uses,
    /// `for` list iterables, shape constructors, `some(...)`, `none`, enum
    /// members, `if`/`match` branches, derives, and props in reach (UNIV-8020).
    fn eval_syn_media_expr(
        &self,
        scope: SynMediaScope,
        expr: &'a syn::Expr,
        row_locals: &mut Vec<(&'a str, Vec<MediaValue>)>,
        prod_only: bool,
        depth: usize,
    ) -> Option<Vec<MediaValue>> {
        if !self.meter.charge(1) || depth >= MAX_EMIT_DEPTH {
            return None;
        }
        let next_depth = depth.saturating_add(1);
        match &expr.kind {
            syn::ExprKind::Text(text) => {
                Some(vec![MediaValue::Text { value: self.clone_media_text(text).ok()?, media_step: None }])
            }
            syn::ExprKind::Number(n) => Some(vec![MediaValue::Number(*n)]),
            syn::ExprKind::Boolean(b) => Some(vec![MediaValue::Bool(*b)]),
            syn::ExprKind::None => Some(vec![MediaValue::None]),
            syn::ExprKind::Name(name) => {
                for (local_name, vals) in row_locals.iter().rev() {
                    if !self.meter.charge(1) {
                        return None;
                    }
                    if *local_name == name.as_str() {
                        if vals.is_empty() {
                            return None;
                        }
                        let mut out = Vec::with_capacity(vals.len());
                        for val in vals {
                            out.push(self.clone_media_value(val).ok()?);
                        }
                        return Some(out);
                    }
                }
                if let SynMediaScope::Component(caller) = scope {
                    let info = self.components.get(caller)?;
                    if let Some(member) = info.members.get(name.as_str()) {
                        return match member {
                            Member::Read(idx) => {
                                let asset = self.components.get(self.root)?.reads.get(*idx)?.media_asset.as_ref()?;
                                match asset {
                                    MediaAsset::Constant(val) => Some(vec![self.clone_media_value(val).ok()?]),
                                    MediaAsset::Table { cases, .. } => {
                                        let mut out = Vec::with_capacity(cases.len());
                                        for case in cases {
                                            if !self.push_unique_media_value(&mut out, self.clone_media_value(&case.result).ok()?) {
                                                return None;
                                            }
                                        }
                                        Some(out)
                                    }
                                }
                            }
                            Member::Prop(idx) => {
                                let props_map = if prod_only { &self.prod_media_props } else { &self.media_props };
                                match props_map.get(&(caller, *idx)) {
                                    Some(MediaPropValues::Known(vals)) => {
                                        let mut out = Vec::with_capacity(vals.len());
                                        for val in vals {
                                            if !self.meter.charge(1) {
                                                return None;
                                            }
                                            out.push(self.clone_media_value(val).ok()?);
                                        }
                                        Some(out)
                                    }
                                    Some(MediaPropValues::Dynamic) => {
                                        let prop_ty = info.props.get(*idx)?.ty.clone();
                                        let finite = self.finite_ty(&prop_ty)?;
                                        let domain = self.finite_domain(finite).ok()?;
                                        Some(domain.into_iter().map(|(_, val)| val).collect())
                                    }
                                    None if prod_only => None,
                                    None => {
                                        let prop_ty = info.props.get(*idx)?.ty.clone();
                                        let finite = self.finite_ty(&prop_ty)?;
                                        let domain = self.finite_domain(finite).ok()?;
                                        Some(domain.into_iter().map(|(_, val)| val).collect())
                                    }
                                }
                            }
                            Member::Derive(idx) => {
                                let body = info.derive_values.get(*idx)?.as_ref()?;
                                self.eval_media_candidates_in(caller, body, info.file, prod_only)
                            }
                            Member::State(idx) => {
                                let state_ty = info.state_types.get(*idx)?.as_ref()?;
                                let finite = self.finite_ty(state_ty)?;
                                let domain = self.finite_domain(finite).ok()?;
                                Some(domain.into_iter().map(|(_, val)| val).collect())
                            }
                            _ => None,
                        };
                    }
                }
                let cx = match scope {
                    SynMediaScope::Component(caller) => self.cx(Site::Component(caller)),
                    SynMediaScope::File(file) => self.cx(Site::File(file)),
                };
                if let super::expr::Found::Item(super::Item::Fact(fact_id)) =
                    self.find(&cx, name.as_str(), super::expr::Space::Value)
                {
                    let fact = self.facts.get(fact_id)?;
                    let body = fact.value.as_ref()?;
                    let comp = match scope {
                        SynMediaScope::Component(caller) => caller,
                        SynMediaScope::File(_) => self.root,
                    };
                    return self.eval_media_candidates_in(comp, body, fact.file, prod_only);
                }
                None
            }
            syn::ExprKind::Field { of, name, .. } => {
                let bases = self.eval_syn_media_expr(scope, of, row_locals, prod_only, next_depth)?;
                let mut out = Vec::with_capacity(bases.len());
                for base in bases {
                    if !self.meter.charge(1) {
                        return None;
                    }
                    let MediaValue::Record { shape, fields } = base else { return None };
                    let decl = self.shapes.get(shape.0)?;
                    if !self.meter.charge(decl.fields.len().max(1)) {
                        return None;
                    }
                    let field_idx = decl.fields.iter().position(|f| f.name.text == name.text)?;
                    let val = fields.into_iter().nth(field_idx)?;
                    if !self.push_unique_media_value(&mut out, val) {
                        return None;
                    }
                }
                Some(out)
            }
            syn::ExprKind::List(items) => {
                if !self.meter.charge(items.len().max(1)) {
                    return None;
                }
                let mut evaluated: Vec<Vec<MediaValue>> = Vec::with_capacity(items.len());
                for item in items {
                    let vals = self.eval_syn_media_expr(scope, item, row_locals, prod_only, next_depth)?;
                    if vals.is_empty() {
                        return None;
                    }
                    evaluated.push(vals);
                }
                let mut lists: Vec<Vec<MediaValue>> = vec![Vec::with_capacity(items.len())];
                for choices in evaluated {
                    if lists.len().saturating_mul(choices.len()) > MAX_PROP_CANDIDATES {
                        return None;
                    }
                    let mut next_lists = Vec::with_capacity(lists.len().saturating_mul(choices.len()));
                    for prefix in &lists {
                        for choice in &choices {
                            if !self.meter.charge(prefix.len().saturating_add(1)) {
                                return None;
                            }
                            let mut row = Vec::with_capacity(prefix.len().saturating_add(1));
                            for existing in prefix {
                                row.push(self.clone_media_value(existing).ok()?);
                            }
                            row.push(self.clone_media_value(choice).ok()?);
                            next_lists.push(row);
                        }
                    }
                    lists = next_lists;
                }
                Some(lists.into_iter().map(MediaValue::List).collect())
            }
            syn::ExprKind::Call { name, arguments } => {
                if name.text == words::SOME && arguments.len() == 1 {
                    let arg = arguments.first()?;
                    let vals = self.eval_syn_media_expr(scope, &arg.value, row_locals, prod_only, next_depth)?;
                    let mut out = Vec::with_capacity(vals.len());
                    for val in vals {
                        if !self.push_unique_media_value(&mut out, MediaValue::Some(Box::new(val))) {
                            return None;
                        }
                    }
                    return Some(out);
                }
                let cx = match scope {
                    SynMediaScope::Component(caller) => self.cx(Site::Component(caller)),
                    SynMediaScope::File(file) => self.cx(Site::File(file)),
                };
                if let super::expr::Found::Item(super::Item::Shape(shape_idx)) =
                    self.find(&cx, name.text.as_str(), super::expr::Space::Value)
                {
                    let decl = self.shapes.get(shape_idx)?;
                    if !self.meter.charge(arguments.len().saturating_add(decl.fields.len()).max(1)) {
                        return None;
                    }
                    let mut named_args: BTreeMap<&'a str, &'a syn::Expr> = BTreeMap::new();
                    for arg in arguments {
                        if let Some(arg_name) = arg_named(arg) {
                            named_args.entry(arg_name).or_insert(&arg.value);
                        }
                    }
                    let mut per_field: Vec<Vec<MediaValue>> = Vec::with_capacity(decl.fields.len());
                    for (field_idx, field) in decl.fields.iter().enumerate() {
                        if !self.meter.charge(1) {
                            return None;
                        }
                        let given = named_args.get(field.name.text.as_str()).copied();
                        let default_expr = decl.syntax.fields.get(field_idx).and_then(|f| f.default.as_ref());
                        let vals = match given {
                            Some(arg_expr) => self
                                .eval_syn_media_expr(scope, arg_expr, row_locals, prod_only, next_depth)?
                                .into_iter()
                                .map(|v| self.coerce_syn_media_value(&field.ty, v, 0))
                                .collect(),
                            None if default_expr.is_some() => {
                                if let Some(checked) = decl.defaults.get(field_idx).and_then(Option::as_deref)
                                    && let Ok(val) = self.eval_expr(&Env::default(), checked, decl.file)
                                {
                                    vec![val]
                                } else {
                                    let default_expr = default_expr?;
                                    let mut empty_locals = Vec::new();
                                    self.eval_syn_media_expr(SynMediaScope::File(decl.file), default_expr, &mut empty_locals, prod_only, next_depth)?
                                        .into_iter()
                                        .map(|v| self.coerce_syn_media_value(&field.ty, v, 0))
                                        .collect()
                                }
                            }
                            None if matches!(field.ty, Ty::Optional(_)) => vec![MediaValue::None],
                            None => return None,
                        };
                        if vals.is_empty() {
                            return None;
                        }
                        per_field.push(vals);
                    }
                    let mut records: Vec<Vec<MediaValue>> = vec![Vec::with_capacity(decl.fields.len())];
                    for choices in per_field {
                        if records.len().saturating_mul(choices.len()) > MAX_PROP_CANDIDATES {
                            return None;
                        }
                        let mut next_records = Vec::with_capacity(records.len().saturating_mul(choices.len()));
                        for prefix in &records {
                            for choice in &choices {
                                if !self.meter.charge(prefix.len().saturating_add(1)) {
                                    return None;
                                }
                                let mut row = Vec::with_capacity(prefix.len().saturating_add(1));
                                for existing in prefix {
                                    row.push(self.clone_media_value(existing).ok()?);
                                }
                                row.push(self.clone_media_value(choice).ok()?);
                                next_records.push(row);
                            }
                        }
                        records = next_records;
                    }
                    return Some(
                        records
                            .into_iter()
                            .map(|fields| MediaValue::Record { shape: crate::checked::ShapeId(shape_idx), fields })
                            .collect(),
                    );
                }
                None
            }
            syn::ExprKind::Not(inner) => {
                let vals = self.eval_syn_media_expr(scope, inner, row_locals, prod_only, next_depth)?;
                let mut out = Vec::with_capacity(vals.len());
                for val in vals {
                    let MediaValue::Bool(b) = val else { return None };
                    if !self.push_unique_media_value(&mut out, MediaValue::Bool(!b)) {
                        return None;
                    }
                }
                Some(out)
            }
            syn::ExprKind::Negative(inner) => {
                let vals = self.eval_syn_media_expr(scope, inner, row_locals, prod_only, next_depth)?;
                let mut out = Vec::with_capacity(vals.len());
                for val in vals {
                    let MediaValue::Number(n) = val else { return None };
                    if !self.push_unique_media_value(&mut out, MediaValue::Number(-n)) {
                        return None;
                    }
                }
                Some(out)
            }
            syn::ExprKind::Binary { operator, left, right } => {
                let lhs_vals = self.eval_syn_media_expr(scope, left, row_locals, prod_only, next_depth)?;
                let rhs_vals = self.eval_syn_media_expr(scope, right, row_locals, prod_only, next_depth)?;
                if lhs_vals.len().saturating_mul(rhs_vals.len()) > MAX_PROP_CANDIDATES {
                    return None;
                }
                let file = match scope {
                    SynMediaScope::Component(caller) => self.components.get(caller).map_or(0, |info| info.file),
                    SynMediaScope::File(file) => file,
                };
                let mut out = Vec::new();
                for lhs in &lhs_vals {
                    for rhs in &rhs_vals {
                        let (lhs_c, rhs_c) = self.coerce_syn_binary_operands(
                            *operator,
                            self.clone_media_value(lhs).ok()?,
                            self.clone_media_value(rhs).ok()?,
                            0,
                        );
                        let val = self.eval_binary(*operator, lhs_c, rhs_c, file, expr.span).ok()?;
                        if !self.push_unique_media_value(&mut out, val) {
                            return None;
                        }
                    }
                }
                (!out.is_empty()).then_some(out)
            }
            syn::ExprKind::If { condition, then, otherwise } => {
                let cond = self.eval_syn_media_expr(scope, condition, row_locals, prod_only, next_depth);
                if let Some([MediaValue::Bool(true)]) = cond.as_deref() {
                    return self.eval_syn_media_expr(scope, then, row_locals, prod_only, next_depth);
                }
                if let Some([MediaValue::Bool(false)]) = cond.as_deref() {
                    return self.eval_syn_media_expr(scope, otherwise, row_locals, prod_only, next_depth);
                }
                let mut vals = self.eval_syn_media_expr(scope, then, row_locals, prod_only, next_depth)?;
                let other = self.eval_syn_media_expr(scope, otherwise, row_locals, prod_only, next_depth)?;
                for val in other {
                    if !self.push_unique_media_value(&mut vals, val) {
                        return None;
                    }
                }
                Some(vals)
            }
            syn::ExprKind::Match { value, cases, .. } => {
                let subject = self.eval_syn_media_expr(scope, value, row_locals, prod_only, next_depth);
                let mut out = Vec::new();
                for case in cases {
                    if !self.meter.charge(1) {
                        return None;
                    }
                    let arm_vals = if let syn::Pattern::Some(name) = &case.pattern {
                        let subj_vals = subject.as_ref()?;
                        let mut inner_vals = Vec::new();
                        for v in subj_vals {
                            if !self.meter.charge(1) {
                                return None;
                            }
                            if let MediaValue::Some(inner) = v
                                && !self.push_unique_media_value(&mut inner_vals, self.clone_media_value(inner).ok()?)
                            {
                                return None;
                            }
                        }
                        if inner_vals.is_empty() {
                            // Unreachable arm when subject has no `some(...)` candidates.
                            continue;
                        }
                        row_locals.push((name.text.as_str(), inner_vals));
                        let evaluated = self.eval_syn_media_expr(scope, &case.value, row_locals, prod_only, next_depth);
                        row_locals.pop();
                        evaluated?
                    } else {
                        if let Some(subj_vals) = &subject
                            && matches!(case.pattern, syn::Pattern::None)
                        {
                            if !self.meter.charge(subj_vals.len()) {
                                return None;
                            }
                            if !subj_vals.iter().any(|v| matches!(v, MediaValue::None)) {
                                continue;
                            }
                        }
                        self.eval_syn_media_expr(scope, &case.value, row_locals, prod_only, next_depth)?
                    };
                    for val in arm_vals {
                        if !self.push_unique_media_value(&mut out, val) {
                            return None;
                        }
                    }
                }
                (!out.is_empty()).then_some(out)
            }
            _ => None,
        }
    }

    /// Evaluates `expr` in `component` across every combination of discovered
    /// finite-domain selectors, known media/finite props, child-component
    /// finite states/derives, and enclosing `for`-loop items. Returns `None` if
    /// any branch depends on a non-finite runtime value or cannot be evaluated.
    fn eval_media_candidates(&self, component: usize, expr: &Expr, file: usize) -> Option<Vec<MediaValue>> {
        self.eval_media_candidates_in(component, expr, file, false)
    }

    fn eval_media_candidates_in(&self, component: usize, expr: &Expr, file: usize, prod_only: bool) -> Option<Vec<MediaValue>> {
        self.eval_media_candidates_with(component, expr, file, prod_only, None, None)
    }

    fn eval_media_candidates_with(
        &self,
        component: usize,
        expr: &Expr,
        file: usize,
        prod_only: bool,
        action_lets: Option<&HashMap<usize, &Expr>>,
        action_runtime_locals: Option<&RuntimeLocalMap>,
    ) -> Option<Vec<MediaValue>> {
        #[derive(PartialEq, Eq)]
        enum CandidateAxis {
            Selector(MediaSelector),
            Prop(usize, usize),
            ComponentState { component: usize, index: usize, ty: MediaFiniteTy },
            ComponentDerive { component: usize, index: usize, ty: MediaFiniteTy },
            RowItem(usize),
        }

        let allow_finite_props = action_lets.is_none();
        let mut axes: Vec<CandidateAxis> = Vec::new();
        loop {
            if !self.meter.charge(1) {
                return None;
            }
            if axes.is_empty() {
                let env = Env {
                    component: Some(component),
                    action_lets,
                    action_runtime_locals,
                    allow_finite_props,
                    prod_only,
                    ..Env::default()
                };
                match self.eval_expr(&env, expr, file) {
                    Ok(val) => return Some(vec![val]),
                    Err(EvalError::FiniteSelector { selector }) => {
                        axes.push(CandidateAxis::Selector(selector));
                        continue;
                    }
                    Err(EvalError::FiniteProp { component: c, index: i }) => {
                        axes.push(CandidateAxis::Prop(c, i));
                        continue;
                    }
                    Err(EvalError::FiniteComponentState { component: c, index: i, ty }) => {
                        axes.push(CandidateAxis::ComponentState { component: c, index: i, ty });
                        continue;
                    }
                    Err(EvalError::FiniteComponentDerive { component: c, index: i, ty }) => {
                        axes.push(CandidateAxis::ComponentDerive { component: c, index: i, ty });
                        continue;
                    }
                    Err(EvalError::FiniteRowItem { param }) => {
                        axes.push(CandidateAxis::RowItem(param));
                        continue;
                    }
                    Err(_) => return None,
                }
            }

            let mut domains: Vec<Vec<MediaValue>> = Vec::with_capacity(axes.len());
            for axis in &axes {
                if !self.meter.charge(1) {
                    return None;
                }
                let values = match axis {
                    CandidateAxis::Selector(selector) => self
                        .finite_domain(selector.finite_ty())
                        .ok()?
                        .into_iter()
                        .map(|(_, val)| val)
                        .collect(),
                    CandidateAxis::Prop(c, i) => {
                        let props_map = if prod_only { &self.prod_media_props } else { &self.media_props };
                        match props_map.get(&(*c, *i)) {
                            Some(MediaPropValues::Known(vals)) => {
                                let mut copied = Vec::with_capacity(vals.len());
                                for val in vals {
                                    copied.push(self.clone_media_value(val).ok()?);
                                }
                                copied
                            }
                            Some(MediaPropValues::Dynamic) => {
                                let prop_ty = self.components.get(*c)?.props.get(*i)?.ty.clone();
                                let finite = self.finite_ty(&prop_ty)?;
                                self.finite_domain(finite)
                                    .ok()?
                                    .into_iter()
                                    .map(|(_, val)| val)
                                    .collect()
                            }
                            None if prod_only || !self.media_reachable_components.contains(c) => return None,
                            None => {
                                let prop_ty = self.components.get(*c)?.props.get(*i)?.ty.clone();
                                let finite = self.finite_ty(&prop_ty)?;
                                self.finite_domain(finite)
                                    .ok()?
                                    .into_iter()
                                    .map(|(_, val)| val)
                                    .collect()
                            }
                        }
                    }
                    CandidateAxis::ComponentState { ty, .. } | CandidateAxis::ComponentDerive { ty, .. } => {
                        self.finite_domain(*ty).ok()?.into_iter().map(|(_, val)| val).collect()
                    }
                    CandidateAxis::RowItem(param) => {
                        let vals = self.view_row_media.get(*param / 2)?.as_ref()?;
                        let mut copied = Vec::with_capacity(vals.len());
                        for val in vals {
                            copied.push(self.clone_media_value(val).ok()?);
                        }
                        copied
                    }
                };
                if values.is_empty() {
                    return None;
                }
                domains.push(values);
            }

            let mut indices = vec![0usize; domains.len()];
            let mut results: Vec<MediaValue> = Vec::new();
            let mut added: Option<CandidateAxis> = None;

            loop {
                if !self.meter.charge(axes.len().max(1)) {
                    return None;
                }
                let mut env = Env {
                    component: Some(component),
                    action_lets,
                    action_runtime_locals,
                    allow_finite_props,
                    prod_only,
                    ..Env::default()
                };
                for ((axis, domain), &idx) in axes.iter().zip(domains.iter()).zip(indices.iter()) {
                    let val = self.clone_media_value(domain.get(idx)?).ok()?;
                    match axis {
                        CandidateAxis::Selector(selector) => {
                            env.selector_values.insert(*selector, val);
                        }
                        CandidateAxis::Prop(c, i) => {
                            env.prop_values.insert((*c, *i), val);
                        }
                        CandidateAxis::ComponentState { component: c, index: i, .. } => {
                            env.component_state_values.insert((*c, *i), val);
                        }
                        CandidateAxis::ComponentDerive { component: c, index: i, .. } => {
                            env.component_derive_values.insert((*c, *i), val);
                        }
                        CandidateAxis::RowItem(param) => {
                            env.row_item_values.insert(*param, val);
                        }
                    }
                }
                match self.eval_expr(&env, expr, file) {
                    Ok(val) => results.push(val),
                    Err(EvalError::UnreachableBranch) => {}
                    Err(EvalError::FiniteSelector { selector }) => {
                        let next = CandidateAxis::Selector(selector);
                        if axes.contains(&next) {
                            return None;
                        }
                        added = Some(next);
                        break;
                    }
                    Err(EvalError::FiniteProp { component: c, index: i }) => {
                        let next = CandidateAxis::Prop(c, i);
                        if axes.contains(&next) {
                            return None;
                        }
                        added = Some(next);
                        break;
                    }
                    Err(EvalError::FiniteComponentState { component: c, index: i, ty }) => {
                        let next = CandidateAxis::ComponentState { component: c, index: i, ty };
                        if axes.contains(&next) {
                            return None;
                        }
                        added = Some(next);
                        break;
                    }
                    Err(EvalError::FiniteComponentDerive { component: c, index: i, ty }) => {
                        let next = CandidateAxis::ComponentDerive { component: c, index: i, ty };
                        if axes.contains(&next) {
                            return None;
                        }
                        added = Some(next);
                        break;
                    }
                    Err(EvalError::FiniteRowItem { param }) => {
                        let next = CandidateAxis::RowItem(param);
                        if axes.contains(&next) {
                            return None;
                        }
                        added = Some(next);
                        break;
                    }
                    Err(_) => return None,
                }

                let mut advanced = false;
                for pos in (0..indices.len()).rev() {
                    if !self.meter.charge(1) {
                        return None;
                    }
                    let limit = domains.get(pos).map_or(0, Vec::len);
                    if let Some(slot) = indices.get_mut(pos) {
                        let next = slot.saturating_add(1);
                        if next < limit {
                            *slot = next;
                            advanced = true;
                            break;
                        }
                        *slot = 0;
                    }
                }
                if !advanced {
                    break;
                }
            }

            if let Some(next_axis) = added {
                axes.push(next_axis);
                continue;
            }
            return (!results.is_empty()).then_some(results);
        }
    }

    /// Evaluates a checked `for` list expression into its deduplicated set of
    /// publish-time item candidates, or `None` if the list is dynamic or
    /// exceeds [`MAX_PROP_CANDIDATES`].
    pub(in crate::check) fn eval_media_list_items(
        &self,
        component: usize,
        list_expr: &Expr,
        file: usize,
    ) -> Option<Vec<MediaValue>> {
        let lists = self.eval_media_candidates(component, list_expr, file)?;
        let mut out = Vec::new();
        for lv in lists {
            if !self.meter.charge(1) {
                return None;
            }
            let MediaValue::List(items) = lv else {
                return None;
            };
            for item in items {
                if !self.push_unique_media_value(&mut out, item) {
                    return None;
                }
            }
        }
        (!out.is_empty()).then_some(out)
    }

    /// Resolves a checked `image <expr>` expression in `component` to every
    /// distinct discovered [`MediaStep`] or folder picture asset it can
    /// evaluate to at run time. Returns `None` if any branch evaluates to
    /// something other than a publish-time media picture address or a folder
    /// picture asset (so runtime `image <string>` handles it via Gap G3).
    fn resolve_picture_candidates(
        &self,
        file: usize,
        candidates: Vec<MediaValue>,
        allow_empty: bool,
    ) -> Option<Vec<ResolvedPictureCandidate>> {
        let mut resolved: Vec<ResolvedPictureCandidate> = Vec::new();
        let mut seen_addresses: HashSet<String> = HashSet::new();
        for val in candidates {
            if !self.meter.charge(1) {
                return None;
            }
            match val {
                MediaValue::Text { value, media_step: Some(step_idx) } => {
                    let step = self.media_steps.get(step_idx)?;
                    match step.kind {
                        MediaKind::Picture => {
                            if seen_addresses.insert(step.address.clone()) {
                                resolved.push(ResolvedPictureCandidate::MediaStep(step_idx));
                            }
                        }
                        MediaKind::Video => {
                            if step.poster.as_deref() == Some(value.as_str()) {
                                if seen_addresses.insert(value) {
                                    resolved.push(ResolvedPictureCandidate::VideoPosterStep(step_idx));
                                }
                            } else {
                                return None;
                            }
                        }
                        MediaKind::Model3d | MediaKind::Audio => return None,
                    }
                }
                MediaValue::Text { value, media_step: None } => {
                    if allow_empty && value.is_empty() {
                        continue;
                    }
                    if !self.meter.charge(value.len().max(1)) {
                        return None;
                    }
                    let (idx, canonical) = self.folder_picture_in(file, value.as_str())?;
                    let asset = self.assets.get(idx)?;
                    let crate::AssetKind::Picture { width, height } = asset.kind else {
                        return None;
                    };
                    if seen_addresses.insert(canonical.clone()) {
                        resolved.push(ResolvedPictureCandidate::FolderAsset {
                            path: canonical,
                            width,
                            height,
                            bytes: asset.bytes,
                        });
                    }
                }
                _ => return None,
            }
        }
        (!resolved.is_empty()).then_some(resolved)
    }

    pub(in crate::check) fn resolve_media_images(
        &self,
        component: usize,
        expr: &Expr,
    ) -> Option<Vec<ResolvedPictureCandidate>> {
        if self.media_steps.is_empty() && self.folder_pictures.is_empty() {
            return None;
        }
        let file = self.components.get(component).map_or(0, |info| info.file);
        let candidates = self.eval_media_candidates(component, expr, file)?;
        self.resolve_picture_candidates(file, candidates, false)
    }

    /// Resolves a declarative shader texture binding to publish-time media
    /// pictures (or folder pictures), also allowing preview-only `""` empty
    /// placeholder arguments on components whose production callers supply
    /// valid publish-time media pictures.
    ///
    /// Returns `(candidates_with_in_prod, dynamic_needed)` where each candidate
    /// carries `in_prod: bool` so production assets are checked against
    /// production `MAX_ASSETS_BYTES` while preview-only folder assets remain
    /// registered in `scene.assets` for editor previews without charging
    /// production budgets.
    pub(in crate::check) fn resolve_shader_media_images(
        &self,
        component: usize,
        expr: &Expr,
    ) -> Option<(Vec<(ResolvedPictureCandidate, bool)>, bool)> {
        if self.media_steps.is_empty() && self.folder_pictures.is_empty() {
            return None;
        }
        let file = self.components.get(component).map_or(0, |info| info.file);
        let all = self.eval_media_candidates_in(component, expr, file, false)?;
        let has_empty = self.meter.each(&all).any(|val| {
            matches!(val, MediaValue::Text { value, media_step: None } if value.is_empty())
        });
        if self.meter.out() {
            return None;
        }
        let in_prod_component = self.media_prod_reachable_components.contains(&component);
        let has_previews = !self.preview_files.is_empty();
        if has_empty && (!has_previews || !in_prod_component) {
            return None;
        }
        let all_resolved = self.resolve_picture_candidates(file, all, has_empty)?;
        if has_previews && in_prod_component {
            let prod = self.eval_media_candidates_in(component, expr, file, true)?;
            let prod_resolved = self.resolve_picture_candidates(file, prod, false)?;
            let prod_keys: HashSet<(&'static str, usize, Option<&str>)> = self
                .meter
                .each(&prod_resolved)
                .map(|c| match c {
                    ResolvedPictureCandidate::MediaStep(idx) => ("m", *idx, None),
                    ResolvedPictureCandidate::VideoPosterStep(idx) => ("p", *idx, None),
                    ResolvedPictureCandidate::FolderAsset { path, .. } => ("f", 0, Some(path.as_str())),
                })
                .collect();
            if self.meter.out() {
                return None;
            }
            let mut annotated = Vec::with_capacity(all_resolved.len());
            for candidate in all_resolved {
                if !self.meter.charge(1) {
                    return None;
                }
                let key = match &candidate {
                    ResolvedPictureCandidate::MediaStep(idx) => ("m", *idx, None),
                    ResolvedPictureCandidate::VideoPosterStep(idx) => ("p", *idx, None),
                    ResolvedPictureCandidate::FolderAsset { path, .. } => ("f", 0, Some(path.as_str())),
                };
                let is_prod = prod_keys.contains(&key);
                annotated.push((candidate, is_prod));
            }
            return Some((annotated, has_empty));
        }
        let annotated: Vec<_> = self
            .meter
            .each(all_resolved)
            .map(|candidate| (candidate, in_prod_component))
            .collect();
        (!self.meter.out()).then_some((annotated, false))
    }

    fn resolve_video_candidates(
        &self,
        file: usize,
        candidates: Vec<MediaValue>,
        allow_empty: bool,
    ) -> Option<Vec<ResolvedVideoCandidate>> {
        let mut resolved: Vec<ResolvedVideoCandidate> = Vec::new();
        let mut seen_addresses: HashSet<String> = HashSet::new();
        for val in candidates {
            if !self.meter.charge(1) {
                return None;
            }
            match val {
                MediaValue::Text { value, media_step: Some(step_idx) } => {
                    let step = self.media_steps.get(step_idx)?;
                    if step.kind == MediaKind::Video && step.address == value {
                        if seen_addresses.insert(step.address.clone()) {
                            resolved.push(ResolvedVideoCandidate::MediaStep(step_idx));
                        }
                    } else {
                        return None;
                    }
                }
                MediaValue::Text { value, media_step: None } => {
                    if allow_empty && value.is_empty() {
                        continue;
                    }
                    if !self.meter.charge(value.len().max(1)) {
                        return None;
                    }
                    let (idx, canonical) = self.folder_video_in(file, value.as_str())?;
                    let asset = self.assets.get(idx)?;
                    let crate::AssetKind::Video { width, height } = asset.kind else {
                        return None;
                    };
                    if seen_addresses.insert(canonical.clone()) {
                        resolved.push(ResolvedVideoCandidate::FolderAsset {
                            path: canonical,
                            width,
                            height,
                            bytes: asset.bytes,
                        });
                    }
                }
                _ => return None,
            }
        }
        (!resolved.is_empty()).then_some(resolved)
    }

    /// Resolves a checked `video <expr>` expression in `component` to every
    /// distinct discovered publish-time [`MediaStep`] (`MediaKind::Video`) or
    /// folder video asset it can evaluate to at run time. Returns `None` if any
    /// branch evaluates to a dynamic/runtime string (handled by runtime
    /// `ValueKind::VideoAsset`).
    pub(in crate::check) fn resolve_media_videos(
        &self,
        component: usize,
        expr: &Expr,
    ) -> Option<Vec<ResolvedVideoCandidate>> {
        if self.media_steps.is_empty() && self.folder_videos.is_empty() {
            return None;
        }
        let file = self.components.get(component).map_or(0, |info| info.file);
        let candidates = self.eval_media_candidates(component, expr, file)?;
        self.resolve_video_candidates(file, candidates, false)
    }

    /// Resolves a declarative shader texture binding to publish-time media
    /// videos (or folder videos), also allowing preview-only `""` empty
    /// placeholder arguments on components whose production callers supply
    /// valid publish-time media videos.
    ///
    /// Returns `(candidates_with_in_prod, dynamic_needed)` where each candidate
    /// carries `in_prod: bool` so production assets are checked against
    /// production `MAX_ASSETS_BYTES` while preview-only folder assets remain
    /// registered in `scene.assets` for editor previews without charging
    /// production budgets.
    pub(in crate::check) fn resolve_shader_media_videos(
        &self,
        component: usize,
        expr: &Expr,
    ) -> Option<(Vec<(ResolvedVideoCandidate, bool)>, bool)> {
        if self.media_steps.is_empty() && self.folder_videos.is_empty() {
            return None;
        }
        let file = self.components.get(component).map_or(0, |info| info.file);
        let all = self.eval_media_candidates_in(component, expr, file, false)?;
        let has_empty = self.meter.each(&all).any(|val| {
            matches!(val, MediaValue::Text { value, media_step: None } if value.is_empty())
        });
        if self.meter.out() {
            return None;
        }
        let in_prod_component = self.media_prod_reachable_components.contains(&component);
        let has_previews = !self.preview_files.is_empty();
        if has_empty && (!has_previews || !in_prod_component) {
            return None;
        }
        let all_resolved = self.resolve_video_candidates(file, all, has_empty)?;
        if has_previews && in_prod_component {
            let prod = self.eval_media_candidates_in(component, expr, file, true)?;
            let prod_resolved = self.resolve_video_candidates(file, prod, false)?;
            let prod_keys: HashSet<(&'static str, usize, Option<&str>)> = self
                .meter
                .each(&prod_resolved)
                .map(|c| match c {
                    ResolvedVideoCandidate::MediaStep(idx) => ("m", *idx, None),
                    ResolvedVideoCandidate::FolderAsset { path, .. } => ("f", 0, Some(path.as_str())),
                })
                .collect();
            if self.meter.out() {
                return None;
            }
            let mut annotated = Vec::with_capacity(all_resolved.len());
            for candidate in all_resolved {
                if !self.meter.charge(1) {
                    return None;
                }
                let key = match &candidate {
                    ResolvedVideoCandidate::MediaStep(idx) => ("m", *idx, None),
                    ResolvedVideoCandidate::FolderAsset { path, .. } => ("f", 0, Some(path.as_str())),
                };
                let is_prod = prod_keys.contains(&key);
                annotated.push((candidate, is_prod));
            }
            return Some((annotated, has_empty));
        }
        let annotated: Vec<_> = self
            .meter
            .each(all_resolved)
            .map(|candidate| (candidate, in_prod_component))
            .collect();
        (!self.meter.out()).then_some((annotated, false))
    }


    /// Resolves a checked `model3d <expr>` or `scene3d` `Input<Model3d>`
    /// expression in `component` to every distinct discovered publish-time
    /// [`MediaStep`] (`MediaKind::Model3d`) or folder `.glb` asset it can
    /// evaluate to at compile time.
    pub(in crate::check) fn resolve_media_model3d(
        &self,
        component: usize,
        expr: &Expr,
    ) -> Option<Vec<ResolvedModel3dCandidate>> {
        if self.media_steps.is_empty() && self.folder_model3ds.is_empty() {
            return None;
        }
        let file = self.components.get(component).map_or(0, |info| info.file);
        let candidates = self.eval_media_candidates(component, expr, file)?;
        let mut resolved: Vec<ResolvedModel3dCandidate> = Vec::new();
        let mut seen_addresses: HashSet<String> = HashSet::new();
        for val in candidates {
            if !self.meter.charge(1) {
                return None;
            }
            match val {
                MediaValue::Text { value, media_step: Some(step_idx) } => {
                    let step = self.media_steps.get(step_idx)?;
                    if step.kind == MediaKind::Model3d && step.address == value {
                        if seen_addresses.insert(step.address.clone()) {
                            resolved.push(ResolvedModel3dCandidate::MediaStep(step_idx));
                        }
                    } else {
                        return None;
                    }
                }
                MediaValue::Text { value, media_step: None } => {
                    if !self.meter.charge(value.len().max(1)) {
                        return None;
                    }
                    let &idx = self.folder_model3ds.get(value.as_str())?;
                    let asset = self.assets.get(idx)?;
                    if asset.kind != crate::AssetKind::Model3d {
                        return None;
                    }
                    if seen_addresses.insert(value.clone()) {
                        resolved.push(ResolvedModel3dCandidate::FolderAsset {
                            path: value,
                            bytes: asset.bytes,
                        });
                    }
                }
                _ => return None,
            }
        }
        (!resolved.is_empty()).then_some(resolved)
    }

    /// Resolves a checked audio expression in `component` (`scene3d` `Input<Audio>`
    /// or `nux/audio` `play_audio`) to every distinct discovered publish-time
    /// [`MediaStep`] (`MediaKind::Audio`) or folder audio asset it can evaluate
    /// to at compile time.
    pub(in crate::check) fn resolve_media_audios(
        &self,
        component: usize,
        expr: &Expr,
    ) -> Option<Vec<ResolvedAudioCandidate>> {
        if self.media_steps.is_empty() && self.folder_audios.is_empty() {
            return None;
        }
        let file = self.components.get(component).map_or(0, |info| info.file);
        let candidates = self.eval_media_candidates(component, expr, file)?;
        self.resolve_audio_candidates(candidates)
    }

    /// Returns the first compile-time audio address (`MediaKind::Audio` step
    /// address or folder `AssetKind::Audio` path) produced by `expr` or any
    /// statically reachable branch of a mixed runtime expression. Used by visual
    /// sinks (`image`, `video`, `poster`, `model3d`, shader textures) to refuse
    /// known audio addresses as `asset.kind` instead of falling through to
    /// runtime string bindings.
    pub(in crate::check) fn audio_candidate_in_expr(
        &self,
        component: usize,
        expr: &Expr,
    ) -> Option<String> {
        if self.media_steps.is_empty() && self.folder_audios.is_empty() {
            return None;
        }
        let mut work: Vec<(usize, &Expr)> = vec![(component, expr)];
        let mut visited: HashSet<(usize, usize)> = HashSet::new();
        while let Some((cur_comp, cur_expr)) = work.pop() {
            if !self.meter.charge(1) || !visited.insert((cur_comp, cur_expr as *const Expr as usize)) {
                continue;
            }
            let file = self.components.get(cur_comp).map_or(0, |info| info.file);
            if let Some(candidates) = self.eval_media_candidates(cur_comp, cur_expr, file) {
                for val in candidates {
                    if !self.meter.charge(1) {
                        return None;
                    }
                    if let Some(path) = self.media_value_audio_address(&val) {
                        return Some(path);
                    }
                }
                continue;
            }
            match &cur_expr.kind {
                ExprKind::If { condition, then, otherwise } => {
                    if !matches!(condition.kind, ExprKind::Boolean(false)) {
                        work.push((cur_comp, then));
                    }
                    if !matches!(condition.kind, ExprKind::Boolean(true)) {
                        work.push((cur_comp, otherwise));
                    }
                }
                ExprKind::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        work.push((cur_comp, &case.value));
                    }
                }
                ExprKind::Binary { operator: Operator::Otherwise, left, right } => {
                    work.push((cur_comp, left));
                    work.push((cur_comp, right));
                }
                ExprKind::As(of) | ExprKind::Unwrap(of) => work.push((cur_comp, of)),
                ExprKind::Read(Read::Derive(idx)) => {
                    if let Some(Some(body)) = self.components.get(cur_comp).and_then(|i| i.derive_values.get(*idx)) {
                        work.push((cur_comp, body));
                    }
                }
                ExprKind::Read(Read::State(idx)) => {
                    if let Some(Some(start)) = self.components.get(cur_comp).and_then(|i| i.state_values.get(*idx)) {
                        work.push((cur_comp, start));
                    }
                }
                ExprKind::Read(Read::Fact(id)) => {
                    if let Some(Some(val)) = self.facts.get(id.0).map(|i| &i.value) {
                        work.push((self.root, val));
                    }
                }
                ExprKind::Read(Read::Prop(idx)) => {
                    if let Some(MediaPropValues::Known(vals)) = self.media_props.get(&(cur_comp, *idx)) {
                        for val in self.meter.each(vals) {
                            if let Some(path) = self.media_value_audio_address(val) {
                                return Some(path);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn media_value_audio_address(&self, val: &MediaValue) -> Option<String> {
        match val {
            MediaValue::Text { value, media_step: Some(step_idx) }
                if self
                    .media_steps
                    .get(*step_idx)
                    .is_some_and(|step| step.kind == MediaKind::Audio && step.address == *value) =>
            {
                Some(value.clone())
            }
            MediaValue::Text { value, media_step: None } => {
                if !self.meter.charge(value.len().max(1)) {
                    return None;
                }
                self.folder_audios.contains_key(value.as_str()).then(|| value.clone())
            }
            _ => None,
        }
    }

    fn classify_audio_values(
        &self,
        raw_values: Vec<MediaValue>,
        unwrap_option: bool,
    ) -> Result<Vec<ResolvedAudioCandidate>, AudioValueError> {
        let mut resolved: Vec<ResolvedAudioCandidate> = Vec::new();
        let mut seen_steps: HashSet<usize> = HashSet::new();
        let mut seen_paths: HashSet<String> = HashSet::new();
        for raw in raw_values {
            if !self.meter.charge(1) {
                return Err(AudioValueError::Unresolvable);
            }
            let val = match raw {
                MediaValue::None if unwrap_option => continue,
                MediaValue::Some(inner) if unwrap_option => *inner,
                other => other,
            };
            match val {
                MediaValue::Text { value, media_step: Some(step_idx) } => {
                    let Some(step) = self.media_steps.get(step_idx) else {
                        return Err(AudioValueError::Unresolvable);
                    };
                    if step.kind == MediaKind::Audio && step.address == value {
                        if seen_steps.insert(step_idx) {
                            resolved.push(ResolvedAudioCandidate::MediaStep(step_idx));
                        }
                    } else {
                        return Err(AudioValueError::WrongMediaKind(step.kind));
                    }
                }
                MediaValue::Text { value, media_step: None } => {
                    if !self.meter.charge(value.len().max(1)) {
                        return Err(AudioValueError::Unresolvable);
                    }
                    if let Some(&idx) = self.folder_audios.get(value.as_str())
                        && let Some(asset) = self.assets.get(idx)
                        && asset.kind == crate::AssetKind::Audio
                    {
                        if seen_paths.insert(value.clone()) {
                            resolved.push(ResolvedAudioCandidate::FolderAsset { path: value, bytes: asset.bytes });
                        }
                    } else {
                        return Err(AudioValueError::InvalidFolderPath(value));
                    }
                }
                _ => return Err(AudioValueError::Unresolvable),
            }
        }
        Ok(resolved)
    }

    fn resolve_audio_candidates(&self, candidates: Vec<MediaValue>) -> Option<Vec<ResolvedAudioCandidate>> {
        self.classify_audio_values(candidates, false).ok().filter(|v| !v.is_empty())
    }

    /// Computes which root actions are reachable in production (from hearings,
    /// tasks, router fills/`presentationend`, root animator `entered` actions,
    /// root view presses/events/fills, and transitive `ActionWork.edges`).
    fn reachable_root_actions(&self) -> Vec<bool> {
        let Some(root) = self.components.get(self.root) else {
            return Vec::new();
        };
        let mut reachable = vec![false; root.actions.len()];
        let mut work: Vec<usize> = Vec::new();
        let mut mark = |idx: usize| {
            if let Some(slot) = reachable.get_mut(idx)
                && !*slot
            {
                *slot = true;
                work.push(idx);
            }
        };
        for (hearing, _, _) in self.meter.each(&root.hearings) {
            mark(hearing.action);
        }
        for task in self.meter.each(&root.tasks) {
            mark(task.action);
        }
        if let Some(router) = &root.router {
            for route in self.meter.each(&router.routes) {
                for fill in self.meter.each(&route.fills) {
                    if let crate::checked::Fill::Action { action, .. } = fill {
                        mark(*action);
                    }
                }
                if let Some(action) = route.presentationend {
                    mark(action);
                }
            }
        }
        if let Some(anim) = &root.animator {
            for layer in self.meter.each(&anim.layers) {
                for state in self.meter.each(&layer.states) {
                    if let Some(crate::checked::Press::Action { action, .. }) = &state.entered {
                        mark(*action);
                    }
                }
            }
        }
        let mut nodes: Vec<&crate::checked::ViewNode> = self.meter.each(root.view.iter()).collect();
        while let Some(node) = nodes.pop() {
            if !self.meter.charge(1) {
                return reachable;
            }
            match node {
                crate::checked::ViewNode::Element(el) => {
                    let presses = [
                        el.press.as_ref(), el.swiperight.as_ref(), el.swipeleft.as_ref(),
                        el.swipeup.as_ref(), el.swipedown.as_ref(), el.animationend.as_ref(),
                        el.animationcue.as_ref(), el.transitionend.as_ref(),
                        el.blur.as_ref(),
                        el.overlay.as_ref().and_then(|o| o.dismiss.as_ref()),
                        el.input.as_ref().and_then(|i| i.change.as_ref()),
                        el.input.as_ref().and_then(|i| i.submit.as_ref()),
                        el.toggle.as_ref().and_then(|t| t.change.as_ref()),
                        el.slider.as_ref().and_then(|s| s.change.as_ref()),
                        el.select.as_ref().and_then(|s| s.change.as_ref()),
                        el.scroll.as_ref().and_then(|s| s.change.as_ref()),
                        el.video.as_ref().and_then(|v| v.ended.as_ref()),
                        el.video.as_ref().and_then(|v| v.pause.as_ref()),
                        el.video.as_ref().and_then(|v| v.playing.as_ref()),
                        el.video.as_ref().and_then(|v| v.timeupdate.as_ref()),
                        el.video.as_ref().and_then(|v| v.durationchange.as_ref()),
                    ];
                    for press in presses.into_iter().flatten() {
                        if let crate::checked::Press::Action { action, .. } = press {
                            mark(*action);
                        }
                    }
                    for press in el.canvas.iter().flat_map(|c| c.events.iter()).filter_map(|e| e.action.as_ref())
                        .chain(el.scene3d.iter().flat_map(|s| s.events.iter()).filter_map(|e| e.action.as_ref()))
                        .chain(el.app.iter().flat_map(|a| a.events.iter()).map(|e| &e.press))
                    {
                        if !self.meter.charge(1) {
                            return reachable;
                        }
                        if let crate::checked::Press::Action { action, .. } = press {
                            mark(*action);
                        }
                    }
                    nodes.extend(self.meter.each(&el.children));
                }
                crate::checked::ViewNode::Use(used) => {
                    for fill in self.meter.each(&used.fills) {
                        if let crate::checked::Fill::Action { action, .. } = fill {
                            mark(*action);
                        }
                    }
                    nodes.extend(self.meter.each(&used.children));
                    for slot_fill in self.meter.each(&used.named_slots) {
                        nodes.extend(self.meter.each(&slot_fill.nodes));
                    }
                }
                crate::checked::ViewNode::For(row) if row.inline => nodes.extend(self.meter.each(&row.body)),
                crate::checked::ViewNode::For(row) => {
                    for fill in self.meter.each(&row.row.fills) {
                        if let crate::checked::Fill::Action { action, .. } = fill {
                            mark(*action);
                        }
                    }
                    nodes.extend(self.meter.each(&row.row.children));
                    for slot_fill in self.meter.each(&row.row.named_slots) {
                        nodes.extend(self.meter.each(&slot_fill.nodes));
                    }
                }
                crate::checked::ViewNode::If { condition, then, otherwise, .. } => {
                    if !matches!(condition.kind, ExprKind::Boolean(true))
                        && let Some(other) = otherwise
                    {
                        nodes.push(other);
                    }
                    if !matches!(condition.kind, ExprKind::Boolean(false)) {
                        nodes.push(then);
                    }
                }
                crate::checked::ViewNode::Match { cases, .. } => {
                    nodes.extend(self.meter.each(cases).map(|c| c.shows.as_ref()));
                }
                crate::checked::ViewNode::Children { fallback, .. } => {
                    nodes.extend(self.meter.each(fallback));
                }
            }
        }
        drop(mark);
        while let Some(idx) = work.pop() {
            if !self.meter.charge(1) {
                return reachable;
            }
            if let Some(action) = root.actions.get(idx) {
                for edge in self.meter.each(&action.edges) {
                    if let Some(slot) = reachable.get_mut(edge.to)
                        && !*slot
                    {
                        *slot = true;
                        work.push(edge.to);
                    }
                }
            }
        }
        reachable
    }

    /// Validates all declarative `nux/audio` (`play_audio` / `stop_audio`) sends
    /// in root actions against folder `AssetKind::Audio` files and publish-time
    /// `MediaKind::Audio` steps, recording audio assets played by reachable root
    /// actions into `self.action_audio_assets` and marking those `MediaStep`s as used.
    pub(super) fn check_audio_sends(&mut self) {
        let has_audio_send = self
            .meter
            .each(0..self.sends.len())
            .any(|idx| self.is_shipped(idx, PLAY_AUDIO) || self.is_shipped(idx, STOP_AUDIO));
        if !has_audio_send || self.meter.out() {
            return;
        }

        enum AudioSendFinding {
            Literal { span: Span, send_name: &'static str, path: String, bundle: bool },
            Candidates { span: Span, candidates: Vec<ResolvedAudioCandidate>, bundle: bool },
            WrongMediaKind { span: Span, send_name: &'static str, kind: MediaKind },
            InvalidFolderPath { span: Span, send_name: &'static str, path: String },
            Unresolvable { span: Span, send_name: &'static str, is_template: bool },
        }

        let root = self.root;
        let root_file = self.components.get(root).map_or(0, |info| info.file);
        let reachable_actions = self.reachable_root_actions();
        let mut findings: Vec<AudioSendFinding> = Vec::new();

        {
            let Some(root_info) = self.components.get(root) else {
                return;
            };
            let classify_expr = |expr: &Expr,
                                 send_name: &'static str,
                                 bundle: bool,
                                 allow_dynamic_option: bool,
                                 runtime_locals: &HashMap<usize, (String, Option<Ty>, Span, usize)>,
                                 action_lets: &HashMap<usize, &Expr>|
             -> Option<AudioSendFinding> {
                if expr.ty == Ty::Refused {
                    return None;
                }
                if let ExprKind::Text(path) = &expr.kind {
                    return Some(AudioSendFinding::Literal { span: expr.span, send_name, path: path.clone(), bundle });
                }
                let Some(raw_values) = self.eval_media_candidates_with(
                    root, expr, root_file, true, Some(action_lets), Some(runtime_locals),
                ) else {
                    return (!allow_dynamic_option).then_some(AudioSendFinding::Unresolvable {
                        span: expr.span,
                        send_name,
                        is_template: matches!(expr.kind, ExprKind::Template(_)),
                    });
                };
                match self.classify_audio_values(raw_values, allow_dynamic_option) {
                    Ok(candidates) if !candidates.is_empty() => {
                        Some(AudioSendFinding::Candidates { span: expr.span, candidates, bundle })
                    }
                    Ok(_) => (!allow_dynamic_option).then_some(AudioSendFinding::Unresolvable {
                        span: expr.span, send_name, is_template: false,
                    }),
                    Err(AudioValueError::WrongMediaKind(kind)) => {
                        Some(AudioSendFinding::WrongMediaKind { span: expr.span, send_name, kind })
                    }
                    Err(AudioValueError::InvalidFolderPath(path)) => {
                        Some(AudioSendFinding::InvalidFolderPath { span: expr.span, send_name, path })
                    }
                    Err(AudioValueError::Unresolvable) => {
                        Some(AudioSendFinding::Unresolvable { span: expr.span, send_name, is_template: false })
                    }
                }
            };

            enum WalkItem<'s> {
                Step(&'s Step),
                Block(&'s [Step]),
                PopScope(usize),
            }

            for (action_idx, action) in root_info.actions.iter().enumerate() {
                if !self.meter.charge(1) {
                    return;
                }
                let mut runtime_locals: HashMap<usize, (String, Option<Ty>, Span, usize)> = HashMap::new();
                if let Some(receives) = root_info.receives.get(action_idx) {
                    for (p_idx, field) in receives.iter().enumerate() {
                        if !self.meter.charge(1) {
                            return;
                        }
                        runtime_locals.insert(
                            p_idx,
                            (field.name.text.clone(), Some(field.ty.clone()), field.name.span, root_file),
                        );
                    }
                }

                let mut action_lets: HashMap<usize, &Expr> = HashMap::new();
                let mut undo: Vec<(usize, Option<&Expr>)> = Vec::new();
                let mut work: Vec<WalkItem<'_>> = vec![WalkItem::Block(action.steps.as_slice())];
                while let Some(item) = work.pop() {
                    if !self.meter.charge(1) {
                        return;
                    }
                    let step = match item {
                        WalkItem::PopScope(mark) => {
                            while undo.len() > mark {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                if let Some((local, prev)) = undo.pop() {
                                    match prev {
                                        Some(old) => { action_lets.insert(local, old); }
                                        None => { action_lets.remove(&local); }
                                    }
                                }
                            }
                            continue;
                        }
                        WalkItem::Block(steps) => {
                            work.push(WalkItem::PopScope(undo.len()));
                            for s in self.meter.each(steps.iter().rev()) {
                                work.push(WalkItem::Step(s));
                            }
                            continue;
                        }
                        WalkItem::Step(step) => step,
                    };
                    match step {
                        Step::Let { local, value, .. } => {
                            let prev = action_lets.insert(*local, value);
                            undo.push((*local, prev));
                        }
                        Step::If { condition, then, otherwise, .. } => {
                            if !matches!(condition.kind, ExprKind::Boolean(true))
                                && let Some(other) = otherwise
                            {
                                work.push(WalkItem::Block(other.as_slice()));
                            }
                            if !matches!(condition.kind, ExprKind::Boolean(false)) {
                                work.push(WalkItem::Block(then.as_slice()));
                            }
                        }
                        Step::Match { cases, .. } => {
                            for case in self.meter.each(cases.iter().rev()) {
                                work.push(WalkItem::Block(case.steps.as_slice()));
                            }
                        }
                        Step::Send { send, arguments, .. } => {
                            let is_play = self.is_shipped(send.0, PLAY_AUDIO);
                            let is_stop = !is_play && self.is_shipped(send.0, STOP_AUDIO);
                            if !is_play && !is_stop {
                                continue;
                            }
                            let Some(src_arg) = arguments.iter().find(|arg| matches!(arg.to, To::Parameter(0))) else {
                                continue;
                            };
                            let (target, send_name, bundle, allow_opt) = if is_play {
                                (&src_arg.value, PLAY_AUDIO.1, reachable_actions.get(action_idx).copied().unwrap_or(false), false)
                            } else {
                                match &src_arg.value.kind {
                                    ExprKind::None => continue,
                                    ExprKind::As(inner) => (inner.as_ref(), STOP_AUDIO.1, false, true),
                                    _ => (&src_arg.value, STOP_AUDIO.1, false, true),
                                }
                            };
                            if let Some(finding) = classify_expr(target, send_name, bundle, allow_opt, &runtime_locals, &action_lets) {
                                findings.push(finding);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        for finding in findings {
            if !self.meter.charge(1) {
                return;
            }
            match finding {
                AudioSendFinding::Literal { span, send_name, path, bundle } => {
                    let Some(row) = self.asset_row(root_file, span, &path) else {
                        continue;
                    };
                    if row.kind != crate::AssetKind::Audio {
                        let message = Self::non_audio_asset_message(&path, row.kind, send_name);
                        self.refuse(root_file, span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                        continue;
                    }
                    if bundle && self.count_shown_asset_bytes(root_file, span, row.path, row.bytes) {
                        self.record_action_audio_asset(row.path.to_owned());
                    }
                }
                AudioSendFinding::Candidates { span, candidates, bundle } => {
                    if !bundle {
                        continue;
                    }
                    for candidate in candidates {
                        if !self.meter.charge(1) {
                            return;
                        }
                        match candidate {
                            ResolvedAudioCandidate::MediaStep(step_idx) => {
                                self.view_resolved_media_steps.entry(root).or_default().insert(step_idx);
                                let Some((address, is_chosen, bytes)) = self.media_steps.get(step_idx).map(|step| {
                                    (step.address.clone(), step.chosen.is_some(), step.bytes)
                                }) else {
                                    continue;
                                };
                                if is_chosen && !self.count_shown_asset_bytes(root_file, span, &address, bytes) {
                                    continue;
                                }
                                self.record_action_audio_asset(address);
                            }
                            ResolvedAudioCandidate::FolderAsset { path, bytes } => {
                                if self.count_shown_asset_bytes(root_file, span, &path, bytes) {
                                    self.record_action_audio_asset(path);
                                }
                            }
                        }
                    }
                }
                AudioSendFinding::WrongMediaKind { span, send_name, kind } => {
                    let kind_label = match kind {
                        MediaKind::Picture => "a picture",
                        MediaKind::Video => "a video",
                        MediaKind::Model3d => "a 3D model",
                        MediaKind::Audio => "an audio clip",
                    };
                    let message = format!(
                        "`{send_name}` takes an audio clip (`Audio.address` or an audio file path), not {kind_label}"
                    );
                    self.refuse(root_file, span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                }
                AudioSendFinding::InvalidFolderPath { span, send_name, path } => {
                    let Some(row) = self.asset_row(root_file, span, &path) else {
                        continue;
                    };
                    if row.kind != crate::AssetKind::Audio {
                        let message = Self::non_audio_asset_message(&path, row.kind, send_name);
                        self.refuse(root_file, span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    }
                }
                AudioSendFinding::Unresolvable { span, send_name, is_template } => {
                    let what = if is_template {
                        "a template, worked out as the Experience runs"
                    } else {
                        "a dynamic value"
                    };
                    let message = format!(
                        "`{send_name}` takes a quoted audio file path or a compile-time `nuxie/media` `Audio.address` so the compiler can verify and bundle the clip, and this is {what}"
                    );
                    self.refuse(root_file, span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                }
            }
        }
    }

    fn non_audio_asset_message(path: &str, kind: crate::AssetKind, target: &str) -> String {
        match kind {
            crate::AssetKind::Picture { .. } => format!("`{path}` is a picture, and `{target}` takes an audio file"),
            crate::AssetKind::Font => format!("`{path}` is a font, and `{target}` takes an audio file"),
            crate::AssetKind::Video { .. } => format!("`{path}` is a video, and `{target}` takes an audio file"),
            crate::AssetKind::Shader => format!("`{path}` is a shader, and `{target}` takes an audio file"),
            crate::AssetKind::Model3d => format!("`{path}` is a 3D model, and `{target}` takes an audio file"),
            _ => format!("`{path}` is not a supported audio file (`.wav`, `.mp3`, `.ogg`, `.m4a`, `.aac`, or `.flac`)"),
        }
    }

    fn record_action_audio_asset(&mut self, path: String) {
        if self.action_audio_asset_set.insert(path.clone()) {
            self.action_audio_assets.push(path);
        }
    }

    fn push_media_step(&mut self, step: MediaStep, file_idx: usize, call_span: Span) {
        self.media_steps.push(step);
        self.media_step_places.push((crate::checked::FileId(file_idx), call_span, None));
    }

    fn truncate_media_steps(&mut self, len: usize) {
        self.media_steps.truncate(len);
        self.media_step_places.truncate(len);
    }

    /// Records every publish-time [`MediaStep`] index reachable from a statically
    /// resolved production view media expression (`image`, `video`, `video poster=`,
    /// `model3d`, `canvas` `Input<Image>`, `scene3d` `Input<Image>`/`Input<Model3d>`,
    /// or declarative `shader` texture binding), without deduplicating across
    /// distinct steps that share a content-addressed blob.
    pub(in crate::check) fn record_view_media_expr(
        &mut self,
        component: usize,
        expr: &Expr,
        accept: ViewMediaAccept,
    ) {
        if self.in_non_production || self.media_steps.is_empty() {
            return;
        }
        let file = self.components.get(component).map_or(0, |info| info.file);
        let Some(candidates) = self.eval_media_candidates_in(component, expr, file, true) else {
            return;
        };
        let entry = self.view_resolved_media_steps.entry(component).or_default();
        for val in candidates {
            if !self.meter.charge(1) {
                return;
            }
            let MediaValue::Text { value, media_step: Some(step_idx) } = val else {
                continue;
            };
            let Some(step) = self.media_steps.get(step_idx) else {
                continue;
            };
            let accepted = match accept {
                ViewMediaAccept::Image => {
                    step.kind == MediaKind::Picture
                        || (step.kind == MediaKind::Video && step.poster.as_deref() == Some(value.as_str()))
                }
                ViewMediaAccept::Video => step.kind == MediaKind::Video && step.address == value,
                ViewMediaAccept::Model3d => step.kind == MediaKind::Model3d && step.address == value,
                ViewMediaAccept::Audio => step.kind == MediaKind::Audio && step.address == value,
            };
            if accepted {
                entry.insert(step_idx);
            }
        }
    }

    /// Computes [`Self::used_media_steps`] on a clean program: every
    /// publish-time [`MediaStep`] directly consumed by a production-reachable
    /// view/shader/canvas/scene3d (statically or via runtime expressions) plus
    /// every upstream step transitively referenced through `references=`.
    pub(super) fn collect_used_media_steps(&mut self) {
        if self.media_steps.is_empty() {
            return;
        }
        // 1. Find every component reachable in production from `self.root`,
        //    skipping statically-dead `if false` / `if true` else branches.
        let mut prod_reachable: BTreeSet<usize> = BTreeSet::new();
        let mut comp_work: Vec<usize> = Vec::new();
        if self.root < self.components.len() && prod_reachable.insert(self.root) {
            comp_work.push(self.root);
        }
        while let Some(comp_idx) = comp_work.pop() {
            if !self.meter.charge(1) {
                return;
            }
            let Some(info) = self.components.get(comp_idx) else {
                continue;
            };
            if let Some(router) = &info.router {
                for route in &router.routes {
                    if !self.meter.charge(1) {
                        return;
                    }
                    if prod_reachable.insert(route.component.0) {
                        comp_work.push(route.component.0);
                    }
                }
            }
            let mut node_work: Vec<&crate::checked::ViewNode> =
                self.meter.each(info.view.iter().rev()).collect();
            while let Some(node) = node_work.pop() {
                if !self.meter.charge(1) {
                    return;
                }
                match node {
                    crate::checked::ViewNode::Element(el) => {
                        if let Some(canvas) = &el.canvas {
                            for input in &canvas.inputs {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                if let crate::checked::CanvasInputValue::Component(id) = input.value
                                    && prod_reachable.insert(id.0)
                                {
                                    comp_work.push(id.0);
                                }
                            }
                        }
                        for child in self.meter.each(el.children.iter().rev()) {
                            node_work.push(child);
                        }
                    }
                    crate::checked::ViewNode::Use(used) => {
                        if prod_reachable.insert(used.component.0) {
                            comp_work.push(used.component.0);
                        }
                        for child in self.meter.each(used.children.iter().rev()) {
                            node_work.push(child);
                        }
                        for slot_fill in self.meter.each(used.named_slots.iter().rev()) {
                            for child in self.meter.each(slot_fill.nodes.iter().rev()) {
                                node_work.push(child);
                            }
                        }
                    }
                    crate::checked::ViewNode::For(row) => {
                        if row.inline {
                            for child in self.meter.each(row.body.iter().rev()) {
                                node_work.push(child);
                            }
                        } else {
                            if prod_reachable.insert(row.row.component.0) {
                                comp_work.push(row.row.component.0);
                            }
                            for child in self.meter.each(row.row.children.iter().rev()) {
                                node_work.push(child);
                            }
                            for slot_fill in self.meter.each(row.row.named_slots.iter().rev()) {
                                for child in self.meter.each(slot_fill.nodes.iter().rev()) {
                                    node_work.push(child);
                                }
                            }
                        }
                    }
                    crate::checked::ViewNode::If { condition, then, otherwise, .. } => {
                        if !matches!(condition.kind, ExprKind::Boolean(true))
                            && let Some(other) = otherwise
                        {
                            node_work.push(other);
                        }
                        if !matches!(condition.kind, ExprKind::Boolean(false)) {
                            node_work.push(then);
                        }
                    }
                    crate::checked::ViewNode::Match { cases, .. } => {
                        for case in self.meter.each(cases.iter().rev()) {
                            node_work.push(&case.shows);
                        }
                    }
                    crate::checked::ViewNode::Children { fallback, .. } => {
                        for child in self.meter.each(fallback.iter().rev()) {
                            node_work.push(child);
                        }
                    }
                }
            }
        }

        // 2. Merge statically resolved view media steps from production-reachable components.
        let mut used: BTreeSet<usize> = BTreeSet::new();
        for &comp_idx in &prod_reachable {
            if !self.meter.charge(1) {
                return;
            }
            if let Some(steps) = self.view_resolved_media_steps.get(&comp_idx) {
                for &step_idx in steps {
                    if !self.meter.charge(1) {
                        return;
                    }
                    used.insert(step_idx);
                }
            }
        }

        // 3. Pre-index bodies, state writes, action lets, action-prop fills/calls,
        //    send-server arguments, route path params, and runtime media sinks.
        let mut tables = MediaUsageTables {
            caller_prop_exprs: HashMap::new(),
            action_arg_exprs: HashMap::new(),
            mutation_bodies: HashMap::new(),
            body_by_extern: HashMap::new(),
            send_arg_exprs: HashMap::new(),
            route_param_exprs: HashMap::new(),
            state_writes: HashMap::new(),
            action_lets: HashMap::new(),
            send_lets: HashMap::new(),
            send_into_by_body_mut: HashMap::new(),
        };
        let mut action_prop_fills: ActionPropFillMap = HashMap::new();
        let mut action_prop_calls: Vec<ActionPropCall<'_>> = Vec::new();
        let mut runtime_sinks: Vec<MediaExprSite<'_>> = Vec::new();

        for (body_idx, body) in self.bodies.iter().enumerate() {
            if !self.meter.charge(1) {
                return;
            }
            if let StepsOf::Extern(ext) = body.of {
                tables.body_by_extern.insert(ext.0, body_idx);
            }
        }

        for (body_idx, body) in self.bodies.iter().enumerate() {
            if !self.meter.charge(1) {
                return;
            }
            let Some(checked) = body.checked.as_deref() else {
                continue;
            };
            let body_origin = MediaTraceOrigin::SendBody(body_idx);
            if let Some(answer) = &checked.answer {
                self.collect_path_calls_in_expr(
                    self.root,
                    body_origin,
                    answer,
                    &[],
                    &mut tables.route_param_exprs,
                );
            }
            let mut step_work: Vec<&Step> = self.meter.each(checked.steps.iter()).collect();
            while let Some(step) = step_work.pop() {
                if !self.meter.charge(1) {
                    return;
                }
                match step {
                    Step::Let { local, value, .. } => {
                        tables.send_lets.entry((body_idx, *local)).or_default().push(value);
                        self.collect_path_calls_in_expr(
                            self.root,
                            body_origin,
                            value,
                            &[],
                            &mut tables.route_param_exprs,
                        );
                    }
                    Step::SendInto { mutation, ext, arguments, .. } => {
                        tables
                            .send_into_by_body_mut
                            .entry((body_idx, *mutation))
                            .or_default()
                            .push((ext.0, arguments.as_slice()));
                        let callee_body = tables.body_by_extern.get(&ext.0).copied();
                        for arg in arguments {
                            if !self.meter.charge(1) {
                                return;
                            }
                            if let Some(callee_idx) = callee_body {
                                let crate::checked::To::Parameter(slot) = arg.to;
                                tables
                                    .send_arg_exprs
                                    .entry((callee_idx, slot))
                                    .or_default()
                                    .push((self.root, body_origin, &arg.value, Vec::new()));
                            }
                            self.collect_path_calls_in_expr(
                                self.root,
                                body_origin,
                                &arg.value,
                                &[],
                                &mut tables.route_param_exprs,
                            );
                        }
                    }
                    Step::Send { arguments, .. } => {
                        for arg in arguments {
                            if !self.meter.charge(1) {
                                return;
                            }
                            self.collect_path_calls_in_expr(
                                self.root,
                                body_origin,
                                &arg.value,
                                &[],
                                &mut tables.route_param_exprs,
                            );
                        }
                    }
                    Step::If { condition, then, otherwise, .. } => {
                        self.collect_path_calls_in_expr(
                            self.root,
                            body_origin,
                            condition,
                            &[],
                            &mut tables.route_param_exprs,
                        );
                        for s in then {
                            if !self.meter.charge(1) {
                                return;
                            }
                            step_work.push(s);
                        }
                        if let Some(other) = otherwise {
                            for s in other {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                step_work.push(s);
                            }
                        }
                    }
                    Step::Match { subject, cases, .. } => {
                        self.collect_path_calls_in_expr(
                            self.root,
                            body_origin,
                            subject,
                            &[],
                            &mut tables.route_param_exprs,
                        );
                        for case in cases {
                            if !self.meter.charge(1) {
                                return;
                            }
                            for s in &case.steps {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                step_work.push(s);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        for fact in &self.facts {
            if !self.meter.charge(1) {
                return;
            }
            if let Some(val) = &fact.value {
                self.collect_path_calls_in_expr(
                    self.root,
                    MediaTraceOrigin::View,
                    val,
                    &[],
                    &mut tables.route_param_exprs,
                );
            }
        }

        for &comp_idx in &prod_reachable {
            if !self.meter.charge(1) {
                return;
            }
            let Some(info) = self.components.get(comp_idx) else {
                continue;
            };
            for val in info.state_values.iter().flatten() {
                if !self.meter.charge(1) {
                    return;
                }
                self.collect_path_calls_in_expr(
                    comp_idx,
                    MediaTraceOrigin::View,
                    val,
                    &[],
                    &mut tables.route_param_exprs,
                );
            }
            for val in info.derive_values.iter().flatten() {
                if !self.meter.charge(1) {
                    return;
                }
                self.collect_path_calls_in_expr(
                    comp_idx,
                    MediaTraceOrigin::View,
                    val,
                    &[],
                    &mut tables.route_param_exprs,
                );
            }
            if let Some(router) = &info.router {
                for route in &router.routes {
                    if !self.meter.charge(1) {
                        return;
                    }
                    self.record_fill_sites(
                        comp_idx,
                        route.component.0,
                        &route.fills,
                        &[],
                        &mut tables.caller_prop_exprs,
                        &mut tables.action_arg_exprs,
                        &mut action_prop_fills,
                        &mut action_prop_calls,
                        &mut tables.route_param_exprs,
                    );
                }
            }
            for (action_idx, action) in info.actions.iter().enumerate() {
                if !self.meter.charge(1) {
                    return;
                }
                let action_origin = MediaTraceOrigin::Action(action_idx);
                let mut step_work: Vec<&Step> = self.meter.each(action.steps.iter()).collect();
                while let Some(step) = step_work.pop() {
                    if !self.meter.charge(1) {
                        return;
                    }
                    match step {
                        Step::Assign { state, value, .. } => {
                            tables
                                .state_writes
                                .entry((comp_idx, *state))
                                .or_default()
                                .push((action_idx, value));
                            self.collect_path_calls_in_expr(
                                comp_idx,
                                action_origin,
                                value,
                                &[],
                                &mut tables.route_param_exprs,
                            );
                        }
                        Step::Let { local, value, .. } => {
                            tables
                                .action_lets
                                .entry((comp_idx, action_idx, *local))
                                .or_default()
                                .push(value);
                            self.collect_path_calls_in_expr(
                                comp_idx,
                                action_origin,
                                value,
                                &[],
                                &mut tables.route_param_exprs,
                            );
                        }
                        Step::Action { action: target_action, arguments, .. } => {
                            for (arg_idx, expr) in arguments.iter().enumerate() {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                tables
                                    .action_arg_exprs
                                    .entry((comp_idx, *target_action, arg_idx))
                                    .or_default()
                                    .push((comp_idx, action_origin, expr, Vec::new()));
                                self.collect_path_calls_in_expr(
                                    comp_idx,
                                    action_origin,
                                    expr,
                                    &[],
                                    &mut tables.route_param_exprs,
                                );
                            }
                        }
                        Step::Prop { prop, arguments, .. } => {
                            if !arguments.is_empty() {
                                action_prop_calls.push((
                                    comp_idx,
                                    *prop,
                                    action_origin,
                                    arguments.as_slice(),
                                    Vec::new(),
                                ));
                                for expr in arguments {
                                    if !self.meter.charge(1) {
                                        return;
                                    }
                                    self.collect_path_calls_in_expr(
                                        comp_idx,
                                        action_origin,
                                        expr,
                                        &[],
                                        &mut tables.route_param_exprs,
                                    );
                                }
                            }
                        }
                        Step::SendInto { mutation, ext, arguments, .. } => {
                            let target_body = tables.body_by_extern.get(&ext.0).copied();
                            if comp_idx == self.root
                                && let Some(body_idx) = target_body
                            {
                                let list = tables.mutation_bodies.entry(*mutation).or_default();
                                if !list.contains(&body_idx) {
                                    list.push(body_idx);
                                }
                            }
                            for arg in arguments {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                if let Some(body_idx) = target_body {
                                    let crate::checked::To::Parameter(slot) = arg.to;
                                    tables
                                        .send_arg_exprs
                                        .entry((body_idx, slot))
                                        .or_default()
                                        .push((comp_idx, action_origin, &arg.value, Vec::new()));
                                }
                                self.collect_path_calls_in_expr(
                                    comp_idx,
                                    action_origin,
                                    &arg.value,
                                    &[],
                                    &mut tables.route_param_exprs,
                                );
                            }
                        }
                        Step::Send { arguments, .. } => {
                            for arg in arguments {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                self.collect_path_calls_in_expr(
                                    comp_idx,
                                    action_origin,
                                    &arg.value,
                                    &[],
                                    &mut tables.route_param_exprs,
                                );
                            }
                        }
                        Step::If { condition, then, otherwise, .. } => {
                            self.collect_path_calls_in_expr(
                                comp_idx,
                                action_origin,
                                condition,
                                &[],
                                &mut tables.route_param_exprs,
                            );
                            for s in then {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                step_work.push(s);
                            }
                            if let Some(other) = otherwise {
                                for s in other {
                                    if !self.meter.charge(1) {
                                        return;
                                    }
                                    step_work.push(s);
                                }
                            }
                        }
                        Step::Match { subject, cases, .. } => {
                            self.collect_path_calls_in_expr(
                                comp_idx,
                                action_origin,
                                subject,
                                &[],
                                &mut tables.route_param_exprs,
                            );
                            for case in cases {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                for s in &case.steps {
                                    if !self.meter.charge(1) {
                                        return;
                                    }
                                    step_work.push(s);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            self.scan_checked_view_for_media_sinks(
                comp_idx,
                &info.view,
                &mut tables.caller_prop_exprs,
                &mut tables.action_arg_exprs,
                &mut action_prop_fills,
                &mut action_prop_calls,
                &mut tables.route_param_exprs,
                &mut runtime_sinks,
            );
        }

        // Resolve all `Press::Prop`, `Step::Prop`, and `Fill::Prop` leading-arg
        // calls through `Fill::Prop* -> Fill::Action` chains into concrete
        // `action_arg_exprs` slots.
        for (call_comp, prop_idx, call_origin, args, call_lists) in action_prop_calls {
            if !self.meter.charge(1) {
                return;
            }
            if args.is_empty() {
                continue;
            }
            let mut seen_props: HashSet<(usize, usize)> = HashSet::new();
            seen_props.insert((call_comp, prop_idx));
            let mut prop_work: Vec<(usize, usize, usize)> = vec![(call_comp, prop_idx, 0)];
            while let Some((cur_comp, cur_prop, offset)) = prop_work.pop() {
                if !self.meter.charge(1) {
                    return;
                }
                let Some(fills) = action_prop_fills.get(&(cur_comp, cur_prop)) else {
                    continue;
                };
                for fill in fills {
                    if !self.meter.charge(1) {
                        return;
                    }
                    match fill {
                        ActionPropFill::Action { caller_comp, target_action, leading_len } => {
                            let base = leading_len.saturating_add(offset);
                            for (arg_idx, expr) in args.iter().enumerate() {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                tables
                                    .action_arg_exprs
                                    .entry((*caller_comp, *target_action, base.saturating_add(arg_idx)))
                                    .or_default()
                                    .push((call_comp, call_origin, expr, call_lists.clone()));
                            }
                        }
                        ActionPropFill::Prop { caller_comp, parent_prop, leading_len } => {
                            if seen_props.insert((*caller_comp, *parent_prop)) {
                                prop_work.push((
                                    *caller_comp,
                                    *parent_prop,
                                    offset.saturating_add(*leading_len),
                                ));
                            }
                        }
                    }
                }
            }
        }

        // 4. Trace every runtime media sink using a shared `visited` cache.
        let mut visited: HashSet<MediaTraceVisited> = HashSet::new();
        for (comp_idx, sink_expr, for_lists) in runtime_sinks {
            if !self.meter.charge(1) {
                return;
            }
            self.collect_checked_expr_media_steps(
                comp_idx,
                sink_expr,
                for_lists,
                &tables,
                &mut visited,
                &mut used,
            );
        }

        // 5. Transitive closure backward along upstream `references=` edges.
        let mut key_to_idx: HashMap<&str, usize> = HashMap::new();
        for (idx, step) in self.media_steps.iter().enumerate() {
            if !self.meter.charge(1) {
                return;
            }
            key_to_idx.insert(step.key.as_str(), idx);
        }
        let mut ref_work: Vec<usize> = self.meter.each(used.iter().copied()).collect();
        while let Some(step_idx) = ref_work.pop() {
            if !self.meter.charge(1) {
                return;
            }
            let Some(step) = self.media_steps.get(step_idx) else {
                continue;
            };
            for reference in &step.references {
                if !self.meter.charge(1) {
                    return;
                }
                if let Some(&upstream_idx) = key_to_idx.get(reference.from_step.as_str())
                    && used.insert(upstream_idx)
                {
                    ref_work.push(upstream_idx);
                }
            }
        }

        self.used_media_steps = used;
    }

    fn collect_path_calls_in_expr<'b>(
        &'b self,
        comp_idx: usize,
        origin: MediaTraceOrigin,
        expr: &'b Expr,
        for_lists: &[&'b Expr],
        route_param_exprs: &mut RouteParamExprs<'b>,
    ) {
        let mut work: Vec<&'b Expr> = vec![expr];
        while let Some(cur) = work.pop() {
            if !self.meter.charge(1) {
                return;
            }
            if let ExprKind::Call(Call::Router(crate::checked::RouterCall::Path { route, values })) = &cur.kind {
                for (pos, val) in values.iter().enumerate() {
                    if !self.meter.charge(1) {
                        return;
                    }
                    route_param_exprs
                        .entry((*route, pos))
                        .or_default()
                        .push((comp_idx, origin, val, for_lists.to_vec()));
                }
            }
            cur.each_part(&mut |child| work.push(child));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_fill_sites<'b>(
        &'b self,
        caller_comp: usize,
        target_comp: usize,
        fills: &'b [crate::checked::Fill],
        for_lists: &[&'b Expr],
        caller_prop_exprs: &mut CallerPropExprs<'b>,
        action_arg_exprs: &mut ActionArgExprs<'b>,
        action_prop_fills: &mut ActionPropFillMap,
        action_prop_calls: &mut Vec<ActionPropCall<'b>>,
        route_param_exprs: &mut RouteParamExprs<'b>,
    ) {
        for (prop_idx, fill) in fills.iter().enumerate() {
            if !self.meter.charge(1) {
                return;
            }
            match fill {
                crate::checked::Fill::Value(expr) => {
                    caller_prop_exprs
                        .entry((target_comp, prop_idx))
                        .or_default()
                        .push((caller_comp, expr, for_lists.to_vec()));
                    self.collect_path_calls_in_expr(
                        caller_comp,
                        MediaTraceOrigin::View,
                        expr,
                        for_lists,
                        route_param_exprs,
                    );
                }
                crate::checked::Fill::Action { action, leading, .. } => {
                    action_prop_fills
                        .entry((target_comp, prop_idx))
                        .or_default()
                        .push(ActionPropFill::Action {
                            caller_comp,
                            target_action: *action,
                            leading_len: leading.len(),
                        });
                    for (arg_idx, expr) in leading.iter().enumerate() {
                        if !self.meter.charge(1) {
                            return;
                        }
                        action_arg_exprs
                            .entry((caller_comp, *action, arg_idx))
                            .or_default()
                            .push((caller_comp, MediaTraceOrigin::View, expr, for_lists.to_vec()));
                        self.collect_path_calls_in_expr(
                            caller_comp,
                            MediaTraceOrigin::View,
                            expr,
                            for_lists,
                            route_param_exprs,
                        );
                    }
                }
                crate::checked::Fill::Prop { prop, leading, .. } => {
                    action_prop_fills
                        .entry((target_comp, prop_idx))
                        .or_default()
                        .push(ActionPropFill::Prop {
                            caller_comp,
                            parent_prop: *prop,
                            leading_len: leading.len(),
                        });
                    if !leading.is_empty() {
                        action_prop_calls.push((
                            caller_comp,
                            *prop,
                            MediaTraceOrigin::View,
                            leading.as_slice(),
                            for_lists.to_vec(),
                        ));
                        for expr in leading {
                            if !self.meter.charge(1) {
                                return;
                            }
                            self.collect_path_calls_in_expr(
                                caller_comp,
                                MediaTraceOrigin::View,
                                expr,
                                for_lists,
                                route_param_exprs,
                            );
                        }
                    }
                }
                crate::checked::Fill::Request { .. } => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_press_site<'b>(
        &'b self,
        comp_idx: usize,
        press: &'b crate::checked::Press,
        for_lists: &[&'b Expr],
        action_arg_exprs: &mut ActionArgExprs<'b>,
        action_prop_calls: &mut Vec<ActionPropCall<'b>>,
        route_param_exprs: &mut RouteParamExprs<'b>,
    ) {
        match press {
            crate::checked::Press::Action { action, arguments, .. } => {
                for (arg_idx, expr) in arguments.iter().enumerate() {
                    if !self.meter.charge(1) {
                        return;
                    }
                    action_arg_exprs
                        .entry((comp_idx, *action, arg_idx))
                        .or_default()
                        .push((comp_idx, MediaTraceOrigin::View, expr, for_lists.to_vec()));
                    self.collect_path_calls_in_expr(
                        comp_idx,
                        MediaTraceOrigin::View,
                        expr,
                        for_lists,
                        route_param_exprs,
                    );
                }
            }
            crate::checked::Press::Prop { prop, arguments, .. } => {
                if !arguments.is_empty() {
                    action_prop_calls.push((
                        comp_idx,
                        *prop,
                        MediaTraceOrigin::View,
                        arguments.as_slice(),
                        for_lists.to_vec(),
                    ));
                    for expr in arguments {
                        if !self.meter.charge(1) {
                            return;
                        }
                        self.collect_path_calls_in_expr(
                            comp_idx,
                            MediaTraceOrigin::View,
                            expr,
                            for_lists,
                            route_param_exprs,
                        );
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_checked_view_for_media_sinks<'b>(
        &'b self,
        comp_idx: usize,
        nodes: &'b [crate::checked::ViewNode],
        caller_prop_exprs: &mut CallerPropExprs<'b>,
        action_arg_exprs: &mut ActionArgExprs<'b>,
        action_prop_fills: &mut ActionPropFillMap,
        action_prop_calls: &mut Vec<ActionPropCall<'b>>,
        route_param_exprs: &mut RouteParamExprs<'b>,
        runtime_sinks: &mut Vec<MediaExprSite<'b>>,
    ) {
        enum ScanItem<'b> {
            Node(&'b crate::checked::ViewNode),
            PopFor,
        }
        let mut work: Vec<ScanItem<'b>> = self.meter.each(nodes.iter().rev()).map(ScanItem::Node).collect();
        let mut for_lists: Vec<&'b Expr> = Vec::new();
        while let Some(item) = work.pop() {
            if !self.meter.charge(1) {
                return;
            }
            let node = match item {
                ScanItem::PopFor => {
                    for_lists.pop();
                    continue;
                }
                ScanItem::Node(node) => node,
            };
            match node {
                crate::checked::ViewNode::Element(el) => {
                    if let Some(rt) = &el.runtime_picture {
                        runtime_sinks.push((comp_idx, &rt.expr, for_lists.clone()));
                    }
                    if let Some(video) = &el.video {
                        if let crate::checked::VideoSource::Runtime(expr) = &video.source {
                            runtime_sinks.push((comp_idx, expr, for_lists.clone()));
                        }
                        if let Some(crate::checked::VideoPoster::Runtime(expr)) = &video.poster {
                            runtime_sinks.push((comp_idx, expr, for_lists.clone()));
                        }
                        for press in [
                            video.ended.as_ref(),
                            video.pause.as_ref(),
                            video.playing.as_ref(),
                            video.timeupdate.as_ref(),
                            video.durationchange.as_ref(),
                        ]
                        .into_iter()
                        .flatten()
                        {
                            if !self.meter.charge(1) {
                                return;
                            }
                            self.record_press_site(
                                comp_idx,
                                press,
                                &for_lists,
                                action_arg_exprs,
                                action_prop_calls,
                                route_param_exprs,
                            );
                        }
                    }
                    let shader_input_groups = el
                        .shader
                        .as_ref()
                        .map(|s| s.inputs.as_slice())
                        .into_iter()
                        // unmetered: lazy iterator consumed through `self.meter.each` below
                        .chain(el.shader_effects.iter().map(|e| e.inputs.as_slice()))
                        .chain(el.shader_paint.as_ref().map(|p| p.inputs.as_slice()));
                    for inputs in self.meter.each(shader_input_groups) {
                        for input in inputs {
                            if !self.meter.charge(1) {
                                return;
                            }
                            match &input.value {
                                crate::checked::ShaderInputValue::ImageChoices(expr, _)
                                | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                                    runtime_sinks.push((comp_idx, expr, for_lists.clone()));
                                }
                                _ => {}
                            }
                        }
                    }
                    for press in [
                        el.press.as_ref(),
                        el.swiperight.as_ref(),
                        el.swipeleft.as_ref(),
                        el.swipeup.as_ref(),
                        el.swipedown.as_ref(),
                        el.animationend.as_ref(),
                        el.animationcue.as_ref(),
                        el.transitionend.as_ref(),
                        el.blur.as_ref(),
                        el.overlay.as_ref().and_then(|o| o.dismiss.as_ref()),
                        el.input.as_ref().and_then(|i| i.change.as_ref()),
                        el.input.as_ref().and_then(|i| i.submit.as_ref()),
                        el.toggle.as_ref().and_then(|t| t.change.as_ref()),
                        el.slider.as_ref().and_then(|s| s.change.as_ref()),
                        el.select.as_ref().and_then(|s| s.change.as_ref()),
                        el.scroll.as_ref().and_then(|s| s.change.as_ref()),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        if !self.meter.charge(1) {
                            return;
                        }
                        self.record_press_site(
                            comp_idx,
                            press,
                            &for_lists,
                            action_arg_exprs,
                            action_prop_calls,
                            route_param_exprs,
                        );
                    }
                    if let Some(canvas) = &el.canvas {
                        for ev in &canvas.events {
                            if !self.meter.charge(1) {
                                return;
                            }
                            if let Some(press) = &ev.action {
                                self.record_press_site(
                                    comp_idx,
                                    press,
                                    &for_lists,
                                    action_arg_exprs,
                                    action_prop_calls,
                                    route_param_exprs,
                                );
                            }
                        }
                    }
                    if let Some(scene3d) = &el.scene3d {
                        for ev in &scene3d.events {
                            if !self.meter.charge(1) {
                                return;
                            }
                            if let Some(press) = &ev.action {
                                self.record_press_site(
                                    comp_idx,
                                    press,
                                    &for_lists,
                                    action_arg_exprs,
                                    action_prop_calls,
                                    route_param_exprs,
                                );
                            }
                        }
                    }
                    if let Some(app) = &el.app {
                        for ev in &app.events {
                            if !self.meter.charge(1) {
                                return;
                            }
                            self.record_press_site(
                                comp_idx,
                                &ev.press,
                                &for_lists,
                                action_arg_exprs,
                                action_prop_calls,
                                route_param_exprs,
                            );
                        }
                    }
                    for child in self.meter.each(el.children.iter().rev()) {
                        work.push(ScanItem::Node(child));
                    }
                }
                crate::checked::ViewNode::Use(used) => {
                    self.record_fill_sites(
                        comp_idx,
                        used.component.0,
                        &used.fills,
                        &for_lists,
                        caller_prop_exprs,
                        action_arg_exprs,
                        action_prop_fills,
                        action_prop_calls,
                        route_param_exprs,
                    );
                    for child in self.meter.each(used.children.iter().rev()) {
                        work.push(ScanItem::Node(child));
                    }
                    for slot_fill in self.meter.each(used.named_slots.iter().rev()) {
                        for child in self.meter.each(slot_fill.nodes.iter().rev()) {
                            work.push(ScanItem::Node(child));
                        }
                    }
                }
                crate::checked::ViewNode::For(row) => {
                    self.collect_path_calls_in_expr(
                        comp_idx,
                        MediaTraceOrigin::View,
                        &row.list,
                        &for_lists,
                        route_param_exprs,
                    );
                    for_lists.push(&row.list);
                    work.push(ScanItem::PopFor);
                    if row.inline {
                        for child in self.meter.each(row.body.iter().rev()) {
                            work.push(ScanItem::Node(child));
                        }
                    } else {
                        self.record_fill_sites(
                            comp_idx,
                            row.row.component.0,
                            &row.row.fills,
                            &for_lists,
                            caller_prop_exprs,
                            action_arg_exprs,
                            action_prop_fills,
                            action_prop_calls,
                            route_param_exprs,
                        );
                        for child in self.meter.each(row.row.children.iter().rev()) {
                            work.push(ScanItem::Node(child));
                        }
                        for slot_fill in self.meter.each(row.row.named_slots.iter().rev()) {
                            for child in self.meter.each(slot_fill.nodes.iter().rev()) {
                                work.push(ScanItem::Node(child));
                            }
                        }
                    }
                }
                crate::checked::ViewNode::If { condition, then, otherwise, .. } => {
                    if !matches!(condition.kind, ExprKind::Boolean(true))
                        && let Some(other) = otherwise
                    {
                        work.push(ScanItem::Node(other.as_ref()));
                    }
                    if !matches!(condition.kind, ExprKind::Boolean(false)) {
                        work.push(ScanItem::Node(then.as_ref()));
                    }
                }
                crate::checked::ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases.iter().rev()) {
                        work.push(ScanItem::Node(case.shows.as_ref()));
                    }
                }
                crate::checked::ViewNode::Children { fallback, .. } => {
                    for child in self.meter.each(fallback.iter().rev()) {
                        work.push(ScanItem::Node(child));
                    }
                }
            }
        }
    }

    fn collect_media_value_steps(
        &self,
        val: &MediaValue,
        proj: &[(usize, usize)],
        depth: usize,
        found: &mut BTreeSet<usize>,
    ) {
        if depth > MAX_EMIT_DEPTH || !self.meter.charge(1) {
            return;
        }
        match val {
            MediaValue::Text { media_step: Some(step_idx), .. } if proj.is_empty() => {
                if self
                    .media_steps
                    .get(*step_idx)
                    .is_some_and(|step| step.kind != MediaKind::Audio)
                {
                    found.insert(*step_idx);
                }
            }
            MediaValue::Record { shape, fields } => {
                if let Some((&(proj_shape, field_idx), rest)) = proj.split_last() {
                    if proj_shape == shape.0
                        && let Some(field) = fields.get(field_idx)
                    {
                        self.collect_media_value_steps(field, rest, depth.saturating_add(1), found);
                    }
                } else {
                    for field in fields {
                        if !self.meter.charge(1) {
                            return;
                        }
                        self.collect_media_value_steps(field, &[], depth.saturating_add(1), found);
                    }
                }
            }
            MediaValue::List(items) => {
                for item in items {
                    if !self.meter.charge(1) {
                        return;
                    }
                    self.collect_media_value_steps(item, proj, depth.saturating_add(1), found);
                }
            }
            MediaValue::Some(inner) => {
                self.collect_media_value_steps(inner, proj, depth.saturating_add(1), found);
            }
            _ => {}
        }
    }

    fn collect_media_asset_steps(
        &self,
        asset: &MediaAsset,
        proj: &[(usize, usize)],
        found: &mut BTreeSet<usize>,
    ) {
        match asset {
            MediaAsset::Constant(val) => self.collect_media_value_steps(val, proj, 0, found),
            MediaAsset::Table { cases, .. } => {
                for case in cases {
                    if !self.meter.charge(1) {
                        return;
                    }
                    self.collect_media_value_steps(&case.result, proj, 0, found);
                }
            }
        }
    }

    fn collect_checked_expr_media_steps<'b>(
        &'b self,
        component: usize,
        expr: &'b Expr,
        for_lists: Vec<&'b Expr>,
        tables: &MediaUsageTables<'b>,
        visited: &mut HashSet<MediaTraceVisited>,
        found: &mut BTreeSet<usize>,
    ) {
        struct FnEnv<'e> {
            function: usize,
            comp: usize,
            caller_origin: MediaTraceOrigin,
            caller_for_lists: Vec<&'e Expr>,
            caller_fn_env: Option<std::rc::Rc<FnEnv<'e>>>,
            caller_matched_env: Option<std::rc::Rc<MatchedEnv<'e>>>,
            args: Vec<Option<&'e Expr>>,
            depth: usize,
        }
        struct MatchedEnv<'e> {
            case_id: usize,
            comp: usize,
            origin: MediaTraceOrigin,
            subject: &'e Expr,
            for_lists: Vec<&'e Expr>,
            fn_env: Option<std::rc::Rc<FnEnv<'e>>>,
            parent: Option<std::rc::Rc<MatchedEnv<'e>>>,
            depth: usize,
        }
        struct WorkItem<'e> {
            comp: usize,
            origin: MediaTraceOrigin,
            expr: &'e Expr,
            proj: Vec<(usize, usize)>,
            for_lists: Vec<&'e Expr>,
            fn_env: Option<std::rc::Rc<FnEnv<'e>>>,
            matched_env: Option<std::rc::Rc<MatchedEnv<'e>>>,
        }

        let mut work: Vec<WorkItem<'b>> = vec![WorkItem {
            comp: component,
            origin: MediaTraceOrigin::View,
            expr,
            proj: Vec::new(),
            for_lists,
            fn_env: None,
            matched_env: None,
        }];

        while let Some(item) = work.pop() {
            if !self.meter.charge(1) {
                return;
            }
            let WorkItem {
                comp: cur_comp,
                origin,
                expr: cur_expr,
                mut proj,
                for_lists: cur_for_lists,
                fn_env,
                matched_env,
            } = item;
            if fn_env.is_none()
                && matched_env.is_none()
                && !visited.insert(MediaTraceVisited::Expr(
                    cur_comp,
                    origin,
                    cur_expr as *const Expr as usize,
                    proj.clone(),
                ))
            {
                continue;
            }
            match &cur_expr.kind {
                ExprKind::Read(Read::Asked(read_idx)) => {
                    if let Some(asset) = self
                        .components
                        .get(self.root)
                        .and_then(|info| info.reads.get(*read_idx))
                        .and_then(|read| read.media_asset.as_ref())
                    {
                        self.collect_media_asset_steps(asset, &proj, found);
                    }
                }
                ExprKind::Read(Read::Prop(prop_idx)) => {
                    if visited.insert(MediaTraceVisited::Prop(cur_comp, *prop_idx, proj.clone()))
                        && let Some(callers) = tables.caller_prop_exprs.get(&(cur_comp, *prop_idx))
                    {
                        for (caller_comp, fill_expr, caller_lists) in callers {
                            if !self.meter.charge(1) {
                                return;
                            }
                            work.push(WorkItem {
                                comp: *caller_comp,
                                origin: MediaTraceOrigin::View,
                                expr: fill_expr,
                                proj: proj.clone(),
                                for_lists: caller_lists.clone(),
                                fn_env: None,
                                matched_env: None,
                            });
                        }
                    }
                }
                ExprKind::Read(Read::State(state_idx)) => {
                    if visited.insert(MediaTraceVisited::State(cur_comp, *state_idx, proj.clone())) {
                        if let Some(Some(start)) = self
                            .components
                            .get(cur_comp)
                            .and_then(|info| info.state_values.get(*state_idx))
                        {
                            work.push(WorkItem {
                                comp: cur_comp,
                                origin: MediaTraceOrigin::View,
                                expr: start,
                                proj: proj.clone(),
                                for_lists: Vec::new(),
                                fn_env: None,
                                matched_env: None,
                            });
                        }
                        if let Some(writes) = tables.state_writes.get(&(cur_comp, *state_idx)) {
                            for &(action_idx, value) in writes {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                work.push(WorkItem {
                                    comp: cur_comp,
                                    origin: MediaTraceOrigin::Action(action_idx),
                                    expr: value,
                                    proj: proj.clone(),
                                    for_lists: Vec::new(),
                                    fn_env: None,
                                    matched_env: None,
                                });
                            }
                        }
                    }
                }
                ExprKind::Read(Read::Derive(derive_idx)) => {
                    if visited.insert(MediaTraceVisited::Derive(cur_comp, *derive_idx, proj.clone()))
                        && let Some(Some(val)) = self
                            .components
                            .get(cur_comp)
                            .and_then(|info| info.derive_values.get(*derive_idx))
                    {
                        work.push(WorkItem {
                            comp: cur_comp,
                            origin: MediaTraceOrigin::View,
                            expr: val,
                            proj,
                            for_lists: Vec::new(),
                            fn_env: None,
                            matched_env: None,
                        });
                    }
                }
                ExprKind::Read(Read::Fact(fact_id)) => {
                    if visited.insert(MediaTraceVisited::Fact(fact_id.0, proj.clone()))
                        && let Some(Some(val)) = self.facts.get(fact_id.0).map(|info| &info.value)
                    {
                        work.push(WorkItem {
                            comp: self.root,
                            origin: MediaTraceOrigin::View,
                            expr: val,
                            proj,
                            for_lists: Vec::new(),
                            fn_env: None,
                            matched_env: None,
                        });
                    }
                }
                ExprKind::Read(Read::Matched(case_id)) => {
                    let mut cursor = matched_env.as_deref();
                    let mut found_lexical: Option<&MatchedEnv<'b>> = None;
                    while let Some(env) = cursor {
                        if !self.meter.charge(1) {
                            return;
                        }
                        if env.case_id == *case_id {
                            found_lexical = Some(env);
                            break;
                        }
                        cursor = env.parent.as_deref();
                    }
                    if let Some(m) = found_lexical {
                        work.push(WorkItem {
                            comp: m.comp,
                            origin: m.origin,
                            expr: m.subject,
                            proj,
                            for_lists: m.for_lists.clone(),
                            fn_env: m.fn_env.clone(),
                            matched_env: m.parent.clone(),
                        });
                    } else if visited.insert(MediaTraceVisited::Matched(*case_id, proj.clone()))
                        && let Some(Some(subject)) = self.matched.get(*case_id)
                    {
                        work.push(WorkItem {
                            comp: cur_comp,
                            origin,
                            expr: subject,
                            proj,
                            for_lists: cur_for_lists,
                            fn_env,
                            matched_env,
                        });
                    }
                }
                ExprKind::Read(Read::Mutation(mut_idx)) => {
                    if visited.insert(MediaTraceVisited::Mutation(*mut_idx, proj.clone()))
                        && let Some(body_indices) = tables.mutation_bodies.get(mut_idx)
                    {
                        for &body_idx in body_indices {
                            if !self.meter.charge(1) {
                                return;
                            }
                            if let Some(checked) = self.bodies.get(body_idx).and_then(|b| b.checked.as_deref())
                                && let Some(answer) = &checked.answer
                            {
                                work.push(WorkItem {
                                    comp: self.root,
                                    origin: MediaTraceOrigin::SendBody(body_idx),
                                    expr: answer,
                                    proj: proj.clone(),
                                    for_lists: Vec::new(),
                                    fn_env: None,
                                    matched_env: None,
                                });
                            }
                        }
                    }
                }
                ExprKind::Read(Read::Let(local_idx) | Read::Parameter(local_idx))
                    if matches!(origin, MediaTraceOrigin::SendBody(_)) =>
                {
                    let MediaTraceOrigin::SendBody(body_idx) = origin else {
                        continue;
                    };
                    if visited.insert(MediaTraceVisited::SendLet(body_idx, *local_idx, proj.clone()))
                        && let Some(checked) = self.bodies.get(body_idx).and_then(|b| b.checked.as_deref())
                    {
                        // In a `send server` body (`StepsDecl`), both parameters
                        // (`0..checked.parameters`) and `let`/awaited locals are
                        // addressed via `Read::Parameter(local_idx)`.
                        if *local_idx < checked.parameters
                            && let Some(args) = tables.send_arg_exprs.get(&(body_idx, *local_idx))
                        {
                            for (caller_comp, caller_origin, arg_expr, caller_lists) in args {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                work.push(WorkItem {
                                    comp: *caller_comp,
                                    origin: *caller_origin,
                                    expr: arg_expr,
                                    proj: proj.clone(),
                                    for_lists: caller_lists.clone(),
                                    fn_env: None,
                                    matched_env: None,
                                });
                            }
                        }
                        if let Some(values) = tables.send_lets.get(&(body_idx, *local_idx)) {
                            for &value in values {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                work.push(WorkItem {
                                    comp: self.root,
                                    origin,
                                    expr: value,
                                    proj: proj.clone(),
                                    for_lists: Vec::new(),
                                    fn_env: None,
                                    matched_env: None,
                                });
                            }
                        }
                        for (mut_idx, waits) in checked.awaited.iter().enumerate() {
                            if !self.meter.charge(1) {
                                return;
                            }
                            if waits.local != *local_idx {
                                continue;
                            }
                            if let Some(asset) = &waits.media_asset {
                                self.collect_media_asset_steps(asset, &proj, found);
                            } else if let Some(sends) = tables.send_into_by_body_mut.get(&(body_idx, mut_idx)) {
                                for &(ext_id, arguments) in sends {
                                    if !self.meter.charge(1) {
                                        return;
                                    }
                                    for arg in arguments {
                                        if !self.meter.charge(1) {
                                            return;
                                        }
                                        work.push(WorkItem {
                                            comp: self.root,
                                            origin,
                                            expr: &arg.value,
                                            proj: Vec::new(),
                                            for_lists: Vec::new(),
                                            fn_env: None,
                                            matched_env: None,
                                        });
                                    }
                                    if let Some(&callee_body_idx) = tables.body_by_extern.get(&ext_id)
                                        && visited.insert(MediaTraceVisited::SendBodyAnswer(
                                            callee_body_idx,
                                            proj.clone(),
                                        ))
                                        && let Some(callee_checked) = self
                                            .bodies
                                            .get(callee_body_idx)
                                            .and_then(|b| b.checked.as_deref())
                                        && let Some(answer) = &callee_checked.answer
                                    {
                                        work.push(WorkItem {
                                            comp: self.root,
                                            origin: MediaTraceOrigin::SendBody(callee_body_idx),
                                            expr: answer,
                                            proj: proj.clone(),
                                            for_lists: Vec::new(),
                                            fn_env: None,
                                            matched_env: None,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                ExprKind::Read(Read::Let(local_idx)) => {
                    if let MediaTraceOrigin::Action(action_idx) = origin
                        && visited.insert(MediaTraceVisited::ActionLet(cur_comp, action_idx, *local_idx, proj.clone()))
                        && let Some(values) = tables.action_lets.get(&(cur_comp, action_idx, *local_idx))
                    {
                        for &value in values {
                            if !self.meter.charge(1) {
                                return;
                            }
                            work.push(WorkItem {
                                comp: cur_comp,
                                origin,
                                expr: value,
                                proj: proj.clone(),
                                for_lists: Vec::new(),
                                fn_env: None,
                                matched_env: None,
                            });
                        }
                    }
                }
                ExprKind::Read(Read::Parameter(param_idx)) => match origin {
                    MediaTraceOrigin::View => {
                        if param_idx % 2 == 0
                            && let Some(&list_expr) = cur_for_lists.get(*param_idx / 2)
                        {
                            work.push(WorkItem {
                                comp: cur_comp,
                                origin: MediaTraceOrigin::View,
                                expr: list_expr,
                                proj,
                                for_lists: cur_for_lists,
                                fn_env: None,
                                matched_env: None,
                            });
                        }
                    }
                    MediaTraceOrigin::Action(action_idx) => {
                        if visited.insert(MediaTraceVisited::ActionParam(cur_comp, action_idx, *param_idx, proj.clone()))
                            && let Some(args) = tables.action_arg_exprs.get(&(cur_comp, action_idx, *param_idx))
                        {
                            for (caller_comp, caller_origin, arg_expr, caller_lists) in args {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                work.push(WorkItem {
                                    comp: *caller_comp,
                                    origin: *caller_origin,
                                    expr: arg_expr,
                                    proj: proj.clone(),
                                    for_lists: caller_lists.clone(),
                                    fn_env: None,
                                    matched_env: None,
                                });
                            }
                        }
                    }
                    MediaTraceOrigin::Function(_) => {
                        if let Some(env) = fn_env
                            && let Some(Some(arg_expr)) = env.args.get(*param_idx)
                        {
                            work.push(WorkItem {
                                comp: env.comp,
                                origin: env.caller_origin,
                                expr: arg_expr,
                                proj,
                                for_lists: env.caller_for_lists.clone(),
                                fn_env: env.caller_fn_env.clone(),
                                matched_env: env.caller_matched_env.clone(),
                            });
                        }
                    }
                    MediaTraceOrigin::SendBody(_) => {}
                },
                ExprKind::Field { of, field } => match field {
                    Field::Shape { shape, index } => {
                        if proj.len() < MAX_EMIT_DEPTH {
                            proj.push((shape.0, *index));
                            work.push(WorkItem {
                                comp: cur_comp,
                                origin,
                                expr: of,
                                proj,
                                for_lists: cur_for_lists,
                                fn_env,
                                matched_env,
                            });
                        }
                    }
                    Field::Entry(crate::checked::EntryField::Param { at, .. }) => {
                        for &(route_idx, param_pos) in at {
                            if !self.meter.charge(1) {
                                return;
                            }
                            let pos = usize::from(param_pos);
                            if visited.insert(MediaTraceVisited::RouteParam(route_idx, pos, proj.clone()))
                                && let Some(sites) = tables.route_param_exprs.get(&(route_idx, pos))
                            {
                                for (caller_comp, caller_origin, val_expr, caller_lists) in sites {
                                    if !self.meter.charge(1) {
                                        return;
                                    }
                                    work.push(WorkItem {
                                        comp: *caller_comp,
                                        origin: *caller_origin,
                                        expr: val_expr,
                                        proj: proj.clone(),
                                        for_lists: caller_lists.clone(),
                                        fn_env: None,
                                        matched_env: None,
                                    });
                                }
                            }
                        }
                    }
                    Field::Entry(_) => {}
                },
                ExprKind::Call(Call::Shape { shape, spread, fields }) => {
                    if let Some((proj_shape, field_idx)) = proj.pop() {
                        if proj_shape == shape.0
                            && let Some(field) = fields.get(field_idx)
                        {
                            match field {
                                crate::checked::ShapeField::Explicit(expr) => {
                                    work.push(WorkItem {
                                        comp: cur_comp,
                                        origin,
                                        expr,
                                        proj,
                                        for_lists: cur_for_lists,
                                        fn_env,
                                        matched_env,
                                    });
                                }
                                crate::checked::ShapeField::Copied { src_shape, src_index, .. } => {
                                    if let Some(base) = spread.as_deref()
                                        && proj.len() < MAX_EMIT_DEPTH
                                    {
                                        proj.push((src_shape.0, *src_index));
                                        work.push(WorkItem {
                                            comp: cur_comp,
                                            origin,
                                            expr: base,
                                            proj,
                                            for_lists: cur_for_lists,
                                            fn_env,
                                            matched_env,
                                        });
                                    }
                                }
                            }
                        }
                    } else {
                        if let Some(base) = spread.as_deref() {
                            if !self.meter.charge(1) {
                                return;
                            }
                            work.push(WorkItem {
                                comp: cur_comp,
                                origin,
                                expr: base,
                                proj: Vec::new(),
                                for_lists: cur_for_lists.clone(),
                                fn_env: fn_env.clone(),
                                matched_env: matched_env.clone(),
                            });
                        }
                        for field in fields {
                            if let crate::checked::ShapeField::Explicit(expr) = field {
                                if !self.meter.charge(1) {
                                    return;
                                }
                                work.push(WorkItem {
                                    comp: cur_comp,
                                    origin,
                                    expr,
                                    proj: Vec::new(),
                                    for_lists: cur_for_lists.clone(),
                                    fn_env: fn_env.clone(),
                                    matched_env: matched_env.clone(),
                                });
                            }
                        }
                    }
                }
                ExprKind::Call(Call::Function { function, arguments }) => {
                    let cur_depth = fn_env.as_deref().map_or(0, |e| e.depth);
                    let mut in_cycle = false;
                    let mut env_cursor = fn_env.as_deref();
                    while let Some(e) = env_cursor {
                        if !self.meter.charge(1) {
                            return;
                        }
                        if e.function == function.0 {
                            in_cycle = true;
                            break;
                        }
                        env_cursor = e.caller_fn_env.as_deref();
                    }
                    if !in_cycle
                        && cur_depth < MAX_EVAL_DEPTH
                        && let Some(func) = self.functions.get(function.0)
                        && let Some(body) = &func.body
                    {
                        let param_count = func.signature.parameters.len();
                        if !self.meter.charge(param_count.max(1)) {
                            return;
                        }
                        let mut bound: Vec<Option<&'b Expr>> = vec![None; param_count];
                        for arg in arguments {
                            if !self.meter.charge(1) {
                                return;
                            }
                            let crate::checked::To::Parameter(slot) = arg.to;
                            if let Some(cell) = bound.get_mut(slot) {
                                *cell = Some(&arg.value);
                            }
                        }
                        let next_env = std::rc::Rc::new(FnEnv {
                            function: function.0,
                            comp: cur_comp,
                            caller_origin: origin,
                            caller_for_lists: cur_for_lists,
                            caller_fn_env: fn_env,
                            caller_matched_env: matched_env,
                            args: bound,
                            depth: cur_depth.saturating_add(1),
                        });
                        work.push(WorkItem {
                            comp: cur_comp,
                            origin: MediaTraceOrigin::Function(function.0),
                            expr: body,
                            proj,
                            for_lists: Vec::new(),
                            fn_env: Some(next_env),
                            matched_env: None,
                        });
                    } else {
                        for arg in arguments {
                            if !self.meter.charge(1) {
                                return;
                            }
                            work.push(WorkItem {
                                comp: cur_comp,
                                origin,
                                expr: &arg.value,
                                proj: Vec::new(),
                                for_lists: cur_for_lists.clone(),
                                fn_env: fn_env.clone(),
                                matched_env: matched_env.clone(),
                            });
                        }
                    }
                }
                ExprKind::Call(Call::BuiltinMap { list, item_id, body }) => {
                    let cur_depth = matched_env.as_deref().map_or(0, |m| m.depth);
                    if cur_depth < MAX_EVAL_DEPTH {
                        let next_matched = std::rc::Rc::new(MatchedEnv {
                            case_id: *item_id,
                            comp: cur_comp,
                            origin,
                            subject: list.as_ref(),
                            for_lists: cur_for_lists.clone(),
                            fn_env: fn_env.clone(),
                            parent: matched_env,
                            depth: cur_depth.saturating_add(1),
                        });
                        work.push(WorkItem {
                            comp: cur_comp,
                            origin,
                            expr: body,
                            proj,
                            for_lists: cur_for_lists,
                            fn_env,
                            matched_env: Some(next_matched),
                        });
                    }
                }
                ExprKind::Call(
                    Call::BuiltinFilter { list, .. }
                    | Call::BuiltinFind { list, .. }
                    | Call::BuiltinRemove { list, .. }
                    | Call::BuiltinAppend { list, .. }
                    | Call::BuiltinToggle { list, .. }
                    | Call::BuiltinSortBy { list, .. },
                ) => {
                    work.push(WorkItem {
                        comp: cur_comp,
                        origin,
                        expr: list,
                        proj,
                        for_lists: cur_for_lists,
                        fn_env,
                        matched_env,
                    });
                }
                ExprKind::List(items) => {
                    for item_expr in items {
                        if !self.meter.charge(1) {
                            return;
                        }
                        work.push(WorkItem {
                            comp: cur_comp,
                            origin,
                            expr: item_expr,
                            proj: proj.clone(),
                            for_lists: cur_for_lists.clone(),
                            fn_env: fn_env.clone(),
                            matched_env: matched_env.clone(),
                        });
                    }
                }
                ExprKind::Unwrap(of) | ExprKind::As(of) | ExprKind::Index { of, .. } => {
                    work.push(WorkItem {
                        comp: cur_comp,
                        origin,
                        expr: of,
                        proj,
                        for_lists: cur_for_lists,
                        fn_env,
                        matched_env,
                    });
                }
                ExprKind::If { then, otherwise, .. } => {
                    work.push(WorkItem {
                        comp: cur_comp,
                        origin,
                        expr: then,
                        proj: proj.clone(),
                        for_lists: cur_for_lists.clone(),
                        fn_env: fn_env.clone(),
                        matched_env: matched_env.clone(),
                    });
                    work.push(WorkItem {
                        comp: cur_comp,
                        origin,
                        expr: otherwise,
                        proj,
                        for_lists: cur_for_lists,
                        fn_env,
                        matched_env,
                    });
                }
                ExprKind::Match { value, cases } => {
                    let cur_depth = matched_env.as_deref().map_or(0, |m| m.depth);
                    for case in cases {
                        if !self.meter.charge(1) {
                            return;
                        }
                        let case_matched = if let Some(id) = case.declares
                            && cur_depth < MAX_EVAL_DEPTH
                        {
                            Some(std::rc::Rc::new(MatchedEnv {
                                case_id: id,
                                comp: cur_comp,
                                origin,
                                subject: value.as_ref(),
                                for_lists: cur_for_lists.clone(),
                                fn_env: fn_env.clone(),
                                parent: matched_env.clone(),
                                depth: cur_depth.saturating_add(1),
                            }))
                        } else {
                            matched_env.clone()
                        };
                        work.push(WorkItem {
                            comp: cur_comp,
                            origin,
                            expr: &case.value,
                            proj: proj.clone(),
                            for_lists: cur_for_lists.clone(),
                            fn_env: fn_env.clone(),
                            matched_env: case_matched,
                        });
                    }
                }
                ExprKind::Binary { operator: Operator::Otherwise, left, right } => {
                    work.push(WorkItem {
                        comp: cur_comp,
                        origin,
                        expr: left,
                        proj: proj.clone(),
                        for_lists: cur_for_lists.clone(),
                        fn_env: fn_env.clone(),
                        matched_env: matched_env.clone(),
                    });
                    work.push(WorkItem {
                        comp: cur_comp,
                        origin,
                        expr: right,
                        proj,
                        for_lists: cur_for_lists,
                        fn_env,
                        matched_env,
                    });
                }
                ExprKind::Binary { operator: Operator::Add, left, right } => {
                    work.push(WorkItem {
                        comp: cur_comp,
                        origin,
                        expr: left,
                        proj: Vec::new(),
                        for_lists: cur_for_lists.clone(),
                        fn_env: fn_env.clone(),
                        matched_env: matched_env.clone(),
                    });
                    work.push(WorkItem {
                        comp: cur_comp,
                        origin,
                        expr: right,
                        proj: Vec::new(),
                        for_lists: cur_for_lists,
                        fn_env,
                        matched_env,
                    });
                }
                ExprKind::Template(parts) => {
                    for part in parts {
                        if !self.meter.charge(1) {
                            return;
                        }
                        if let Part::Value(v) = part {
                            work.push(WorkItem {
                                comp: cur_comp,
                                origin,
                                expr: v,
                                proj: Vec::new(),
                                for_lists: cur_for_lists.clone(),
                                fn_env: fn_env.clone(),
                                matched_env: matched_env.clone(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
    }
    fn eval_binary(&self, op: Operator, lhs: MediaValue, rhs: MediaValue, file: usize, span: Span) -> Result<MediaValue, EvalError> {
        match op {
            Operator::And => match (lhs, rhs) {
                (MediaValue::Bool(a), MediaValue::Bool(b)) => Ok(MediaValue::Bool(a && b)),
                _ => Err(self.unsupported(file, span, "value")),
            },
            Operator::Or => match (lhs, rhs) {
                (MediaValue::Bool(a), MediaValue::Bool(b)) => Ok(MediaValue::Bool(a || b)),
                _ => Err(self.unsupported(file, span, "value")),
            },
            Operator::Equal => Ok(MediaValue::Bool(self.values_equal(&lhs, &rhs)?)),
            Operator::NotEqual => Ok(MediaValue::Bool(!self.values_equal(&lhs, &rhs)?)),
            Operator::Add => match (lhs, rhs) {
                (MediaValue::Number(a), MediaValue::Number(b)) => Ok(MediaValue::Number(a + b)),
                (MediaValue::Text { value: a, .. }, MediaValue::Text { value: b, .. }) => {
                    if !self.meter.charge(a.len().saturating_add(b.len()).max(1)) {
                        return Err(EvalError::Refused);
                    }
                    Ok(MediaValue::Text { value: format!("{a}{b}"), media_step: None })
                }
                _ => Err(self.unsupported(file, span, "value")),
            },
            Operator::Subtract => match (lhs, rhs) {
                (MediaValue::Number(a), MediaValue::Number(b)) => Ok(MediaValue::Number(a - b)),
                _ => Err(self.unsupported(file, span, "value")),
            },
            Operator::Multiply => match (lhs, rhs) {
                (MediaValue::Number(a), MediaValue::Number(b)) => Ok(MediaValue::Number(a * b)),
                _ => Err(self.unsupported(file, span, "value")),
            },
            Operator::Divide => match (lhs, rhs) {
                (MediaValue::Number(a), MediaValue::Number(b)) if b != 0.0 => Ok(MediaValue::Number(a / b)),
                _ => Err(self.unsupported(file, span, "value")),
            },
            Operator::Remainder => match (lhs, rhs) {
                (MediaValue::Number(a), MediaValue::Number(b)) if b != 0.0 => Ok(MediaValue::Number(a % b)),
                _ => Err(self.unsupported(file, span, "value")),
            },
            Operator::Less => compare_numbers(&lhs, &rhs, |a, b| a < b).ok_or_else(|| self.unsupported(file, span, "value")),
            Operator::AtMost => compare_numbers(&lhs, &rhs, |a, b| a <= b).ok_or_else(|| self.unsupported(file, span, "value")),
            Operator::Greater => compare_numbers(&lhs, &rhs, |a, b| a > b).ok_or_else(|| self.unsupported(file, span, "value")),
            Operator::AtLeast => compare_numbers(&lhs, &rhs, |a, b| a >= b).ok_or_else(|| self.unsupported(file, span, "value")),
            Operator::Otherwise => Ok(match lhs {
                MediaValue::None => rhs,
                MediaValue::Some(inner) => *inner,
                other => other,
            }),
        }
    }

    fn values_equal(&self, lhs: &MediaValue, rhs: &MediaValue) -> Result<bool, EvalError> {
        let mut work = vec![(lhs, rhs)];
        while let Some((lhs, rhs)) = work.pop() {
            if !self.meter.charge(1) {
                return Err(EvalError::Refused);
            }
            match (lhs, rhs) {
                (MediaValue::Text { value: a, .. }, MediaValue::Text { value: b, .. }) => {
                    if !self.meter.charge(a.len().min(b.len())) {
                        return Err(EvalError::Refused);
                    }
                    if a != b {
                        return Ok(false);
                    }
                }
                (MediaValue::Number(a), MediaValue::Number(b)) => {
                    if a != b {
                        return Ok(false);
                    }
                }
                (MediaValue::Bool(a), MediaValue::Bool(b)) => {
                    if a != b {
                        return Ok(false);
                    }
                }
                (MediaValue::None, MediaValue::None) => {}
                (MediaValue::Some(a), MediaValue::Some(b)) => work.push((a, b)),
                (MediaValue::Enum { of: oa, value: va, word: wa }, MediaValue::Enum { of: ob, value: vb, word: wb }) => {
                    if oa == ob {
                        if va != vb {
                            return Ok(false);
                        }
                    } else {
                        if !self.meter.charge(wa.len().min(wb.len())) {
                            return Err(EvalError::Refused);
                        }
                        if wa != wb {
                            return Ok(false);
                        }
                    }
                }
                (MediaValue::List(a), MediaValue::List(b)) => {
                    if a.len() != b.len() {
                        return Ok(false);
                    }
                    for pair in a.iter().zip(b.iter()) {
                        work.push(pair);
                    }
                }
                (MediaValue::Record { shape: sa, fields: fa }, MediaValue::Record { shape: sb, fields: fb }) => {
                    if sa != sb || fa.len() != fb.len() {
                        return Ok(false);
                    }
                    for pair in fa.iter().zip(fb.iter()) {
                        work.push(pair);
                    }
                }
                _ => return Ok(false),
            }
        }
        Ok(true)
    }
}

/// Lexical scope for syntax-level media prop pre-scanning.
#[derive(Clone, Copy)]
enum SynMediaScope {
    Component(usize),
    File(usize),
}

/// Maps the span of every `let` syntax step inside a `source server` body to
/// its declared variable name so discovered `MediaStep`s carry author names.
fn collect_media_refresh_steps(
    steps: &[Step],
    media_read_name: &impl Fn(usize) -> Option<String>,
    out: &mut Vec<(Span, String)>,
) {
    for step in steps {
        match step {
            Step::Refresh { span, read } => {
                if let Some(name) = media_read_name(*read) {
                    out.push((*span, name));
                }
            }
            Step::If { then, otherwise, .. } => {
                collect_media_refresh_steps(then, media_read_name, out);
                if let Some(other) = otherwise {
                    collect_media_refresh_steps(other, media_read_name, out);
                }
            }
            Step::Match { cases, .. } => {
                for case in cases {
                    collect_media_refresh_steps(&case.steps, media_read_name, out);
                }
            }
            _ => {}
        }
    }
}

fn collect_let_names_into(meter: &Meter, steps: &[syn::Step], out: &mut HashMap<Span, String>) {
    for step in meter.each(steps) {
        match step {
            syn::Step::Let { span, name, .. } => {
                if !meter.charge(name.text.len().max(1)) {
                    return;
                }
                out.insert(*span, name.text.clone());
            }
            syn::Step::If { then, otherwise, .. } | syn::Step::IfCase { then, otherwise, .. } => {
                collect_let_names_into(meter, then, out);
                if meter.out() {
                    return;
                }
                if let Some(other) = otherwise {
                    collect_let_names_into(meter, &other.steps, out);
                }
            }
            syn::Step::Match { cases, .. } => {
                for case in meter.each(cases) {
                    collect_let_names_into(meter, &case.steps, out);
                    if meter.out() {
                        return;
                    }
                }
            }
            _ => {}
        }
        if meter.out() {
            return;
        }
    }
}

/// Sanitizes a finite-domain case label (such as an enum member word) into a
/// safe single key segment under `media/<resource>/<case>/...`.
fn sanitize_case_segment(word: &str) -> String {
    if !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return word.to_owned();
    }
    let cleaned: String = word
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' { ch } else { '_' })
        .collect();
    if cleaned.is_empty() {
        "case".to_owned()
    } else {
        cleaned
    }
}

/// Allocates a unique media step key prefix under `prefix` for `step_name`.
/// The first occurrence keeps `{prefix}/{step_name}` so existing keys stay
/// unchanged; repeated occurrences (such as two branches using the same `let`
/// name) receive a source-order `/2`, `/3`, ... suffix. Because Nux identifiers
/// cannot start with a digit, a numeric segment cannot collide with any child
/// `let` name.
fn allocate_media_key(used_keys: &mut HashMap<String, usize>, prefix: &str, step_name: &str) -> String {
    let base = format!("{prefix}/{step_name}");
    let count = used_keys.entry(base.clone()).or_insert(0);
    *count = count.saturating_add(1);
    if *count == 1 {
        base
    } else {
        format!("{base}/{count}")
    }
}

impl<'a> Checker<'a> {
    fn pattern_matches(&self, pattern: &Pattern, value: &MediaValue) -> bool {
        match pattern {
            Pattern::None | Pattern::NotGiven => matches!(value, MediaValue::None),
            Pattern::Else => true,
            Pattern::Enum { of, values } => match value {
                MediaValue::Enum { of: val_of, value: pos, word } => {
                    if val_of == of {
                        values.contains(pos)
                    } else {
                        self.member_of(*of, word).is_some_and(|mapped| values.contains(&mapped))
                    }
                }
                MediaValue::Text { value: word, .. } => {
                    self.member_of(*of, word).is_some_and(|mapped| values.contains(&mapped))
                }
                _ => false,
            },
            Pattern::Text(values) => match value {
                MediaValue::Text { value: text, .. } => values.iter().any(|candidate| candidate == text),
                _ => false,
            },
            Pattern::Number(values) => match value {
                MediaValue::Number(num) => values.iter().any(|candidate| candidate == num),
                _ => false,
            },
            Pattern::TaggedVariant { .. } => false,
        }
    }
}

fn compare_numbers(lhs: &MediaValue, rhs: &MediaValue, cmp: impl FnOnce(f64, f64) -> bool) -> Option<MediaValue> {
    match (lhs, rhs) {
        (MediaValue::Number(a), MediaValue::Number(b)) => Some(MediaValue::Bool(cmp(*a, *b))),
        _ => None,
    }
}

/// Formats `media` summary rows as `nux check` prints them.
pub fn format_media_summary(rows: &[MediaSummaryRow]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let owner_width = rows.iter().map(|row| row.owner.len()).max().unwrap_or(0);
    let subject_width = rows.iter().map(|row| row.subject.len()).max().unwrap_or(0);
    let mut out = String::from("media\n");
    for row in rows {
        let noun = if row.pictures == 1 { "picture" } else { "pictures" };
        let detail = match row.when {
            MediaWhen::Asset => format!("{} {noun}", row.pictures),
            MediaWhen::Request => format!("{} {noun} each send", row.pictures),
        };
        out.push_str(&format!(
            "  {:<owner_width$}  {:<subject_width$}  {:<7}  {detail}\n",
            row.owner,
            row.subject,
            row.when.word(),
        ));
    }
    out
}
