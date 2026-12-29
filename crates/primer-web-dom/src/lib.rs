//! AOT Primer-to-Web DOM compiler (`primer-web-dom`).
//!
//! Compiles a decoded [`primer_plan::Plan`] (`PRMP`) into a self-contained
//! [`WebDomBundle`] consisting of:
//! - `module_js`: one import-map-independent, self-registering ES factory
//!   module (`createBundle(rt)`) with zero bare `@nuxie/*` specifier imports
//! - `styles_css`: deduplicated stylesheet (`light-dark()`, `rem`,
//!   `env(safe-area-inset-*)`, `:active`, `:checked`, `:disabled`,
//!   `::placeholder`, `@keyframes`, and CSS `transition` / `linear()` spring
//!   fallback; zero packaged `@font-face` rules)
//! - `manifest`: structured metadata reporting whether any lazy WASM
//!   `<canvas>` islands are required (`needs_wasm_islands`), routes, assets,
//!   packaged fonts, and declared entry events (`declaredEntryEvents`).
//!
//! Pure-DOM Experiences ship **zero bytes of WebAssembly**.

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

mod emit_css;
mod emit_expr;
mod emit_view;
mod json;
mod keys;

use std::collections::{BTreeMap, BTreeSet};
use core::fmt::{self, Write as _};

use primer_plan::{
    AnsweredBy, Builtin, Detent, FollowRef, Instr, IslandRow, Mode, On, Place, Plan, Presentation,
    Provides, RowId, SceneAsset, Schedule, Swipe, SwipeMode, Tables, TimingCurve, TimingHalf,
    TypeId, TypeKind, decode_plan,
};

use crate::emit_css::{CssEmitter, packaged_font_family};
use crate::emit_expr::{BodyScope, EmitCtx, emit_action_body, emit_expr, emit_rules_tables, emit_value};
use crate::emit_view::{
    ViewManifestCollector, emit_components, emit_fill_expr, validate_supported_view_handlers,
};
use crate::json::{js_number, js_string};
pub use crate::emit_css::sample_spring_linear_css;

/// Optional source attribution metadata stamped onto one compiled DOM element
/// or library widget root when passed via [`CompileOptions::element_sources`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementSourceAttr {
    /// Relative source location, e.g. `"main.pr:42"` or `"tools/experiments/main.pr:42"`.
    pub src: String,
    /// Written Primer tag name, e.g. `"button"`, `"text"`, or `"ui-chart"`.
    pub tag: String,
    /// Optional declaring Primer component name, e.g. `"ExperimentCard"`.
    pub component: Option<String>,
}

/// Options controlling emitted web DOM bundle output.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompileOptions {
    /// Optional map of packaged asset path -> 64-char hex SHA-256 digest.
    /// Used to append a deterministic content-digest suffix to emitted
    /// `packaged_font_family` names so multiple Experiences embedded in the
    /// same document never collide in `document.fonts`.
    pub asset_digests: BTreeMap<String, String>,
    /// When `true`, embeds the full stylesheet string in `bundle.mjs`'s
    /// `export const stylesCss` binding (useful for standalone single-file JS
    /// callers that invoke `renderDocument()` without supplying external
    /// `bundle.css`).
    ///
    /// Defaults to `false` because [`WebDomBundle`] is served alongside
    /// `bundle.css`, avoiding duplicating the entire stylesheet inside
    /// `bundle.mjs` (`export const stylesCss = "";`).
    pub embed_styles_css: bool,
    /// When `true`, authorizes trusted host-only escape hatches (`hatch=`,
    /// `data-*`, and `[modules]` custom host module tags) when lowering a
    /// `PRMP` plan to Web DOM. Defaults to `false` (fail closed for untrusted
    /// customer Experiences and sandboxed Workspace Tools).
    pub allow_host_features: bool,
    /// When `true`, authorizes external-library host widget tags
    /// (`tag <name> host="..."` marked with `HOST_MODULE_KIND_LIBRARY_WIDGET`)
    /// and their typed props when lowering a `PRMP` plan to Web DOM,
    /// independently of [`Self::allow_host_features`]. Defaults to `false`.
    pub allow_library_widgets: bool,
    /// Optional map of `(component_id, element_ordinal_in_component)` (matching
    /// `primer_map::ElementKey`) to source attribution metadata. When present,
    /// emitted DOM elements and library widget roots receive `data-pr-src`,
    /// `data-pr-tag`, and (when present) `data-pr-component` independently of
    /// [`Self::allow_host_features`]. Defaults to empty (zero overhead).
    pub element_sources: BTreeMap<(u32, u32), ElementSourceAttr>,
}

/// Errors produced when decoding or compiling a `PRMP` plan to web DOM output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebDomError {
    Decode(String),
    Load(String),
    Emit(String),
    /// Plan uses valid Primer constructs outside `primer-web-dom`'s verified
    /// DOM + lazy `<canvas>` island subset and must fall back to the Slim WASM player.
    Unsupported(String),
}

impl fmt::Display for WebDomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WebDomError::Decode(msg) => write!(f, "failed to decode PRMP bytes: {msg}"),
            WebDomError::Load(msg) => write!(f, "failed to load PRMP plan: {msg}"),
            WebDomError::Emit(msg) => write!(f, "failed to emit web DOM bundle: {msg}"),
            WebDomError::Unsupported(msg) => {
                write!(f, "construct outside AOT web DOM subset: {msg}")
            }
        }
    }
}

impl std::error::Error for WebDomError {}

/// Metadata describing one lazy WASM `<canvas>` island discovered in a view.
#[derive(Clone, Debug, PartialEq)]
pub struct WasmIslandNode {
    pub id: String,
    pub kind: String,
    pub component: String,
    pub script: Option<String>,
    pub asset: Option<String>,
    pub width: Option<f32>,
    pub height: Option<f32>,
}

/// One packaged font referenced by the plan's views. Hosts verify font bytes
/// against the signed manifest and register `new FontFace(family, bytes)` at
/// runtime (zero `@font-face` rules are emitted in `stylesCss`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackagedFont {
    pub family: String,
    pub path: String,
}

/// Recursive Primer type descriptor covering every legal event parameter `Ty`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeclaredEntryType {
    Number,
    Boolean,
    Text,
    Duration,
    Moment,
    Enum { values: Vec<String> },
    Shape { fields: Vec<(String, DeclaredEntryType)> },
    List(Box<DeclaredEntryType>),
    Optional(Box<DeclaredEntryType>),
    Map {
        key: Box<DeclaredEntryType>,
        value: Box<DeclaredEntryType>,
    },
    TaggedEnum {
        variants: Vec<(String, Vec<(String, DeclaredEntryType)>)>,
    },
}

impl DeclaredEntryType {
    fn write_json(&self, out: &mut String, compact: bool) {
        let sep = if compact { "," } else { ", " };
        let kv = if compact { ":" } else { ": " };
        match self {
            DeclaredEntryType::Number => {
                let _ = write!(out, "{{\"kind\"{kv}\"number\"}}");
            }
            DeclaredEntryType::Boolean => {
                let _ = write!(out, "{{\"kind\"{kv}\"boolean\"}}");
            }
            DeclaredEntryType::Text => {
                let _ = write!(out, "{{\"kind\"{kv}\"text\"}}");
            }
            DeclaredEntryType::Duration => {
                let _ = write!(out, "{{\"kind\"{kv}\"duration\"}}");
            }
            DeclaredEntryType::Moment => {
                let _ = write!(out, "{{\"kind\"{kv}\"moment\"}}");
            }
            DeclaredEntryType::Enum { values } => {
                let _ = write!(out, "{{\"kind\"{kv}\"enum\"{sep}\"values\"{kv}[");
                for (i, v) in values.iter().enumerate() {
                    if i > 0 {
                        out.push_str(sep);
                    }
                    out.push_str(&js_string(v));
                }
                out.push_str("]}");
            }
            DeclaredEntryType::Shape { fields } => {
                let _ = write!(out, "{{\"kind\"{kv}\"shape\"{sep}\"fields\"{kv}[");
                for (i, (fname, fty)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push_str(sep);
                    }
                    let _ = write!(
                        out,
                        "{{\"name\"{kv}{}{sep}\"type\"{kv}",
                        js_string(fname)
                    );
                    fty.write_json(out, compact);
                    out.push('}');
                }
                out.push_str("]}");
            }
            DeclaredEntryType::List(inner) => {
                let _ = write!(out, "{{\"kind\"{kv}\"list\"{sep}\"element\"{kv}");
                inner.write_json(out, compact);
                out.push('}');
            }
            DeclaredEntryType::Optional(inner) => {
                let _ = write!(out, "{{\"kind\"{kv}\"optional\"{sep}\"inner\"{kv}");
                inner.write_json(out, compact);
                out.push('}');
            }
            DeclaredEntryType::Map { key, value } => {
                let _ = write!(out, "{{\"kind\"{kv}\"map\"{sep}\"key\"{kv}");
                key.write_json(out, compact);
                let _ = write!(out, "{sep}\"value\"{kv}");
                value.write_json(out, compact);
                out.push('}');
            }
            DeclaredEntryType::TaggedEnum { variants } => {
                let _ = write!(out, "{{\"kind\"{kv}\"tagged_enum\"{sep}\"variants\"{kv}[");
                for (vi, (vname, vfields)) in variants.iter().enumerate() {
                    if vi > 0 {
                        out.push_str(sep);
                    }
                    let _ = write!(
                        out,
                        "{{\"name\"{kv}{}{sep}\"fields\"{kv}[",
                        js_string(vname)
                    );
                    for (fi, (fname, fty)) in vfields.iter().enumerate() {
                        if fi > 0 {
                            out.push_str(sep);
                        }
                        let _ = write!(
                            out,
                            "{{\"name\"{kv}{}{sep}\"type\"{kv}",
                            js_string(fname)
                        );
                        fty.write_json(out, compact);
                        out.push('}');
                    }
                    out.push_str("]}");
                }
                out.push_str("]}");
            }
        }
    }
}

/// One declared parameter on a callable entry event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredEntryParam {
    pub name: String,
    pub ty: DeclaredEntryType,
    pub required: bool,
}

/// One callable client entry event declared by the compiled Experience.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredEntryEvent {
    pub name: String,
    pub params: Vec<DeclaredEntryParam>,
}

/// One host-settable `resource client` declared by the compiled Experience
/// (excluding runtime-owned `device` and `next ...` rows).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredResource {
    pub name: String,
    pub ty: DeclaredEntryType,
}

/// Answer schema for one client extern (`source client` or awaited `send client`)
/// declared by the compiled Experience, enabling standalone DOM hosts to
/// validate and convert JSON replies into Primer's positional tuple format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredExternAnswer {
    pub library: Option<String>,
    pub name: String,
    pub answer: DeclaredEntryType,
}

/// Structured manifest emitted alongside the compiled JS module and CSS.
#[derive(Clone, Debug, PartialEq)]
pub struct WebDomManifest {
    pub app: String,
    pub experience: String,
    pub version: u32,
    pub has_canvas_islands: bool,
    pub needs_wasm_islands: bool,
    pub wasm_island_nodes: Vec<WasmIslandNode>,
    pub routes: Vec<String>,
    pub has_web_surface: bool,
    pub web_entry_event: Option<String>,
    pub web_routes: Vec<String>,
    pub native_to_web_transitions: Vec<String>,
    pub assets: Vec<String>,
    pub packaged_fonts: Vec<PackagedFont>,
    pub declared_entry_events: Vec<DeclaredEntryEvent>,
    pub declared_resources: Vec<DeclaredResource>,
    pub declared_extern_answers: Vec<DeclaredExternAnswer>,
    pub declared_persisted_slots: BTreeMap<String, DeclaredEntryType>,
}

impl WebDomManifest {
    /// Serializes the manifest as stable JSON.
    pub fn to_json(&self) -> String {
        self.write_json_impl(false)
    }

    /// Serializes the manifest as compact single-line JSON (zero indentation
    /// or redundant whitespace) for embedding inside `bundle.mjs`.
    pub fn to_compact_json(&self) -> String {
        self.write_json_impl(true)
    }

    fn write_json_impl(&self, compact: bool) -> String {
        let sep = if compact { "," } else { ", " };
        let kv = if compact { ":" } else { ": " };
        let indent = if compact { "" } else { "  " };
        let nl = if compact { "" } else { "\n" };
        let field_sep = if compact { "," } else { ",\n" };

        let mut out = String::from("{");
        out.push_str(nl);
        let _ = write!(out, "{indent}\"app\"{kv}{}{field_sep}", js_string(&self.app));
        let _ = write!(out, "{indent}\"experience\"{kv}{}{field_sep}", js_string(&self.experience));
        let _ = write!(out, "{indent}\"version\"{kv}{}{field_sep}", self.version);
        let _ = write!(out, "{indent}\"hasCanvasIslands\"{kv}{}{field_sep}", self.has_canvas_islands);
        let _ = write!(out, "{indent}\"needsWasmIslands\"{kv}{}{field_sep}", self.needs_wasm_islands);

        let _ = write!(out, "{indent}\"wasmIslandNodes\"{kv}[");
        for (i, node) in self.wasm_island_nodes.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            let script = match &node.script {
                Some(s) => js_string(s),
                None => "null".to_owned(),
            };
            let asset = match &node.asset {
                Some(a) => js_string(a),
                None => "null".to_owned(),
            };
            let width = match node.width {
                Some(w) => js_number(f64::from(w)),
                None => "null".to_owned(),
            };
            let height = match node.height {
                Some(h) => js_number(f64::from(h)),
                None => "null".to_owned(),
            };
            let _ = write!(
                out,
                "{{\"id\"{kv}{}{sep}\"kind\"{kv}{}{sep}\"component\"{kv}{}{sep}\"script\"{kv}{script}{sep}\"asset\"{kv}{asset}{sep}\"width\"{kv}{width}{sep}\"height\"{kv}{height}}}",
                js_string(&node.id),
                js_string(&node.kind),
                js_string(&node.component),
            );
        }
        let _ = write!(out, "]{field_sep}");

        let _ = write!(out, "{indent}\"routes\"{kv}[");
        for (i, route) in self.routes.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            out.push_str(&js_string(route));
        }
        let _ = write!(out, "]{field_sep}");

        let _ = write!(out, "{indent}\"hasWebSurface\"{kv}{}{field_sep}", self.has_web_surface);
        let web_entry = match &self.web_entry_event {
            Some(name) => js_string(name),
            None => "null".to_owned(),
        };
        let _ = write!(out, "{indent}\"webEntryEvent\"{kv}{web_entry}{field_sep}");

        let _ = write!(out, "{indent}\"webRoutes\"{kv}[");
        for (i, route) in self.web_routes.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            out.push_str(&js_string(route));
        }
        let _ = write!(out, "]{field_sep}");

        let _ = write!(out, "{indent}\"nativeToWebTransitions\"{kv}[");
        for (i, route) in self.native_to_web_transitions.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            out.push_str(&js_string(route));
        }
        let _ = write!(out, "]{field_sep}");

        let _ = write!(out, "{indent}\"assets\"{kv}[");
        for (i, asset) in self.assets.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            out.push_str(&js_string(asset));
        }
        let _ = write!(out, "]{field_sep}");

        let _ = write!(out, "{indent}\"packagedFonts\"{kv}[");
        for (i, font) in self.packaged_fonts.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            let _ = write!(
                out,
                "{{\"family\"{kv}{}{sep}\"path\"{kv}{}}}",
                js_string(&font.family),
                js_string(&font.path),
            );
        }
        let _ = write!(out, "]{field_sep}");

        let _ = write!(out, "{indent}\"declaredEntryEvents\"{kv}[");
        for (i, ev) in self.declared_entry_events.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            let _ = write!(out, "{{\"name\"{kv}{}{sep}\"params\"{kv}[", js_string(&ev.name));
            for (p_idx, param) in ev.params.iter().enumerate() {
                if p_idx > 0 {
                    out.push_str(sep);
                }
                let _ = write!(out, "{{\"name\"{kv}{}{sep}\"type\"{kv}", js_string(&param.name));
                param.ty.write_json(&mut out, compact);
                let _ = write!(out, "{sep}\"required\"{kv}{}}}", param.required);
            }
            out.push_str("]}");
        }
        let _ = write!(out, "]{field_sep}");

        let _ = write!(out, "{indent}\"declaredResources\"{kv}[");
        for (i, res) in self.declared_resources.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            let _ = write!(out, "{{\"name\"{kv}{}{sep}\"type\"{kv}", js_string(&res.name));
            res.ty.write_json(&mut out, compact);
            out.push('}');
        }
        let _ = write!(out, "]{field_sep}");

        let _ = write!(out, "{indent}\"declaredExternAnswers\"{kv}[");
        for (i, ext) in self.declared_extern_answers.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            let lib_json = match &ext.library {
                Some(lib) => js_string(lib),
                None => "null".to_owned(),
            };
            let _ = write!(
                out,
                "{{\"library\"{kv}{lib_json}{sep}\"name\"{kv}{}{sep}\"answer\"{kv}",
                js_string(&ext.name),
            );
            ext.answer.write_json(&mut out, compact);
            out.push('}');
        }
        let _ = write!(out, "]{field_sep}");

        let _ = write!(out, "{indent}\"declaredPersistedSlots\"{kv}{{");
        for (i, (name, ty)) in self.declared_persisted_slots.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            let _ = write!(out, "{}{kv}", js_string(name));
            ty.write_json(&mut out, compact);
        }
        out.push('}');
        out.push_str(nl);
        out.push('}');
        out.push_str(nl);
        out
    }
}

/// Complete AOT web DOM build output for one Primer Experience.
#[derive(Clone, Debug, PartialEq)]
pub struct WebDomBundle {
    pub module_js: String,
    pub styles_css: String,
    pub manifest: WebDomManifest,
}

impl WebDomBundle {
    /// Writes `bundle.mjs`, `bundle.css`, and `manifest.json` into `out_dir`,
    /// creating the directory when missing.
    pub fn write_to(&self, out_dir: &std::path::Path) -> Result<(), WebDomError> {
        std::fs::create_dir_all(out_dir)
            .map_err(|e| WebDomError::Emit(format!("create {}: {e}", out_dir.display())))?;
        let js_path = out_dir.join("bundle.mjs");
        std::fs::write(&js_path, self.module_js.as_bytes())
            .map_err(|e| WebDomError::Emit(format!("write {}: {e}", js_path.display())))?;
        let css_path = out_dir.join("bundle.css");
        std::fs::write(&css_path, self.styles_css.as_bytes())
            .map_err(|e| WebDomError::Emit(format!("write {}: {e}", css_path.display())))?;
        let man_path = out_dir.join("manifest.json");
        std::fs::write(&man_path, self.manifest.to_json().as_bytes())
            .map_err(|e| WebDomError::Emit(format!("write {}: {e}", man_path.display())))?;
        Ok(())
    }
}

/// Builds an AOT [`Provides`] declaring every feature and extern referenced by
/// `tables` so standalone `PRMP` compilation succeeds for Experiences using
/// library reads/sends/features (such as `nux/store`).
pub fn aot_provides_for(tables: &Tables) -> Provides {
    let features: Vec<String> = tables
        .features
        .iter()
        .filter_map(|f| tables.string(f.name).map(str::to_owned))
        .collect();
    let externs: Vec<(String, primer_plan::Place)> = tables
        .externs
        .iter()
        .filter_map(|e| tables.string(e.name).map(|n| (n.to_owned(), e.place)))
        .collect();
    Provides::new(features).performing(externs)
}

/// Decodes raw `PRMP` bytes, verifies them via [`Plan::load`] using
/// [`aot_provides_for`], and compiles to a [`WebDomBundle`].
pub fn compile_prmp_bytes(bytes: &[u8]) -> Result<WebDomBundle, WebDomError> {
    compile_prmp_bytes_with_options(bytes, &CompileOptions::default())
}

/// Decodes raw `PRMP` bytes, verifies them via [`Plan::load`] using
/// [`aot_provides_for`], and compiles to a [`WebDomBundle`] with custom
/// [`CompileOptions`].
pub fn compile_prmp_bytes_with_options(
    bytes: &[u8],
    options: &CompileOptions,
) -> Result<WebDomBundle, WebDomError> {
    compile_prmp_bytes_inner(bytes, primer_plan::PlanLimits::mobile(), options)
}

/// Decodes raw `PRMP` bytes, verifies them via [`Plan::load_for_budget`] using
/// [`aot_provides_for`], and compiles to a [`WebDomBundle`].
pub fn compile_prmp_bytes_for_budget(
    bytes: &[u8],
    budget: primer_plan::AdmissionBudget,
) -> Result<WebDomBundle, WebDomError> {
    compile_prmp_bytes_for_budget_with_options(bytes, budget, &CompileOptions::default())
}

/// Decodes raw `PRMP` bytes, verifies them via [`Plan::load_for_budget`] using
/// [`aot_provides_for`], and compiles to a [`WebDomBundle`] with custom
/// [`CompileOptions`].
pub fn compile_prmp_bytes_for_budget_with_options(
    bytes: &[u8],
    budget: primer_plan::AdmissionBudget,
    options: &CompileOptions,
) -> Result<WebDomBundle, WebDomError> {
    compile_prmp_bytes_inner(bytes, primer_plan::PlanLimits::for_budget(budget), options)
}

/// Decodes raw `PRMP` bytes, verifies them via [`Plan::load_with_limits`] using
/// [`aot_provides_for`], and compiles to a [`WebDomBundle`].
pub fn compile_prmp_bytes_with_limits(
    bytes: &[u8],
    limits: primer_plan::PlanLimits,
) -> Result<WebDomBundle, WebDomError> {
    compile_prmp_bytes_inner(bytes, limits, &CompileOptions::default())
}

fn compile_prmp_bytes_inner(
    bytes: &[u8],
    limits: primer_plan::PlanLimits,
    options: &CompileOptions,
) -> Result<WebDomBundle, WebDomError> {
    let tables = decode_plan(bytes).map_err(|err| WebDomError::Decode(format!("{err:?}")))?;
    let provides = aot_provides_for(&tables);
    let plan = Plan::load_with_limits(tables, &provides, limits)
        .map_err(|err| WebDomError::Load(format!("{err:?}")))?;
    compile_plan_with_options(&plan, options)
}

/// Decodes raw `PRMP` bytes, verifies them against an explicit [`Provides`],
/// and compiles to a [`WebDomBundle`].
pub fn compile_prmp_bytes_with_provides(
    bytes: &[u8],
    provides: &Provides,
) -> Result<WebDomBundle, WebDomError> {
    let tables = decode_plan(bytes).map_err(|err| WebDomError::Decode(format!("{err:?}")))?;
    let plan = Plan::load(tables, provides)
        .map_err(|err| WebDomError::Load(format!("{err:?}")))?;
    compile_plan(&plan)
}

/// Compiles a verified [`primer_plan::Plan`] into a [`WebDomBundle`] with default options.
pub fn compile_plan(plan: &Plan) -> Result<WebDomBundle, WebDomError> {
    compile_plan_with_options(plan, &CompileOptions::default())
}

/// Validates that `tables` stays within `primer-web-dom`'s verified DOM and
/// lazy `<canvas>` island lowering subset. Plans using constructs that cannot
/// execute faithfully in AOT DOM fail closed with [`WebDomError::Unsupported`]
/// so the publish pipeline can emit a Phase 1 Slim WASM fallback descriptor.
fn validate_supported_dom_subset(
    tables: &Tables,
    options: &CompileOptions,
) -> Result<(), WebDomError> {
    if !options.allow_host_features {
        // Identify element indices that are library widgets (`HOST_MODULE_KIND_LIBRARY_WIDGET`),
        // which are admitted when `options.allow_library_widgets` is `true` while
        // `hatch=`, `data-*`, and `[modules]` custom tags remain strictly blocked.
        let mut library_widget_elements: std::collections::HashSet<usize> =
            std::collections::HashSet::new();
        if options.allow_library_widgets {
            for (el_idx, el) in tables.elements.iter().enumerate() {
                let start = el.objects.start as usize;
                let end = start.saturating_add(el.objects.len as usize);
                if let Some(objs) = tables.element_objects.get(start..end) {
                    let is_library_widget = objs.iter().any(|obj| {
                        if obj.kind != keys::TYPE_HOST_MODULE {
                            return false;
                        }
                        let c_start = obj.constants.start as usize;
                        let c_end = c_start.saturating_add(obj.constants.len as usize);
                        tables.constants.get(c_start..c_end).is_some_and(|consts| {
                            consts.iter().any(|c| {
                                c.property == keys::PROP_HOST_MODULE_KIND
                                    && c.value
                                        == primer_plan::EngineValue::Unsigned(
                                            keys::HOST_MODULE_KIND_LIBRARY_WIDGET,
                                        )
                            })
                        })
                    });
                    if is_library_widget {
                        library_widget_elements.insert(el_idx);
                    }
                }
            }
        }
        for (el_idx, el) in tables.elements.iter().enumerate() {
            let start = el.objects.start as usize;
            let end = start.saturating_add(el.objects.len as usize);
            let Some(objs) = tables.element_objects.get(start..end) else {
                continue;
            };
            let is_admitted_widget =
                options.allow_library_widgets && library_widget_elements.contains(&el_idx);
            for obj in objs {
                if obj.kind == keys::TYPE_HOST_MODULE && !is_admitted_widget {
                    return Err(WebDomError::Unsupported(
                        "custom host module tags require CompileOptions::allow_host_features"
                            .to_owned(),
                    ));
                }
                if obj.kind == keys::TYPE_DATA_ATTR {
                    let c_start = obj.constants.start as usize;
                    let c_end = c_start.saturating_add(obj.constants.len as usize);
                    let attr_name = tables
                        .constants
                        .get(c_start..c_end)
                        .and_then(|consts| {
                            consts.iter().find_map(|c| {
                                if c.property == keys::PROP_DATA_ATTR_NAME {
                                    if let primer_plan::EngineValue::Text(s_id) = c.value {
                                        return tables.string(s_id);
                                    }
                                }
                                None
                            })
                        })
                        .unwrap_or("");
                    if !is_admitted_widget || attr_name.starts_with("data-") {
                        return Err(WebDomError::Unsupported(
                            "data-* and host module attributes require CompileOptions::allow_host_features"
                                .to_owned(),
                        ));
                    }
                }
            }
        }
        for constant in &tables.constants {
            if constant.property == keys::PROP_HATCH_NAME {
                return Err(WebDomError::Unsupported(
                    "hatch= escape hatches require CompileOptions::allow_host_features".to_owned(),
                ));
            }
        }
    }

    if tables
        .follows
        .iter()
        .any(|f| !matches!(f.source, FollowRef::Presentation))
    {
        return Err(WebDomError::Unsupported(
            "follow animations (scroll/drag animation-timeline) are not supported in AOT web DOM"
                .to_owned(),
        ));
    }

    if !tables.motion_triggers.is_empty()
        || tables
            .code
            .iter()
            .any(|instr| matches!(instr, Instr::Fire { .. }))
    {
        return Err(WebDomError::Unsupported(
            "imperative state-machine triggers (fire) are not supported in AOT web DOM".to_owned(),
        ));
    }

    for island in &tables.islands {
        if !matches!(
            island.control_kind,
            IslandRow::CONTROL_INPUT
                | IslandRow::CONTROL_BUTTON
                | IslandRow::CONTROL_TOGGLE
                | IslandRow::CONTROL_SLIDER
                | IslandRow::CONTROL_SELECT
        ) {
            return Err(WebDomError::Unsupported(format!(
                "platform control kind {} is not supported in AOT web DOM",
                island.control_kind
            )));
        }
    }

    for instr in &tables.code {
        if let Instr::Call(num) = instr
            && Builtin::from_number(*num).is_none()
        {
            return Err(WebDomError::Unsupported(format!(
                "builtin function #{num} is not supported in AOT web DOM"
            )));
        }
    }

    if !tables.faces.is_empty() {
        return Err(WebDomError::Unsupported(
            "reactive packaged font face switching is not supported in AOT web DOM".to_owned(),
        ));
    }

    validate_supported_view_handlers(
        tables,
        options.allow_host_features,
        options.allow_library_widgets,
    )?;

    Ok(())
}

/// Compiles a verified [`primer_plan::Plan`] into a [`WebDomBundle`] with custom
/// [`CompileOptions`].
pub fn compile_plan_with_options(
    plan: &Plan,
    options: &CompileOptions,
) -> Result<WebDomBundle, WebDomError> {
    compile_plan_inner(plan, options)
}

const MAX_DECLARED_ENTRY_TYPE_DEPTH: usize = 32;
const MAX_DECLARED_ENTRY_TYPE_NODES: usize = 1024;

fn lower_declared_type(
    tables: &Tables,
    ty_id: TypeId,
    depth: usize,
    remaining_nodes: &mut usize,
) -> Result<DeclaredEntryType, WebDomError> {
    if depth >= MAX_DECLARED_ENTRY_TYPE_DEPTH {
        return Err(WebDomError::Unsupported(
            "declared entry event parameter type exceeds maximum nesting depth".to_owned(),
        ));
    }
    if *remaining_nodes == 0 {
        return Err(WebDomError::Unsupported(
            "declared entry event parameter schema exceeds maximum node budget".to_owned(),
        ));
    }
    *remaining_nodes -= 1;
    let Some(kind) = tables.types.get(ty_id.index()) else {
        return Err(WebDomError::Emit(format!(
            "missing type row #{} for declared entry event",
            ty_id.index()
        )));
    };
    let next_depth = depth.saturating_add(1);
    match kind {
        TypeKind::Number => Ok(DeclaredEntryType::Number),
        TypeKind::Boolean => Ok(DeclaredEntryType::Boolean),
        TypeKind::Text => Ok(DeclaredEntryType::Text),
        TypeKind::Duration => Ok(DeclaredEntryType::Duration),
        TypeKind::Moment => Ok(DeclaredEntryType::Moment),
        TypeKind::Enum { values } => {
            let mut names = Vec::new();
            for id in values.iter() {
                if let Some(row) = tables.enum_values.get(id.index()) {
                    names.push(tables.string(row.name).unwrap_or("").to_owned());
                }
            }
            Ok(DeclaredEntryType::Enum { values: names })
        }
        TypeKind::Shape { fields, .. } => {
            let mut out_fields = Vec::new();
            for id in fields.iter() {
                if let Some(row) = tables.fields.get(id.index()) {
                    let fname = tables.string(row.name).unwrap_or("").to_owned();
                    let fty = lower_declared_type(tables, row.ty, next_depth, remaining_nodes)?;
                    out_fields.push((fname, fty));
                }
            }
            Ok(DeclaredEntryType::Shape { fields: out_fields })
        }
        TypeKind::List(inner) => Ok(DeclaredEntryType::List(Box::new(lower_declared_type(
            tables,
            *inner,
            next_depth,
            remaining_nodes,
        )?))),
        TypeKind::Optional(inner) => Ok(DeclaredEntryType::Optional(Box::new(
            lower_declared_type(tables, *inner, next_depth, remaining_nodes)?,
        ))),
        TypeKind::Map { key, value } => Ok(DeclaredEntryType::Map {
            key: Box::new(lower_declared_type(
                tables,
                *key,
                next_depth,
                remaining_nodes,
            )?),
            value: Box::new(lower_declared_type(
                tables,
                *value,
                next_depth,
                remaining_nodes,
            )?),
        }),
        TypeKind::TaggedEnum { variants } => {
            let mut out_variants = Vec::new();
            for vid in variants.iter() {
                if let Some(vrow) = tables.variants.get(vid.index()) {
                    let vname = tables.string(vrow.name).unwrap_or("").to_owned();
                    let mut out_fields = Vec::new();
                    for fid in vrow.fields.iter() {
                        if let Some(frow) = tables.variant_fields.get(fid.index()) {
                            let fname = tables.string(frow.name).unwrap_or("").to_owned();
                            let fty = lower_declared_type(tables, frow.ty, next_depth, remaining_nodes)?;
                            out_fields.push((fname, fty));
                        }
                    }
                    out_variants.push((vname, out_fields));
                }
            }
            Ok(DeclaredEntryType::TaggedEnum { variants: out_variants })
        }
    }
}

fn collect_declared_entry_events(tables: &Tables) -> Result<Vec<DeclaredEntryEvent>, WebDomError> {
    let mut seen = BTreeSet::new();
    let mut events = Vec::new();
    let mut remaining_nodes = MAX_DECLARED_ENTRY_TYPE_NODES;
    let navigate_entry = tables.router.and_then(|router| router.navigate);
    for (entry_idx, entry) in tables.entries.iter().enumerate() {
        if navigate_entry.is_some_and(|nav| nav.index() == entry_idx) {
            continue;
        }
        if entry.starts != Place::Client {
            continue;
        }
        let On::Event(ev_id) = entry.on else {
            continue;
        };
        let Some(name) = tables.string(ev_id) else {
            continue;
        };
        if name.is_empty() || !seen.insert(name.to_owned()) {
            continue;
        }
        let hearing_names: &[String] = tables
            .hearings
            .iter()
            .find(|hearing| hearing.event == name)
            .map_or(&[], |hearing| hearing.values.as_slice());
        let mut params = Vec::new();
        if let Some(action) = tables.actions.get(entry.action.index())
            && let Some(TypeKind::Shape { fields, .. }) = tables.types.get(action.params.index())
        {
            for (pos, field_id) in fields.iter().enumerate() {
                if let Some(field) = tables.fields.get(field_id.index()) {
                    let param_name = hearing_names
                        .get(pos)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| tables.string(field.name).unwrap_or("").to_owned());
                    let required = !matches!(
                        tables.types.get(field.ty.index()),
                        Some(TypeKind::Optional(_))
                    );
                    let ty = lower_declared_type(tables, field.ty, 0, &mut remaining_nodes)?;
                    params.push(DeclaredEntryParam {
                        name: param_name,
                        ty,
                        required,
                    });
                }
            }
        }
        events.push(DeclaredEntryEvent {
            name: name.to_owned(),
            params,
        });
    }
    Ok(events)
}

fn collect_declared_resources(tables: &Tables) -> Result<Vec<DeclaredResource>, WebDomError> {
    let mut seen = BTreeSet::new();
    let mut resources = Vec::new();
    let mut remaining_nodes = MAX_DECLARED_ENTRY_TYPE_NODES;
    for r in &tables.resources {
        if r.from != Place::Client || !r.host_sets {
            continue;
        }
        let Some(name) = tables.string(r.name) else {
            continue;
        };
        if name.is_empty()
            || name == "device"
            || name.starts_with("next ")
            || !seen.insert(name.to_owned())
        {
            continue;
        }
        let ty = lower_declared_type(tables, r.ty, 0, &mut remaining_nodes)?;
        resources.push(DeclaredResource {
            name: name.to_owned(),
            ty,
        });
    }
    Ok(resources)
}

fn collect_declared_extern_answers(
    tables: &Tables,
) -> Result<Vec<DeclaredExternAnswer>, WebDomError> {
    let mut seen = BTreeSet::new();
    let mut answers = Vec::new();
    let mut remaining_nodes = MAX_DECLARED_ENTRY_TYPE_NODES;
    for ext in &tables.externs {
        if ext.place != Place::Client {
            continue;
        }
        let Some(answer_ty_id) = ext.answer else {
            continue;
        };
        let Some(name) = tables.string(ext.name) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let library = match ext.by {
            AnsweredBy::Library(lib_id) => tables.string(lib_id).map(str::to_owned),
            _ => None,
        };
        if !seen.insert((library.clone(), name.to_owned())) {
            continue;
        }
        let answer = lower_declared_type(tables, answer_ty_id, 0, &mut remaining_nodes)?;
        answers.push(DeclaredExternAnswer {
            library,
            name: name.to_owned(),
            answer,
        });
    }
    Ok(answers)
}

fn collect_declared_persisted_slots(
    tables: &Tables,
) -> Result<BTreeMap<String, DeclaredEntryType>, WebDomError> {
    let mut slots = BTreeMap::new();
    let mut remaining_nodes = MAX_DECLARED_ENTRY_TYPE_NODES;
    let router_slot = tables.router.map(|router| router.slot.index());
    for (idx, slot) in tables.slots.iter().enumerate() {
        if !slot.persist || router_slot == Some(idx) {
            continue;
        }
        let Some(name) = tables.string(slot.name) else {
            continue;
        };
        if name.is_empty() || slots.contains_key(name) {
            continue;
        }
        let ty = lower_declared_type(tables, slot.ty, 0, &mut remaining_nodes)?;
        slots.insert(name.to_owned(), ty);
    }
    Ok(slots)
}

fn normalize_asset_digests(
    raw: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, WebDomError> {
    let mut normalized = BTreeMap::new();
    for (path, digest) in raw {
        if path.is_empty() {
            return Err(WebDomError::Emit("asset digest path must not be empty".to_owned()));
        }
        let trimmed = digest.trim();
        if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(WebDomError::Emit(format!(
                "invalid SHA-256 digest for asset `{path}`: expected 64 hex characters"
            )));
        }
        normalized.insert(path.clone(), trimmed.to_ascii_lowercase());
    }
    Ok(normalized)
}

fn collect_packaged_fonts(
    tables: &Tables,
    asset_digests: &BTreeMap<String, String>,
) -> Vec<PackagedFont> {
    let mut seen = BTreeSet::new();
    let mut fonts = Vec::new();
    for asset in &tables.assets {
        if let SceneAsset::Font { path } = asset
            && !path.is_empty()
            && seen.insert(path.clone())
        {
            fonts.push(PackagedFont {
                family: packaged_font_family(path, asset_digests.get(path).map(String::as_str)),
                path: path.clone(),
            });
        }
    }
    fonts
}

fn compile_plan_inner(
    plan: &Plan,
    options: &CompileOptions,
) -> Result<WebDomBundle, WebDomError> {
    let tables = plan.tables();
    validate_supported_dom_subset(tables, options)?;
    let asset_digests = normalize_asset_digests(&options.asset_digests)?;
    let mut css = CssEmitter::with_asset_digests(asset_digests.clone());
    let mut collector = ViewManifestCollector::default();
    let mut emit_ctx = EmitCtx::with_max_value_size(plan.limits().max_value_size);

    let components_js = emit_components(
        tables,
        &mut css,
        &mut collector,
        &mut emit_ctx,
        &options.element_sources,
    );
    css.emit_motion_keyframes(tables);
    let styles_css = css.finish();

    let packaged_fonts = collect_packaged_fonts(tables, &asset_digests);
    for font in &packaged_fonts {
        collector.assets.insert(font.path.clone());
    }
    let declared_entry_events = collect_declared_entry_events(tables)?;
    let declared_resources = collect_declared_resources(tables)?;
    let declared_extern_answers = collect_declared_extern_answers(tables)?;
    let declared_persisted_slots = collect_declared_persisted_slots(tables)?;

    let routes: Vec<String> = if !tables.stack_routes.is_empty() {
        tables
            .stack_routes
            .iter()
            .map(|r| tables.string(r.name).unwrap_or("").to_owned())
            .collect()
    } else {
        tables
            .routes
            .iter()
            .map(|r| tables.string(r.name).unwrap_or("").to_owned())
            .collect()
    };

    let has_canvas_islands = !collector.wasm_island_nodes.is_empty();
    let has_web_surface = tables.has_web_surface();
    let web_entry_event = tables.web_entry_event().map(str::to_owned);
    let web_routes = tables
        .web_routes()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let native_to_web_transitions = tables
        .native_to_web_transitions()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let manifest = WebDomManifest {
        app: tables.string(tables.header.app).unwrap_or("").to_owned(),
        experience: tables.string(tables.header.experience).unwrap_or("").to_owned(),
        version: tables.header.version,
        has_canvas_islands,
        needs_wasm_islands: has_canvas_islands,
        wasm_island_nodes: collector.wasm_island_nodes,
        routes,
        has_web_surface,
        web_entry_event,
        web_routes,
        native_to_web_transitions,
        assets: collector.assets.into_iter().collect(),
        packaged_fonts,
        declared_entry_events,
        declared_resources,
        declared_extern_answers,
        declared_persisted_slots,
    };

    let module_js = assemble_module_js(tables, &components_js, &styles_css, &manifest, options, &mut emit_ctx);

    Ok(WebDomBundle {
        module_js,
        styles_css,
        manifest,
    })
}

fn assemble_module_js(
    tables: &Tables,
    components_js: &str,
    styles_css: &str,
    manifest: &WebDomManifest,
    options: &CompileOptions,
    ctx: &mut EmitCtx,
) -> String {
    let mut factory_body = String::new();

    let sig_sym = ctx.use_rt("sig");
    let uses_since_fact = tables
        .code
        .iter()
        .any(|instr| matches!(instr, primer_plan::Instr::SinceFact(_)));
    let uses_entry_presented = tables.code.iter().any(|instr| {
        matches!(instr, primer_plan::Instr::Router(primer_plan::RouterOp::EntryPresented))
    });

    // createExperience factory
    factory_body.push_str("  function createExperience(ctx) {\n");
    factory_body.push_str("    const { env, host, storage, now } = ctx;\n");
    let _ = writeln!(factory_body, "    const endedSig = {sig_sym}(false);");
    let _ = writeln!(factory_body, "    const hereSig = {sig_sym}(true);");
    let _ = writeln!(factory_body, "    const clearSig = {sig_sym}(true);");
    if uses_entry_presented {
        let id_sym = ctx.use_rt("routerEntryId");
        let entries_sym = ctx.use_rt("routerEntries");
        let _ = writeln!(factory_body, "    const settledEntries = {sig_sym}(new Set());");
        if let Some(router) = tables.router {
            let r_slot = router.slot.index();
            let _ = writeln!(
                factory_body,
                "    const isEntryPresented = (entry, peek) => {{ const id = {id_sym}(entry); const settled = peek ? settledEntries.peek() : settledEntries(); const nav = peek ? slots[{r_slot}].peek() : slots[{r_slot}](); return settled.has(id) && {entries_sym}(nav).some((live) => {id_sym}(live) === id); }};"
            );
            let _ = writeln!(
                factory_body,
                "    const markEntryPresented = (entry) => {{ const id = {id_sym}(entry); const liveIds = new Set({entries_sym}(slots[{r_slot}].peek()).map((live) => {id_sym}(live))); if (!liveIds.has(id)) return; const cur = settledEntries.peek(); const next = new Set(); for (const prevId of cur) {{ if (liveIds.has(prevId)) next.add(prevId); }} next.add(id); if (next.size !== cur.size || !cur.has(id)) settledEntries.set(next); }};"
            );
        } else {
            factory_body.push_str("    const isEntryPresented = () => false;\n");
            factory_body.push_str("    const markEntryPresented = () => {};\n");
        }
    }
    factory_body.push_str("    const factTimes = new Map();\n");
    if uses_since_fact {
        let none_sym = ctx.use_rt("NONE");
        let some_sym = ctx.use_rt("some");
        let sub_sym = ctx.use_rt("sub");
        factory_body.push_str("    const sinceFact = (key) => {\n");
        factory_body.push_str("      const t = factTimes.get(key);\n");
        let _ = writeln!(factory_body, "      return t === undefined ? {none_sym} : {some_sym}({sub_sym}(now(), t));");
        factory_body.push_str("    };\n");
    }
    factory_body.push_str("    const exitExperience = () => {\n");
    factory_body.push_str("      endedSig.set(true);\n");
    if uses_entry_presented {
        factory_body.push_str("      settledEntries.set(new Set());\n");
    }
    if let Some(router) = tables.router {
        let r_slot = router.slot.index();
        let empty_sym = ctx.use_rt("routerEmpty");
        let _ = writeln!(factory_body, "      slots[{r_slot}].set({empty_sym}(slots[{r_slot}].peek()));");
    } else {
        factory_body.push_str("      presented.set([]);\n");
    }
    factory_body.push_str("      host.onExit?.();\n");
    factory_body.push_str("    };\n");
    factory_body.push_str("    const dismissExperience = (reason) => {\n");
    factory_body.push_str("      endedSig.set(true);\n");
    if uses_entry_presented {
        factory_body.push_str("      settledEntries.set(new Set());\n");
    }
    factory_body.push_str("      host.onDismiss?.(reason);\n");
    factory_body.push_str("    };\n");
    factory_body.push_str("    const answerRecord = (_val) => {\n");
    factory_body.push_str("      endedSig.set(true);\n");
    if uses_entry_presented {
        factory_body.push_str("      settledEntries.set(new Set());\n");
    }
    factory_body.push_str("    };\n\n");

    // Host facts & resources
    emit_known_signals(tables, ctx, &mut factory_body);

    // Root slots (with localStorage persistence for `persist` slots)
    emit_root_slots(tables, ctx, &mut factory_body);

    // Interleaved derives & reads
    emit_derives_and_reads(tables, ctx, &mut factory_body);

    // Mutations
    emit_mutations(tables, ctx, &mut factory_body);

    // Legacy non-router presented stack
    let _ = writeln!(factory_body, "  const presented = {sig_sym}([]);");
    factory_body.push_str("  let nextPresentedId = 1;\n");
    factory_body.push_str("  const presentRoute = (routeIdx, replace) => {\n");
    factory_body.push_str("    const cur = presented.peek();\n");
    factory_body.push_str("    const base = replace && cur.length > 0 ? cur.slice(0, -1) : cur;\n");
    factory_body.push_str("    presented.set([...base, { id: nextPresentedId++, route: routeIdx }]);\n");
    factory_body.push_str("  };\n");
    factory_body.push_str("  const popRoute = () => {\n");
    factory_body.push_str("    const cur = presented.peek();\n");
    factory_body.push_str("    if (cur.length > 0) presented.set(cur.slice(0, -1));\n");
    factory_body.push_str("  };\n\n");

    // Root actions
    emit_root_actions(tables, ctx, &mut factory_body);

    // Reactive tasks
    emit_tasks(tables, ctx, &mut factory_body);

    // Component builders (lexically scoped inside `createExperience` so they access `env`, `now`, `actions`)
    for line in components_js.lines() {
        factory_body.push_str("  ");
        factory_body.push_str(line);
        factory_body.push('\n');
    }
    factory_body.push('\n');

    // Root view mounting (router stack, legacy route stack, or direct root component)
    emit_root_view(tables, ctx, &mut factory_body);

    // Event entries & runtime inspection API
    emit_instance_api(tables, ctx, &mut factory_body);

    factory_body.push_str("  }\n\n");

    // Server-side HTML string renderer & inline-CSS document helper.
    let ssr_html_sym = ctx.use_rt("renderExperienceToHtml");
    let ssr_doc_sym = ctx.use_rt("renderExperienceDocument");
    let _ = writeln!(
        factory_body,
        "  function renderToHtml(options = {{}}) {{\n    return {ssr_html_sym}(createExperience, manifest, options);\n  }}\n"
    );
    let _ = writeln!(
        factory_body,
        "  function renderDocument(options = {{}}) {{\n    return {ssr_doc_sym}(createExperience, manifest, {{ css: stylesCss, ...options }});\n  }}\n"
    );
    factory_body.push_str(
        "  return { manifest, stylesCss, createExperience, renderToHtml, renderDocument };\n",
    );

    let mut out = String::new();
    let _ = writeln!(out, "export const manifest = {};", manifest.to_compact_json());
    if options.embed_styles_css {
        let _ = writeln!(out, "export const stylesCss = {};", js_string(styles_css));
    } else {
        out.push_str("export const stylesCss = \"\";\n");
    }

    let pool = ctx.emit_string_pool();
    if !pool.is_empty() {
        compact_js_lines(&mut out, &pool);
    }

    // Route & stack route metadata
    let mut route_tables = String::new();
    emit_route_tables(tables, &mut route_tables);
    if tables.router.is_some() {
        emit_route_push_helper(&mut route_tables);
    }
    compact_js_lines(&mut out, &route_tables);

    // Validation rules tables
    compact_js_lines(&mut out, &emit_rules_tables(tables));

    out.push_str("export function createBundle(rt) {\n");
    compact_js_lines(&mut out, &ctx.emit_rt_destructure());
    compact_js_lines(&mut out, &factory_body);
    out.push_str("}\nexport default createBundle;\n");
    out.push_str("{const __nuxReg=globalThis[Symbol.for(\"nux.web.dom.registry.v1\")];if(typeof __nuxReg===\"function\")__nuxReg(createBundle,typeof import.meta===\"object\"&&import.meta?import.meta.url:undefined);}\n");
    out
}

/// Strips redundant leading indentation and blank lines from emitted JS.
/// Safe because `primer-web-dom` never emits multi-line JS template literals
/// (all strings pass through `js_string`, which escapes `\n`, `\r`, U+2028, U+2029).
fn compact_js_lines(out: &mut String, text: &str) {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.push_str(trimmed);
        out.push('\n');
    }
}

fn emit_route_tables(tables: &Tables, out: &mut String) {
    out.push_str("const ROUTE_NAMES = [");
    let names: Vec<String> = if !tables.stack_routes.is_empty() {
        tables
            .stack_routes
            .iter()
            .map(|r| js_string(tables.string(r.name).unwrap_or("")))
            .collect()
    } else {
        tables
            .routes
            .iter()
            .map(|r| js_string(tables.string(r.name).unwrap_or("")))
            .collect()
    };
    out.push_str(&names.join(", "));
    out.push_str("];\n");

    out.push_str("const STACK_ROUTES = [\n");
    for sr in &tables.stack_routes {
        let name = tables.string(sr.name).unwrap_or("");
        let path = tables.string(sr.path).unwrap_or("/");
        let pres = sr.presentation.name();
        let parent = match sr.parent {
            Some(p) => p.index().to_string(),
            None => "null".to_owned(),
        };
        let fills: Vec<String> = sr.fills.iter().map(|f| f.to_string()).collect();
        let swipe = match sr.swipe {
            Swipe::Unsaid => "null".to_owned(),
            Swipe::None => "\"none\"".to_owned(),
            Swipe::Control { id, .. } => js_string(tables.string(id).unwrap_or("")),
        };
        let swipe_mode_prop = match sr.swipe {
            Swipe::Control { mode, .. }
                if matches!(sr.presentation, Presentation::Custom | Presentation::Fade) =>
            {
                let mode_str = match mode {
                    SwipeMode::ContentLeft => "content-left",
                    SwipeMode::EdgeLeft => "edge-left",
                    SwipeMode::Down => "down",
                };
                format!(", swipeMode: {}", js_string(mode_str))
            }
            _ => String::new(),
        };
        let timing_prop = match sr.timing {
            Some(pt) => format!(
                ", timing: {{ enter: {}, exit: {} }}",
                emit_timing_half_js(pt.enter),
                emit_timing_half_js(pt.exit),
            ),
            None => String::new(),
        };
        let pres_end_prop = match sr.presentationend {
            Some(act) => format!(", presentationEnd: {}", act.index()),
            None => String::new(),
        };
        let mut detents: Vec<String> = Vec::new();
        for did in sr.detents.iter() {
            if let Some(drow) = tables.detents.get(did.index()) {
                let dstr = match drow.detent {
                    Detent::Medium => "medium".to_owned(),
                    Detent::Large => "large".to_owned(),
                    Detent::FitContent => "fit-content".to_owned(),
                    Detent::Points(pt) => format!("{}px", js_number(pt)),
                    Detent::Percent(pct) => format!("{}dvh", js_number(pct)),
                };
                detents.push(js_string(&dstr));
            }
        }
        let surface = sr.surface.name();
        let _ = writeln!(
            out,
            "  {{ name: {}, path: {}, surface: {}, presentation: {}, parent: {parent}, fills: [{}], swipe: {swipe}{swipe_mode_prop}, detents: [{}]{timing_prop}{pres_end_prop} }},",
            js_string(name),
            js_string(path),
            js_string(surface),
            js_string(pres),
            fills.join(", "),
            detents.join(", "),
        );
    }
    out.push_str("];\n\n");
}

fn emit_route_push_helper(out: &mut String) {
    out.push_str(
        r##"function resolveRoutePush(route, params, query) {
  if (typeof route !== "string") return null;
  const trimmed = route.trim();
  if (!trimmed) return null;
  const hashIdx = trimmed.indexOf("#");
  const noHash = hashIdx >= 0 ? trimmed.slice(0, hashIdx) : trimmed;
  const qIdx = noHash.indexOf("?");
  const rawPath = (qIdx >= 0 ? noHash.slice(0, qIdx) : noHash).trim();
  if (!rawPath) return null;
  const rawQuery = typeof query === "string" && query.length > 0 ? query : (qIdx >= 0 ? noHash.slice(qIdx + 1) : "");
  const qHashIdx = rawQuery.indexOf("#");
  const cleanQuery = (qHashIdx >= 0 ? rawQuery.slice(0, qHashIdx) : rawQuery).replace(/^\?/, "");
  const splitSegs = (p) => {
    let s = p;
    if (s.startsWith("/")) s = s.slice(1);
    if (s.endsWith("/")) s = s.slice(0, -1);
    return s === "" ? [] : s.split("/");
  };
  const decodeSeg = (s) => {
    try { return decodeURIComponent(s); } catch { return null; }
  };
  const readParam = (name, pos) => {
    if (Array.isArray(params)) {
      const v = params[pos];
      return typeof v === "string" && v.length > 0 ? v : null;
    }
    if (params && typeof params === "object" && Object.prototype.hasOwnProperty.call(params, name)) {
      const v = params[name];
      return typeof v === "string" && v.length > 0 ? v : null;
    }
    return null;
  };
  const matchByName = (name) => {
    const idx = ROUTE_NAMES.indexOf(name);
    if (idx < 0) return null;
    const patSegs = splitSegs(STACK_ROUTES[idx].path);
    const vals = [];
    for (let i = 0; i < patSegs.length; i += 1) {
      if (patSegs[i].startsWith(":")) {
        const v = readParam(patSegs[i].slice(1), vals.length);
        if (v === null) return null;
        vals.push(v);
      }
    }
    return [idx, vals, cleanQuery];
  };
  const matchByPath = (pathStr) => {
    const rawSegs = splitSegs(pathStr);
    const segs = [];
    for (let i = 0; i < rawSegs.length; i += 1) {
      const d = decodeSeg(rawSegs[i]);
      if (d === null) return null;
      segs.push(d);
    }
    for (let r = 0; r < STACK_ROUTES.length; r += 1) {
      const patSegs = splitSegs(STACK_ROUTES[r].path);
      if (patSegs.length !== segs.length) continue;
      const vals = [];
      let ok = true;
      for (let i = 0; i < patSegs.length; i += 1) {
        const pat = patSegs[i];
        const seg = segs[i];
        if (pat.startsWith(":")) {
          const resolved = rawSegs[i] === pat ? readParam(pat.slice(1), vals.length) : seg;
          if (resolved === null || resolved.length === 0) { ok = false; break; }
          vals.push(resolved);
        } else if (pat !== seg) {
          ok = false; break;
        }
      }
      if (ok) return [r, vals, cleanQuery];
    }
    return null;
  };
  if (rawPath.startsWith("/")) {
    const byPath = matchByPath(rawPath);
    if (byPath) return byPath;
    const stripped = splitSegs(rawPath);
    if (stripped.length === 1) {
      const d = decodeSeg(stripped[0]);
      if (d !== null) return matchByName(d);
    }
    return null;
  }
  return matchByName(rawPath) ?? matchByPath("/" + rawPath);
}
"##,
    );
}

fn emit_timing_half_js(half: TimingHalf) -> String {
    let curve_js = match half.curve {
        TimingCurve::CubicBezier([x1, y1, x2, y2]) => format!(
            "{{ kind: \"cubic-bezier\", values: [{}, {}, {}, {}] }}",
            js_number(f64::from(x1)),
            js_number(f64::from(y1)),
            js_number(f64::from(x2)),
            js_number(f64::from(y2)),
        ),
        TimingCurve::SpringBounce { duration_ms, bounce } => format!(
            "{{ kind: \"spring-bounce\", durationMs: {duration_ms}, bounce: {} }}",
            js_number(f64::from(bounce)),
        ),
        TimingCurve::SpringPhysics { stiffness, damping, mass } => format!(
            "{{ kind: \"spring-physics\", stiffness: {}, damping: {}, mass: {} }}",
            js_number(f64::from(stiffness)),
            js_number(f64::from(damping)),
            js_number(f64::from(mass)),
        ),
    };
    format!("{{ durationMs: {}, curve: {curve_js} }}", half.duration_ms)
}

fn emit_known_signals(tables: &Tables, ctx: &mut EmitCtx, out: &mut String) {
    let sig_sym = ctx.use_rt("sig");
    out.push_str("  const facts = [\n");
    for f in &tables.facts {
        let fname = tables.string(f.name).unwrap_or("");
        let init_val = tables
            .data
            .get(f.start.index())
            .map(|v| emit_value(v, ctx))
            .unwrap_or_else(|| "false".to_owned());
        let _ = writeln!(
            out,
            "    {sig_sym}(host.initialFacts && Object.prototype.hasOwnProperty.call(host.initialFacts, {q}) ? host.initialFacts[{q}] : {init_val}),",
            q = js_string(fname),
        );
    }
    out.push_str("  ];\n");
    out.push_str("  const factByName = Object.assign(Object.create(null), {\n");
    for (i, f) in tables.facts.iter().enumerate() {
        let fname = tables.string(f.name).unwrap_or("");
        let _ = writeln!(out, "    {}: {i},", js_string(fname));
    }
    out.push_str("  });\n");

    let host_settable_resource = |r: &primer_plan::ResourceRow| -> bool {
        r.from == Place::Client && r.host_sets
    };

    out.push_str("  const resources = [\n");
    if !tables.resources.is_empty() {
        let none_sym = ctx.use_rt("NONE");
        let some_sym = ctx.use_rt("some");
        for r in &tables.resources {
            if host_settable_resource(r) {
                let rname = tables.string(r.name).unwrap_or("");
                let _ = writeln!(
                    out,
                    "    {sig_sym}(host.initialResources && Object.prototype.hasOwnProperty.call(host.initialResources, {q}) && host.initialResources[{q}] !== undefined ? {some_sym}(host.initialResources[{q}]) : {none_sym}),",
                    q = js_string(rname),
                );
            } else {
                let _ = writeln!(out, "    {sig_sym}({none_sym}),");
            }
        }
    }
    out.push_str("  ];\n");
    out.push_str("  const resourceStates = [\n");
    for r in &tables.resources {
        if host_settable_resource(r) {
            let rname = tables.string(r.name).unwrap_or("");
            let _ = writeln!(
                out,
                "    {sig_sym}(host.initialResources && Object.prototype.hasOwnProperty.call(host.initialResources, {q}) && host.initialResources[{q}] !== undefined ? \"ready\" : \"loading\"),",
                q = js_string(rname),
            );
        } else {
            let _ = writeln!(out, "    {sig_sym}(\"loading\"),");
        }
    }
    out.push_str("  ];\n");
    out.push_str("  const resourceByName = Object.assign(Object.create(null), {\n");
    for (i, r) in tables.resources.iter().enumerate() {
        if host_settable_resource(r) {
            let rname = tables.string(r.name).unwrap_or("");
            let _ = writeln!(out, "    {}: {i},", js_string(rname));
        }
    }
    out.push_str("  });\n\n");
}

fn emit_root_slots(tables: &Tables, ctx: &mut EmitCtx, out: &mut String) {
    let sig_sym = ctx.use_rt("sig");
    out.push_str("  const slots = [\n");
    for slot in &tables.slots {
        let start = emit_expr(tables, slot.start, BodyScope::RootExpr, ctx);
        let name = tables.string(slot.name).unwrap_or("");
        if slot.persist {
            let dec_sym = ctx.use_rt("decodePersisted");
            let _ = writeln!(
                out,
                "    (() => {{ try {{ const _raw = storage.getItem({q}); if (_raw !== null) return {sig_sym}({dec_sym}(_raw)); }} catch {{}} return {sig_sym}({start}); }})(),",
                q = js_string(name),
            );
        } else {
            let _ = writeln!(out, "    {sig_sym}({start}),");
        }
    }
    out.push_str("  ];\n");
    out.push_str("  const slotByName = Object.assign(Object.create(null), {\n");
    for (i, slot) in tables.slots.iter().enumerate() {
        let name = tables.string(slot.name).unwrap_or("");
        let _ = writeln!(out, "    {}: {i},", js_string(name));
    }
    out.push_str("  });\n");
    for (i, slot) in tables.slots.iter().enumerate() {
        if slot.persist {
            let eff_sym = ctx.use_rt("effect");
            let enc_sym = ctx.use_rt("encodePersisted");
            let name = tables.string(slot.name).unwrap_or("");
            let _ = writeln!(
                out,
                "  {eff_sym}(() => {{ try {{ storage.setItem({}, {enc_sym}(slots[{i}]())); }} catch {{}} }});",
                js_string(name),
            );
        }
    }
    out.push('\n');
}

fn emit_derives_and_reads(tables: &Tables, ctx: &mut EmitCtx, out: &mut String) {
    let _ = writeln!(out, "  const derives = new Array({});", tables.derives.len());
    let _ = writeln!(out, "  const reads = new Array({});", tables.reads.len());
    let _ = writeln!(out, "  const muts = new Array({});", tables.mutations.len());

    // Emit derives and reads in `ReadRow::position` dependency order.
    let mut next_read = 0usize;
    for d_idx in 0..=tables.derives.len() {
        while let Some(read) = tables.reads.get(next_read) {
            if (read.position as usize) > d_idx {
                break;
            }
            let rname = tables.string(read.name).unwrap_or("");
            let ext_row = tables.externs.get(read.source.index());
            let src_name = ext_row
                .and_then(|e| tables.string(e.name))
                .unwrap_or("");
            let lib_lit = match ext_row.map(|e| e.by) {
                Some(AnsweredBy::Library(s)) => tables
                    .string(s)
                    .map(js_string)
                    .unwrap_or_else(|| "null".to_owned()),
                _ => "null".to_owned(),
            };
            let side_lit = match ext_row.map(|e| e.place) {
                Some(Place::Client) => "\"client\"",
                _ => "\"server\"",
            };
            let args_expr = emit_expr(tables, read.arguments, BodyScope::RootExpr, ctx);
            let when_prop = match read.when {
                Some(w) => format!(", when: () => Boolean({})", emit_expr(tables, w, BodyScope::RootExpr, ctx)),
                None => String::new(),
            };
            let retry_prop = match read.retry {
                Some(retry) => format!(
                    ", retry: {{ maxAttempts: {}, baseMs: {}, maxMs: {} }}",
                    retry.max_attempts, retry.base_ms, retry.max_ms
                ),
                None => String::new(),
            };
            let res_sym = ctx.use_rt("res");
            let _ = writeln!(
                out,
                "  reads[{next_read}] = {res_sym}({{ name: {rn}, source: {sn}, library: {lib_lit}, side: {side_lit}, args: () => ({args_expr}){when_prop}{retry_prop}, prepared: host.preparedReads && Object.prototype.hasOwnProperty.call(host.preparedReads, {rn}) ? host.preparedReads[{rn}] : undefined, onAsk: host.onRead }});",
                rn = js_string(rname),
                sn = js_string(src_name),
            );
            next_read = next_read.saturating_add(1);
        }
        if let Some(derive) = tables.derives.get(d_idx) {
            let expr = emit_expr(tables, derive.body, BodyScope::RootExpr, ctx);
            let memo_sym = ctx.use_rt("memo");
            let eq_sym = ctx.use_rt("eq");
            let _ = writeln!(out, "  derives[{d_idx}] = {memo_sym}(() => ({expr}), {eq_sym});");
            if derive.fact {
                let eff_sym = ctx.use_rt("effect");
                let _ = writeln!(
                    out,
                    "  {eff_sym}(() => {{ if (derives[{d_idx}]() === true) factTimes.set(\"derive:{d_idx}\", now()); }});"
                );
            }
        }
    }

    out.push_str("  const deriveByName = Object.assign(Object.create(null), {\n");
    for (i, d) in tables.derives.iter().enumerate() {
        let name = tables.string(d.name).unwrap_or("");
        let _ = writeln!(out, "    {}: {i},", js_string(name));
    }
    out.push_str("  });\n");
    out.push_str("  const readByName = Object.assign(Object.create(null), {\n");
    for (i, r) in tables.reads.iter().enumerate() {
        let name = tables.string(r.name).unwrap_or("");
        let _ = writeln!(out, "    {}: {i},", js_string(name));
    }
    out.push_str("  });\n\n");
}

fn emit_mutations(tables: &Tables, ctx: &mut EmitCtx, out: &mut String) {
    let _ = writeln!(out, "  const actions = new Array({});", tables.actions.len());
    for (m_idx, m) in tables.mutations.iter().enumerate() {
        let name = tables.string(m.name).unwrap_or("");
        let mode = match m.mode {
            Mode::Drop => "drop",
            Mode::Newest => "newest",
            Mode::Queue => "queue",
            Mode::Parallel => "parallel",
        };
        let then_prop = match m.then {
            Some(aid) if m.then_takes_value => format!(", then: (v) => actions[{}](v)", aid.index()),
            Some(aid) => format!(", then: () => actions[{}]()", aid.index()),
            None => String::new(),
        };
        let else_prop = match m.else_action {
            Some(aid) if m.else_takes_failure => format!(", onFail: (e) => actions[{}](e)", aid.index()),
            Some(aid) => format!(", onFail: () => actions[{}]()", aid.index()),
            None => String::new(),
        };
        let refreshes: Vec<String> = tables
            .refreshes_of(primer_plan::MutationId(u32::try_from(m_idx).unwrap_or(0)))
            .unwrap_or(&[])
            .iter()
            .map(|r| format!("reads[{}]", r.read.index()))
            .collect();
        let ref_prop = if refreshes.is_empty() {
            String::new()
        } else {
            format!(", refreshes: [{}]", refreshes.join(", "))
        };
        let mut_sym = ctx.use_rt("mut");
        let _ = writeln!(
            out,
            "  muts[{m_idx}] = {mut_sym}({{ name: {}, mode: {}{then_prop}{else_prop}{ref_prop}, onSend: host.onRequest }});",
            js_string(name),
            js_string(mode),
        );
    }
    out.push_str("  const mutByName = Object.assign(Object.create(null), {\n");
    for (i, m) in tables.mutations.iter().enumerate() {
        let name = tables.string(m.name).unwrap_or("");
        let _ = writeln!(out, "    {}: {i},", js_string(name));
    }
    out.push_str("  });\n\n");
}

fn emit_root_actions(tables: &Tables, ctx: &mut EmitCtx, out: &mut String) {
    for (a_idx, action) in tables.actions.iter().enumerate() {
        let body = emit_action_body(tables, action.body, BodyScope::RootAction, ctx);
        let act_sym = ctx.use_rt("act");
        let _ = writeln!(
            out,
            "  actions[{a_idx}] = (...params) => {act_sym}((tx) => {{\n{body}  }}, now());"
        );
    }
    out.push_str("  const actionByName = Object.assign(Object.create(null), {\n");
    for (i, a) in tables.actions.iter().enumerate() {
        let name = tables.string(a.name).unwrap_or("");
        let _ = writeln!(out, "    {}: {i},", js_string(name));
    }
    out.push_str("  });\n\n");
}

fn emit_tasks(tables: &Tables, ctx: &mut EmitCtx, out: &mut String) {
    for t in &tables.tasks {
        let name = tables.string(t.name).unwrap_or("");
        let when_expr = emit_expr(tables, t.when, BodyScope::RootExpr, ctx);
        let key_prop = match t.key {
            Some(k) => format!(", key: () => ({})", emit_expr(tables, k, BodyScope::RootExpr, ctx)),
            None => String::new(),
        };
        let sched = match t.schedule {
            Schedule::Change => "{ kind: \"change\" }".to_owned(),
            Schedule::After(ms) => format!("{{ kind: \"after\", ms: {ms} }}"),
            Schedule::AfterMoment(c) => format!(
                "{{ kind: \"afterMoment\", moment: () => ({}) }}",
                emit_expr(tables, c, BodyScope::RootExpr, ctx)
            ),
            Schedule::Every(ms) => format!("{{ kind: \"every\", ms: {ms} }}"),
        };
        let a_idx = t.action.index();
        let task_sym = ctx.use_rt("task");
        let _ = writeln!(
            out,
            "  {task_sym}({{ name: {}, when: () => Boolean({when_expr}){key_prop}, schedule: {sched}, run: () => actions[{a_idx}](), now }});",
            js_string(name),
        );
    }
    if !tables.tasks.is_empty() {
        out.push('\n');
    }
}

fn emit_root_view(tables: &Tables, ctx: &mut EmitCtx, out: &mut String) {
    if let Some(router) = tables.router {
        let r_slot = router.slot.index();
        let rs_sym = ctx.use_rt("routeStack");
        let _ = writeln!(
            out,
            "  const view = {rs_sym}(() => slots[{r_slot}](), STACK_ROUTES, (entrySig, route) => {{"
        );
        out.push_str("    switch (entrySig()[1]) {\n");
        for (sr_idx, sr) in tables.stack_routes.iter().enumerate() {
            let mut props: Vec<String> = Vec::new();
            for sp_id in sr.props.iter() {
                if let Some(sp) = tables.stack_props.get(sp_id.index()) {
                    props.push(emit_fill_expr(tables, sp.fill, true, ctx));
                }
            }
            let _ = writeln!(
                out,
                "      case {sr_idx}: return Comp_{}([{}]);",
                sr.component.index(),
                props.join(", "),
            );
        }
        out.push_str("      default: return null;\n");
        out.push_str("    }\n");
        let has_pres_end = tables
            .stack_routes
            .iter()
            .any(|sr| sr.presentationend.is_some());
        let uses_entry_presented = tables.code.iter().any(|instr| {
            matches!(instr, primer_plan::Instr::Router(primer_plan::RouterOp::EntryPresented))
        });
        if has_pres_end || uses_entry_presented {
            let mut body = String::new();
            if uses_entry_presented {
                body.push_str("markEntryPresented(entry); ");
            }
            if has_pres_end {
                body.push_str("if (typeof route.presentationEnd === \"number\" && actions[route.presentationEnd]) actions[route.presentationEnd](); ");
            }
            let _ = writeln!(
                out,
                "  }}, {{ onPresentationEnd: (entry, route) => {{ {body}}} }});\n"
            );
        } else {
            out.push_str("  });\n\n");
        }
    } else if !tables.routes.is_empty() {
        let h_sym = ctx.use_rt("h");
        let each_sym = ctx.use_rt("each");
        let _ = writeln!(
            out,
            "  const view = {h_sym}(\"div\", {{ class: \"pr-route-stack\" }}, {each_sym}(() => presented(), (item) => item.id, (itemSig) => {{"
        );
        out.push_str("    const item = itemSig();\n");
        out.push_str("    switch (item.route) {\n");
        for (r_idx, route) in tables.routes.iter().enumerate() {
            let mut props: Vec<String> = Vec::new();
            for rp_id in route.props.iter() {
                if let Some(rp) = tables.route_props.get(rp_id.index()) {
                    props.push(emit_fill_expr(tables, rp.fill, false, ctx));
                }
            }
            let _ = writeln!(
                out,
                "      case {r_idx}: return {h_sym}(\"div\", {{ class: \"pr-route-layer pr-pres-{}\" , \"data-route\": {} }}, Comp_{}([{}]));",
                route.presentation.name(),
                js_string(tables.string(route.name).unwrap_or("")),
                route.component.index(),
                props.join(", "),
            );
        }
        out.push_str("      default: return null;\n");
        out.push_str("    }\n");
        out.push_str("  }));\n\n");
    } else if !tables.components.is_empty() {
        out.push_str("  const view = Comp_0([]);\n\n");
    } else {
        out.push_str("  const view = document.createDocumentFragment();\n\n");
    }
}

fn emit_instance_api(tables: &Tables, ctx: &mut EmitCtx, out: &mut String) {
    out.push_str("  const sendEvent = (name, args = []) => {\n");
    for entry in &tables.entries {
        if let On::Event(ev_id) = entry.on {
            let ev_name = tables.string(ev_id).unwrap_or("");
            let a_idx = entry.action.index();
            let guard = match entry.if_ {
                Some(code) => format!(" && Boolean({})", emit_expr(tables, code, BodyScope::RootExpr, ctx)),
                None => String::new(),
            };
            let _ = writeln!(
                out,
                "    if (name === {}{guard}) {{ actions[{a_idx}](...args); return; }}",
                js_string(ev_name),
            );
        }
    }
    out.push_str("  };\n");

    out.push_str("  return {\n");
    out.push_str("    view,\n");
    out.push_str("    sendEvent,\n");
    out.push_str("    callAction(name, args = []) { const idx = actionByName[name]; if (idx !== undefined) actions[idx](...args); },\n");
    out.push_str("    answerRead(name, val) { const idx = readByName[name]; if (idx !== undefined) reads[idx].answer(val); },\n");
    out.push_str("    failRead(name, f) { const idx = readByName[name]; if (idx !== undefined) reads[idx].fail(f); },\n");
    out.push_str("    answerMutation(name, val) { const idx = mutByName[name]; if (idx !== undefined) muts[idx].answer(val); },\n");
    out.push_str("    failMutation(name, f) { const idx = mutByName[name]; if (idx !== undefined) muts[idx].fail(f); },\n");
    out.push_str("    setFact(name, val) { const idx = factByName[name]; if (idx !== undefined) { facts[idx].set(val); if (val === true) factTimes.set(\"host:\" + idx, now()); } },\n");
    if tables.resources.iter().any(|r| r.from == Place::Client && r.host_sets) {
        let batch_sym = ctx.use_rt("batch");
        let none_sym = ctx.use_rt("NONE");
        let some_sym = ctx.use_rt("some");
        let _ = writeln!(
            out,
            "    setResource(name, val) {{ const idx = resourceByName[name]; if (idx !== undefined) {{ {batch_sym}(() => {{ if (val === undefined) {{ resources[idx].set({none_sym}); resourceStates[idx].set(\"loading\"); }} else {{ resources[idx].set({some_sym}(val)); resourceStates[idx].set(\"ready\"); }} }}); }} }},"
        );
    } else {
        out.push_str("    setResource(_name, _val) {},\n");
    }
    out.push_str("    getSlot(name) { const idx = slotByName[name]; return idx === undefined ? undefined : slots[idx].peek(); },\n");
    out.push_str("    getDerive(name) { const idx = deriveByName[name]; return idx === undefined ? undefined : derives[idx].peek(); },\n");
    if let Some(router) = tables.router {
        let r_slot = router.slot.index();
        let path_sym = ctx.use_rt("routerPath");
        if let Some(nav_entry_id) = router.navigate
            && let Some(entry) = tables.entries.get(nav_entry_id.index())
        {
            let a_idx = entry.action.index();
            let guard_check = match entry.if_ {
                Some(code) => format!(
                    " if (!Boolean({})) return false;",
                    emit_expr(tables, code, BodyScope::RootExpr, ctx)
                ),
                None => String::new(),
            };
            let _ = writeln!(
                out,
                "    pushRoute(route, params, query) {{ if (endedSig.peek()) return false; const _r = resolveRoutePush(route, params, query); if (!_r) return false;{guard_check} actions[{a_idx}]({path_sym}(_r[0], _r[1], _r[2])); return true; }},"
            );
        } else {
            let open_sym = ctx.use_rt("routerOpen");
            let _ = writeln!(
                out,
                "    pushRoute(route, params, query) {{ if (endedSig.peek()) return false; const _r = resolveRoutePush(route, params, query); if (!_r) return false; slots[{r_slot}].set({open_sym}(slots[{r_slot}].peek(), {path_sym}(_r[0], _r[1], _r[2]), STACK_ROUTES)); return true; }},"
            );
        }
        let entries_sym = ctx.use_rt("routerEntries");
        let route_sym = ctx.use_rt("routerEntryRoute");
        let _ = writeln!(
            out,
            "    getRoutes() {{ return {entries_sym}(slots[{r_slot}].peek()).map((e) => {route_sym}(e, ROUTE_NAMES)); }},"
        );
    } else if !tables.routes.is_empty() {
        out.push_str(
            "    pushRoute(route, _params, _query) { if (endedSig.peek() || typeof route !== \"string\") return false; const _raw = route.trim().split(\"#\", 1)[0].split(\"?\", 1)[0].trim(); if (!_raw) return false; const _rootIdx = ROUTE_NAMES.indexOf(\"home\") >= 0 ? ROUTE_NAMES.indexOf(\"home\") : (ROUTE_NAMES.indexOf(\"index\") >= 0 ? ROUTE_NAMES.indexOf(\"index\") : 0); let _idx = ROUTE_NAMES.indexOf(_raw); if (_idx < 0 && _raw.startsWith(\"/\")) { let _t = _raw.slice(1); if (_t.endsWith(\"/\")) _t = _t.slice(0, -1); if (_t === \"\") _idx = _rootIdx; else if (!_t.includes(\"/\")) _idx = ROUTE_NAMES.indexOf(_t); } if (_idx < 0) return false; const _cur = presented.peek(); if (_cur.length > 0 && _cur[_cur.length - 1].route === _idx) return true; if (_idx === _rootIdx && _cur.length > 0 && _cur[0].route === _rootIdx) { presented.set([_cur[0]]); return true; } presentRoute(_idx, false); return true; },\n",
        );
        out.push_str("    getRoutes() { return presented.peek().map((p) => ROUTE_NAMES[p.route] ?? \"\"); },\n");
    } else {
        out.push_str("    pushRoute() { return false; },\n");
        out.push_str("    getRoutes() { return presented.peek().map((p) => ROUTE_NAMES[p.route] ?? \"\"); },\n");
    }
    out.push_str("    isEnded() { return endedSig.peek(); },\n");
    out.push_str("  };\n");
}
