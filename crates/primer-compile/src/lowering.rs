//! Public single-element lowering of Nux look edits, text edits, and newly
//! inserted elements into engine [`ElementObjectRow`]s (Goal 2, ask L1).
//!
//! [`Lowering::of`] captures the already-checked program snapshot from one
//! [`ForHost`] build and lets callers lower:
//! - [`Lowering::with_look`]: writing a literal look property on one element,
//! - [`Lowering::without_look`]: removing a look property from one element's own line,
//! - [`Lowering::with_words`]: replacing a `text` element's literal words,
//! - [`Lowering::new_element`]: lowering a newly inserted literal element subtree.
//!
//! Each call reuses the compiler's own attribute/style checking on a single
//! element probe and the emitter's own component board/veil lowering on the
//! single target component, returning both the target element's updated
//! [`ElementObjectRow`]s and any other elements in the same component whose
//! lowered rows change (for example descendants inheriting `color`,
//! `visibility`, or `color-scheme`). Non-literal values (expressions, props,
//! state reads, calls, templates) are refused with [`Refused`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use primer_plan::{ComponentId, ElementId, Plan};

pub use primer_map::lowering::{
    ConstantRow, ElementLowering, ElementObjectRow, EngineValue, InsertKey, LoweredElementRows,
    LoweredInsertPlan, PrecomputedLowering,
};

use crate::checked::{self, AttributeDecl, Checked, ComponentDecl, Content, ElementDecl, Expr, ExprKind, Shown, Ty, ViewNode};
use crate::emit::{self, ForHost, Header};
use crate::map::ElementKey;
use crate::refusals::{self as ids, Kind, Refusal, Refused, Stage};
use crate::syntax::{self as syn, Declaration, File, Node, Pos, Span};
use crate::{Asset, AssetKind, byte_range, check_in, is_attribute_name, quoted_text, read, words};

/// Synthetic line offset applied to checked nodes inserted by
/// [`Lowering::new_element`] so their [`Span`]s never collide with existing
/// spans in the target component's `view_made` map.
const NEW_ELEMENT_LINE_OFFSET: u32 = 1_000_000;

/// Checked build snapshot carried by [`ForHost`] for [`Lowering`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Snapshot {
    pub(crate) program: Checked,
    pub(crate) files: Vec<(String, String)>,
    pub(crate) header_app: String,
    pub(crate) header_experience: String,
    pub(crate) header_version: u32,
    pub(crate) component_map: BTreeMap<ComponentId, usize>,
}

impl Snapshot {
    pub(crate) fn new(
        program: Checked,
        files: &[(&str, &str)],
        header: &Header<'_>,
        component_map: BTreeMap<ComponentId, usize>,
    ) -> Self {
        Self {
            program,
            files: files.iter().map(|(path, text)| ((*path).to_owned(), (*text).to_owned())).collect(),
            header_app: header.app.to_owned(),
            header_experience: header.experience.to_owned(),
            header_version: header.version,
            component_map,
        }
    }
}

/// Parsed source context for one file in the build.
#[derive(Debug, Clone)]
struct ParsedSource {
    path: String,
    source: String,
    file: File,
}

/// Public single-element lowering handle built from one [`ForHost`] build.
#[derive(Debug, Clone)]
pub struct Lowering {
    snapshot: Option<Arc<Snapshot>>,
    parsed: Arc<OnceLock<Vec<ParsedSource>>>,
    baseline: BTreeMap<ComponentId, Vec<Vec<ElementObjectRow>>>,
}

impl ElementLowering for Lowering {
    fn with_look(
        &self,
        element: ElementKey,
        property: &str,
        value: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        Lowering::with_look(self, element, property, value).map_err(|refused| format!("{refused:?}"))
    }

    fn without_look(
        &self,
        element: ElementKey,
        property: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        Lowering::without_look(self, element, property).map_err(|refused| format!("{refused:?}"))
    }

    fn with_words(
        &self,
        element: ElementKey,
        words: &str,
    ) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, String> {
        Lowering::with_words(self, element, words).map_err(|refused| format!("{refused:?}"))
    }

    fn new_element(
        &self,
        component: ComponentId,
        parent: Option<u32>,
        source: &str,
    ) -> Result<Vec<Vec<ElementObjectRow>>, String> {
        Lowering::new_element(self, component, parent, source).map_err(|refused| format!("{refused:?}"))
    }

    fn new_element_plan(
        &self,
        component: ComponentId,
        parent: Option<u32>,
        source: &str,
    ) -> Result<LoweredInsertPlan, String> {
        Lowering::new_element_plan(self, component, parent, source)
            .map_err(|refused| format!("{refused:?}"))
    }
}

impl Lowering {
    /// Captures the checked context and baseline lowered element rows from one
    /// [`ForHost`] build.
    pub fn of(host: &ForHost) -> Lowering {
        match host.lowering.clone() {
            Some(snapshot) => Self::from_snapshot(snapshot, &host.plan),
            None => Lowering {
                snapshot: None,
                parsed: Arc::new(OnceLock::new()),
                baseline: BTreeMap::new(),
            },
        }
    }

    /// Builds a [`Lowering`] handle from an already-checked program and an
    /// already-compiled [`Plan`], avoiding full bytecode/scene/server/recording
    /// emission when the host already holds authoritative plan bytes.
    pub fn from_checked(
        program: &Checked,
        files: &[(&str, &str)],
        header: &Header<'_>,
        plan: &Plan,
    ) -> Lowering {
        let snapshot = Arc::new(emit::lowering_snapshot_from_checked(program, files, header, plan));
        Self::from_snapshot(snapshot, plan)
    }

    pub(crate) fn from_snapshot(snapshot: Arc<Snapshot>, plan: &Plan) -> Lowering {
        let mut baseline = BTreeMap::new();
        for &comp_id in snapshot.component_map.keys() {
            if let Some(elements) = plan.tables().elements_of(comp_id) {
                let mut rows = Vec::with_capacity(elements.len());
                for idx in 0..elements.len() {
                    let key = ElementKey {
                        component: comp_id,
                        element: u32::try_from(idx).unwrap_or(u32::MAX),
                    };
                    rows.push(ElementObjectRow::from_plan(plan, key).unwrap_or_default());
                }
                baseline.insert(comp_id, rows);
            }
        }
        Lowering {
            snapshot: Some(snapshot),
            parsed: Arc::new(OnceLock::new()),
            baseline,
        }
    }

    fn parsed_sources(&self) -> &[ParsedSource] {
        self.parsed
            .get_or_init(|| {
                let Some(snap) = self.snapshot.as_ref() else {
                    return Vec::new();
                };
                snap.files
                    .iter()
                    .map(|(path, source)| {
                        let normalized = strip_nux_suffix(path).to_owned();
                        let file = read(source).file;
                        ParsedSource {
                            path: normalized,
                            source: source.clone(),
                            file,
                        }
                    })
                    .collect()
            })
            .as_slice()
    }

    /// The element rows of `element` and of every element whose rows change
    /// (inherited `color`, `visibility`, `color-scheme`) if `property` were
    /// written as `value` (Nux source text) on the element's own line.
    ///
    /// Refuses non-literal values (expressions, props, state reads, calls,
    /// templates) and invalid property names or values.
    pub fn with_look(&self, element: ElementKey, property: &str, value: &str) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, Refused> {
        self.edit_look(element, property, Some(value))
    }

    /// The element rows of `element` and of every element whose rows change
    /// if `property` were removed from the element's own line (falling back to
    /// its style, inherited, or initial value).
    pub fn without_look(&self, element: ElementKey, property: &str) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, Refused> {
        self.edit_look(element, property, None)
    }

    /// The element rows of `element` (and any affected elements) if its text
    /// content were written as literal `words`.
    pub fn with_words(&self, element: ElementKey, words: &str) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, Refused> {
        let snap = self.require_snapshot()?;
        let (checked_idx, comp) = self.component_of(snap, element.component)?;
        let elem_idx = usize::try_from(element.element).map_err(|_| {
            refuse(ids::SYNTAX_EXPECTED, "", Span::default(), format!("element index {} is out of range", element.element))
        })?;
        let located = find_element(&comp.view, elem_idx).ok_or_else(|| {
            refuse(
                ids::SYNTAX_EXPECTED,
                self.file_path(snap, comp.file),
                comp.span,
                format!("component `{}` has no element at index {}", comp.name.text, element.element),
            )
        })?;
        let orig = located.element;
        if orig.paragraph()
            || orig.picture.is_some()
            || orig.picture_placeholder
            || orig.picture_choices.is_some()
            || orig.runtime_picture.is_some()
            || orig.video.is_some()
            || orig.canvas.is_some()
            || orig.shader.is_some()
            || orig.model3d.is_some()
            || orig.scene3d.is_some()
            || orig.symbol.is_some()
            || orig.svg.is_some()
            || orig.input.is_some()
            || (orig.tag.text != words::TEXT && orig.content.is_none())
        {
            return Err(refuse(
                ids::VIEW_UNKNOWN_ATTRIBUTE,
                self.file_path(snap, comp.file),
                orig.span,
                format!("only a `{}` element with direct words can take new text content, and `{}` cannot", words::TEXT, orig.tag.text),
            ));
        }
        if quoted_text(words).is_none() {
            return Err(refuse(
                ids::STYLE_VALUE,
                self.file_path(snap, comp.file),
                orig.span,
                "words cannot contain a NUL character".to_owned(),
            ));
        }
        let mut edited_program = snap.program.clone();
        let target_comp = edited_program.components.get_mut(checked_idx).ok_or_else(|| {
            refuse(ids::SYNTAX_EXPECTED, "", Span::default(), "component not found in checked program".to_owned())
        })?;
        let target_el = find_element_mut(&mut target_comp.view, elem_idx).ok_or_else(|| {
            refuse(ids::SYNTAX_EXPECTED, "", Span::default(), "element not found in checked component".to_owned())
        })?;
        target_el.content = Some(Content::Fixed(Expr {
            span: target_el.span,
            ty: Ty::Text,
            kind: ExprKind::Text(words.to_owned()),
        }));
        let lowered = emit::lower_component_elements(&edited_program, element.component, &self.header(snap))?;
        Ok(self.diff_component(element, lowered))
    }

    /// Lowers a new literal element subtree written as Nux `source` under
    /// `parent` in `component`, returning its rows and its children's rows in
    /// view order.
    pub fn new_element(&self, component: ComponentId, parent: Option<u32>, source: &str) -> Result<Vec<Vec<ElementObjectRow>>, Refused> {
        let snap = self.require_snapshot()?;
        let (checked_idx, comp) = self.component_of(snap, component)?;
        let file_path = self.file_path(snap, comp.file).to_owned();
        let parent_is_stack = if let Some(parent_idx_u32) = parent {
            let parent_idx = usize::try_from(parent_idx_u32).map_err(|_| {
                refuse(ids::SYNTAX_EXPECTED, &file_path, comp.span, format!("parent index {parent_idx_u32} is out of range"))
            })?;
            let found = find_element(&comp.view, parent_idx).ok_or_else(|| {
                refuse(
                    ids::SYNTAX_EXPECTED,
                    &file_path,
                    comp.span,
                    format!("component `{}` has no parent element at index {parent_idx_u32}", comp.name.text),
                )
            })?;
            let p = found.element;
            if p.picture.is_some()
                || p.picture_placeholder
                || p.picture_choices.is_some()
                || p.runtime_picture.is_some()
                || p.video.is_some()
                || p.canvas.is_some()
                || p.shader.is_some()
                || p.model3d.is_some()
                || p.scene3d.is_some()
                || p.symbol.is_some()
                || p.svg.is_some()
                || p.input.is_some()
                || p.tag.text == words::SPACER
                || (p.tag.text == words::TEXT && p.content.is_some())
            {
                return Err(refuse(
                    ids::SYNTAX_EXPECTED,
                    &file_path,
                    p.span,
                    format!("`{}` cannot hold child elements", p.tag.text),
                ));
            }
            p.tag.text == words::STACK
        } else {
            false
        };

        let dedented = dedent_source(source);
        if dedented.trim().is_empty() {
            return Err(refuse(
                ids::SYNTAX_EXPECTED,
                &file_path,
                comp.span,
                "new element source cannot be empty".to_owned(),
            ));
        }

        let preamble = self.probe_preamble(snap, &file_path);
        let wrapper_tag = if parent_is_stack { words::STACK } else { "column" };
        let mut probe_src = preamble.source.clone();
        probe_src.push_str(
            "routes _r\n  p \"/p\"\n\ncomponent _LoweringRoot\n  view\n    for e in stack(_r) key=e.id\n      if e.name == \"p\"\n        _LoweringNew()\n\ncomponent _LoweringNew\n  view\n    ",
        );
        probe_src.push_str(wrapper_tag);
        probe_src.push('\n');
        for line in dedented.lines() {
            if line.trim().is_empty() {
                probe_src.push('\n');
            } else {
                probe_src.push_str("      ");
                probe_src.push_str(line);
                probe_src.push('\n');
            }
        }

        let parsed = read(&probe_src);
        if let Some(first) = parsed.refusals.first() {
            return Err(refuse_from_syntax(&file_path, first));
        }
        let syn_wrapper = probe_wrapper_element(&parsed.file).ok_or_else(|| {
            refuse(ids::SYNTAX_EXPECTED, &file_path, comp.span, "could not parse new element source".to_owned())
        })?;
        let [Node::Element(new_syn_el)] = syn_wrapper.children.as_slice() else {
            return Err(refuse(
                ids::SYNTAX_EXPECTED,
                &file_path,
                comp.span,
                "new_element expects a single root element".to_owned(),
            ));
        };
        validate_builtin_element_tree(new_syn_el, &file_path)?;

        if !is_literal_element_tree(new_syn_el) {
            return self.new_element_in_component_scope(snap, comp, parent, &file_path, new_syn_el, &dedented, &preamble.font_assets);
        }

        let probe_src = library_tag_uses(new_syn_el, &[]) + &probe_src;
        let (assets, drawings) = build_probe_assets(snap, &preamble.font_assets);
        let probe_checked = check_lowering_probe(&probe_src, &preamble.aux_files, &assets, &drawings)?;
        let probe_comp = probe_checked.components.iter().find(|c| c.name.text == "_LoweringNew").ok_or_else(|| {
            refuse(ids::SYNTAX_EXPECTED, &file_path, comp.span, "probe produced no component".to_owned())
        })?;
        let Some(ViewNode::Element(checked_wrapper)) = probe_comp.view.first() else {
            return Err(refuse(ids::SYNTAX_EXPECTED, &file_path, comp.span, "probe produced no wrapper element".to_owned()));
        };
        let Some(ViewNode::Element(mut new_decl)) = checked_wrapper.children.first().cloned() else {
            return Err(refuse(ids::SYNTAX_EXPECTED, &file_path, comp.span, "probe produced no checked element".to_owned()));
        };
        remap_probe_element_tokens(&mut new_decl, &probe_checked, &snap.program, &preamble);
        shift_element_spans(&mut new_decl, NEW_ELEMENT_LINE_OFFSET);
        let new_count = count_view_elements(&[ViewNode::Element(new_decl.clone())]);

        let mut edited_program = snap.program.clone();
        let target_comp = edited_program.components.get_mut(checked_idx).ok_or_else(|| {
            refuse(ids::SYNTAX_EXPECTED, &file_path, comp.span, "component not found in checked program".to_owned())
        })?;
        let inserted_start = if let Some(parent_idx_u32) = parent {
            let parent_idx = usize::try_from(parent_idx_u32).unwrap_or(usize::MAX);
            let parent_el = find_element_mut(&mut target_comp.view, parent_idx).ok_or_else(|| {
                refuse(ids::SYNTAX_EXPECTED, &file_path, comp.span, "parent element not found".to_owned())
            })?;
            let existing_descendants = count_view_elements(&parent_el.children);
            parent_el.children.push(ViewNode::Element(new_decl));
            parent_idx.saturating_add(1).saturating_add(existing_descendants)
        } else {
            let existing = count_view_elements(&target_comp.view);
            target_comp.view.push(ViewNode::Element(new_decl));
            existing
        };

        let lowered = emit::lower_component_elements(&edited_program, component, &self.header(snap))?;
        let end = inserted_start.saturating_add(new_count);
        let slice = lowered.get(inserted_start..end).ok_or_else(|| {
            refuse(
                ids::SYNTAX_EXPECTED,
                &file_path,
                comp.span,
                "lowered component did not contain the inserted element rows".to_owned(),
            )
        })?;
        Ok(slice.to_vec())
    }

    /// Lowers a newly inserted built-in element subtree by splicing it into
    /// `component` in memory and emitting a full [`Plan`], so live canvas
    /// boards can evaluate every runtime binding (`rem`, `light-dark`, props,
    /// state, `:disabled`, dynamic text) against their live state before the
    /// authoritative room build arrives.
    pub fn new_element_plan(&self, component: ComponentId, parent: Option<u32>, source: &str) -> Result<LoweredInsertPlan, Refused> {
        let snap = self.require_snapshot()?;
        let (_checked_idx, comp) = self.component_of(snap, component)?;
        let file_path = self.file_path(snap, comp.file).to_owned();
        let parent_is_stack = validate_insert_parent(comp, parent, &file_path)?;

        let dedented = dedent_source(source);
        if dedented.trim().is_empty() {
            return Err(refuse(
                ids::SYNTAX_EXPECTED,
                &file_path,
                comp.span,
                "new element source cannot be empty".to_owned(),
            ));
        }

        let preamble = self.probe_preamble(snap, &file_path);
        let probe_src = build_element_probe_source(&preamble.source, parent_is_stack, &dedented);
        let parsed = read(&probe_src);
        if let Some(first) = parsed.refusals.first() {
            return Err(refuse_from_syntax(&file_path, first));
        }
        let syn_wrapper = probe_wrapper_element(&parsed.file).ok_or_else(|| {
            refuse(ids::SYNTAX_EXPECTED, &file_path, comp.span, "could not parse new element source".to_owned())
        })?;
        let [Node::Element(new_syn_el)] = syn_wrapper.children.as_slice() else {
            return Err(refuse(
                ids::SYNTAX_EXPECTED,
                &file_path,
                comp.span,
                "new_element expects a single root element".to_owned(),
            ));
        };
        validate_builtin_element_tree(new_syn_el, &file_path)?;

        let probe_checked = self.check_spliced_insert(snap, comp, parent, &file_path, new_syn_el, &dedented, &preamble.font_assets)?;
        let Some(emitted) = emit::emit_checked_for_insert(&probe_checked, &file_path, &comp.name.text, &self.header(snap))? else {
            return Err(refuse(
                ids::SYNTAX_EXPECTED,
                &file_path,
                comp.span,
                format!("component `{}` was not lowered in probe", comp.name.text),
            ));
        };
        let (inserted_start, new_count) = locate_inserted_element_range(&emitted.target_decl, parent, &file_path, comp.span)?;
        let tables = emitted.plan.tables();
        let first = tables.elements.partition_point(|el| el.component < emitted.target_component);
        let end = tables.elements.partition_point(|el| el.component <= emitted.target_component);

        let mut rows = Vec::with_capacity(new_count);
        let mut inserted_elements = Vec::with_capacity(new_count);
        for rel_idx in inserted_start..inserted_start.saturating_add(new_count) {
            let elem_key = ElementKey {
                component: emitted.target_component,
                element: u32::try_from(rel_idx).unwrap_or(u32::MAX),
            };
            let Some(obj_rows) = ElementObjectRow::from_plan(&emitted.plan, elem_key) else {
                return Err(refuse(
                    ids::SYNTAX_EXPECTED,
                    &file_path,
                    comp.span,
                    "emitted probe plan did not contain the inserted element rows".to_owned(),
                ));
            };
            let abs_idx = first.saturating_add(rel_idx);
            if abs_idx >= end {
                return Err(refuse(
                    ids::SYNTAX_EXPECTED,
                    &file_path,
                    comp.span,
                    "emitted probe plan element index out of range".to_owned(),
                ));
            }
            rows.push(obj_rows);
            inserted_elements.push(ElementId(u32::try_from(abs_idx).unwrap_or(u32::MAX)));
        }

        let emitted_by_key: BTreeMap<(&str, &str), ComponentId> = emitted
            .emitted_components
            .iter()
            .map(|(file, name, id)| ((file.as_str(), name.as_str()), *id))
            .collect();
        let mut component_map = BTreeMap::new();
        for (&orig_id, &orig_checked_idx) in &snap.component_map {
            if let Some(orig_comp) = snap.program.components.get(orig_checked_idx)
                && let Some(orig_file) = snap.program.files.get(orig_comp.file.0).map(|f| f.path.as_str())
                && let Some(&new_id) = emitted_by_key.get(&(orig_file, orig_comp.name.text.as_str()))
            {
                component_map.insert(orig_id, new_id);
            }
        }

        Ok(LoweredInsertPlan {
            rows,
            plan: emitted.plan,
            target_component: emitted.target_component,
            inserted_elements,
            component_map,
        })
    }

    /// Splices `dedented` into `comp`'s file in memory and runs `check_in` on
    /// the folder so component-scoped props, state, actions, and expressions
    /// type-check against the real declaration. A tag of a shipped library
    /// the file does not bring in comes with its `use` line, as it does in
    /// the edit that writes the element.
    #[allow(clippy::too_many_arguments)]
    fn check_spliced_insert(
        &self,
        snap: &Snapshot,
        comp: &ComponentDecl,
        parent: Option<u32>,
        file_path: &str,
        new_syn_el: &syn::Element,
        dedented: &str,
        font_assets: &[String],
    ) -> Result<Checked, Refused> {
        let src_text = self.source_text(file_path).ok_or_else(|| {
            refuse(
                ids::SYNTAX_EXPECTED,
                file_path,
                comp.span,
                format!("source text for `{file_path}` is not available"),
            )
        })?;

        let (block_start_line, block_indent) = if let Some(parent_idx_u32) = parent {
            let parent_idx = usize::try_from(parent_idx_u32).map_err(|_| {
                refuse(ids::SYNTAX_EXPECTED, file_path, comp.span, format!("parent index {parent_idx_u32} is out of range"))
            })?;
            let found = find_element(&comp.view, parent_idx).ok_or_else(|| {
                refuse(
                    ids::SYNTAX_EXPECTED,
                    file_path,
                    comp.span,
                    format!("component `{}` has no parent element at index {parent_idx_u32}", comp.name.text),
                )
            })?;
            let span = found.element.span;
            (span.start.line as usize, span.start.column.saturating_sub(1) as usize)
        } else {
            let view_span = self
                .parsed_sources()
                .iter()
                .find(|parsed| parsed.path == file_path)
                .and_then(|parsed| {
                    parsed.file.declarations.iter().find_map(|decl| {
                        let Declaration::Component(syn_comp) = decl else {
                            return None;
                        };
                        if syn_comp.name.text != comp.name.text || syn_comp.span != comp.span {
                            return None;
                        }
                        syn_comp.members.iter().find_map(|member| match member {
                            syn::Member::View { span, .. } => Some(*span),
                            _ => None,
                        })
                    })
                })
                .ok_or_else(|| {
                    refuse(
                        ids::SYNTAX_EXPECTED,
                        file_path,
                        comp.span,
                        format!("could not locate `view` block for component `{}`", comp.name.text),
                    )
                })?;
            (view_span.start.line as usize, view_span.start.column.saturating_sub(1) as usize)
        };

        let modified_source = splice_into_indented_block(src_text, block_start_line, block_indent, dedented).ok_or_else(|| {
            refuse(
                ids::SYNTAX_EXPECTED,
                file_path,
                comp.span,
                format!("could not splice inserted element into `{file_path}`"),
            )
        })?;

        let uses = self.parsed_sources().iter().find(|parsed| parsed.path == file_path).map_or(&[][..], |parsed| parsed.file.uses.as_slice());
        let modified_source = library_tag_uses(new_syn_el, uses) + &modified_source;

        let mut found_file = false;
        let probe_files: Vec<(&str, &str)> = snap
            .files
            .iter()
            .map(|(path, text)| {
                if strip_nux_suffix(path) == file_path {
                    found_file = true;
                    (path.as_str(), modified_source.as_str())
                } else {
                    (path.as_str(), text.as_str())
                }
            })
            .collect();
        if !found_file {
            return Err(refuse(
                ids::SYNTAX_EXPECTED,
                file_path,
                comp.span,
                format!("file `{file_path}` is missing from lowering snapshot"),
            ));
        }

        let root_norm = snap
            .program
            .components
            .get(snap.program.root.0)
            .and_then(|root_comp| snap.program.files.get(root_comp.file.0))
            .map(|f| f.path.as_str())
            .unwrap_or(file_path);
        let entry_path = snap
            .files
            .iter()
            .find(|(path, _)| strip_nux_suffix(path) == root_norm)
            .map(|(path, _)| path.as_str())
            .unwrap_or(root_norm);

        let (assets, drawings) = build_probe_assets(snap, font_assets);
        check_in(&probe_files, &assets, &drawings, entry_path)
    }

    /// Lowers a newly inserted built-in element subtree that references
    /// component-scoped names (props, state, actions, or dynamic expressions,
    /// e.g. a pasted button/text from the same component) by splicing it into
    /// the target component's source in memory and checking the folder.
    #[allow(clippy::too_many_arguments)]
    fn new_element_in_component_scope(
        &self,
        snap: &Snapshot,
        comp: &ComponentDecl,
        parent: Option<u32>,
        file_path: &str,
        new_syn_el: &syn::Element,
        dedented: &str,
        font_assets: &[String],
    ) -> Result<Vec<Vec<ElementObjectRow>>, Refused> {
        let probe_checked = self.check_spliced_insert(snap, comp, parent, file_path, new_syn_el, dedented, font_assets)?;
        let Some((probe_comp, lowered)) = emit::lower_checked_component_elements(&probe_checked, file_path, &comp.name.text, &self.header(snap))? else {
            return Err(refuse(
                ids::SYNTAX_EXPECTED,
                file_path,
                comp.span,
                format!("component `{}` was not lowered in probe", comp.name.text),
            ));
        };

        let (inserted_start, new_count) = locate_inserted_element_range(&probe_comp, parent, file_path, comp.span)?;
        let end = inserted_start.saturating_add(new_count);
        let slice = lowered.get(inserted_start..end).ok_or_else(|| {
            refuse(
                ids::SYNTAX_EXPECTED,
                file_path,
                comp.span,
                "lowered probe component did not contain the inserted element rows".to_owned(),
            )
        })?;
        Ok(slice.to_vec())
    }

    fn edit_look(&self, element: ElementKey, property: &str, value: Option<&str>) -> Result<Vec<(ElementKey, Vec<ElementObjectRow>)>, Refused> {
        let snap = self.require_snapshot()?;
        let (checked_idx, comp) = self.component_of(snap, element.component)?;
        let file_path = self.file_path(snap, comp.file).to_owned();
        let elem_idx = usize::try_from(element.element).map_err(|_| {
            refuse(ids::SYNTAX_EXPECTED, &file_path, comp.span, format!("element index {} is out of range", element.element))
        })?;
        let located = find_element(&comp.view, elem_idx).ok_or_else(|| {
            refuse(
                ids::SYNTAX_EXPECTED,
                &file_path,
                comp.span,
                format!("component `{}` has no element at index {}", comp.name.text, element.element),
            )
        })?;
        let orig = located.element;

        if !is_editable_look_property(property) {
            return Err(refuse(
                ids::STYLE_UNKNOWN_PROPERTY,
                &file_path,
                orig.span,
                format!("`{property}` is not a look property"),
            ));
        }

        if let Some(raw_value) = value {
            if let Some(fast_rows) = self.try_fast_look(orig, element, elem_idx, &file_path, property, raw_value) {
                return Ok(vec![(element, fast_rows)]);
            }
            validate_single_literal_value(property, raw_value, &file_path, orig.span)?;
        }

        let orig_syn = self.find_syntax_element(&file_path, orig.span);
        let orig_source = self.source_text(&file_path);

        // Collect the element's own literal look attributes in written order,
        // applying the set or remove edit to `property`.
        let mut own_attrs: Vec<(String, String)> = Vec::new();
        let mut replaced = false;
        let mut preserved_dynamic_names: BTreeSet<String> = BTreeSet::new();
        if let (Some(syn_el), Some(src_text)) = (orig_syn, orig_source) {
            for attr in &syn_el.attributes {
                let name = attr.name.text.as_str();
                if !is_editable_look_property(name) {
                    continue;
                }
                if name == property {
                    if let Some(new_val) = value {
                        own_attrs.push((name.to_owned(), new_val.trim().to_owned()));
                        replaced = true;
                    }
                    continue;
                }
                if is_literal_expr(&attr.value)
                    && let Some((start, end)) = byte_range(src_text, attr.value.span)
                    && let Some(slice) = src_text.get(start..end)
                {
                    own_attrs.push((name.to_owned(), slice.to_owned()));
                } else {
                    preserved_dynamic_names.insert(name.to_owned());
                }
            }
        }
        if let Some(new_val) = value
            && !replaced
        {
            own_attrs.push((property.to_owned(), new_val.trim().to_owned()));
        }

        // Preserve any `::placeholder` literal part on an `input`.
        let mut placeholder_part_lines: Vec<(String, String)> = Vec::new();
        if let (Some(syn_el), Some(src_text)) = (orig_syn, orig_source) {
            for part in &syn_el.parts {
                if part.doubled && part.name.text == words::PLACEHOLDER {
                    for attr in &part.attributes {
                        if is_literal_expr(&attr.value)
                            && let Some((start, end)) = byte_range(src_text, attr.value.span)
                            && let Some(slice) = src_text.get(start..end)
                        {
                            placeholder_part_lines.push((attr.name.text.clone(), slice.to_owned()));
                        }
                    }
                }
            }
        }

        // Preserve original `checked=` expression so we can rewrite `_b` back to
        // the component's real checked condition after the single-element probe.
        let orig_checked = orig.attributes.iter().find(|attr| attr.name.text == words::CHECKED);
        let orig_checked_expr = orig_checked.and_then(|attr| match &attr.value {
            Shown::Bound(expr) | Shown::Fixed(expr) => Some(expr.clone()),
            _ => None,
        });
        let orig_role = orig_syn
            .and_then(|syn_el| syn_el.attributes.iter().find(|a| a.name.text == words::ROLE))
            .and_then(|attr| match &attr.value.kind {
                syn::ExprKind::Text(word) => Some(word.clone()),
                _ => None,
            })
            .or_else(|| orig_checked.map(|_| "radio".to_owned()));

        // Build the single-element probe file with theme, fonts, and visible styles.
        let preamble = self.probe_preamble(snap, &file_path);
        let wrapper_tag = if located.parent_is_stack { words::STACK } else { "column" };
        let mut probe_src = preamble.source.clone();
        probe_src.push_str(
            "routes _r\n  p \"/p\"\n\ncomponent _LoweringRoot\n  action _a\n  action _c(v: string)\n  view\n    for e in stack(_r) key=e.id\n      if e.name == \"p\"\n        _LoweringEdit(_b=false, _a=_a, _c=_c)\n\ncomponent _LoweringEdit\n  props\n    _b: boolean\n    _a: action\n    _c: action(string)\n  view\n    ",
        );
        probe_src.push_str(wrapper_tag);
        probe_src.push_str("\n      ");

        let is_text_element = orig.content.is_some()
            && orig.picture.is_none()
            && !orig.picture_placeholder
            && orig.picture_choices.is_none()
            && orig.runtime_picture.is_none()
            && orig.video.is_none()
            && orig.canvas.is_none()
            && orig.shader.is_none()
            && orig.model3d.is_none()
            && orig.scene3d.is_none()
            && orig.symbol.is_none()
            && orig.svg.is_none()
            && orig.input.is_none();

        let probe_tag = if orig.input.is_some() {
            words::INPUT
        } else if orig.paragraph() || is_text_element {
            words::TEXT
        } else if matches!(
            orig.tag.text.as_str(),
            "column" | "row" | "box" | "button" | "stack" | "scroll" | "spacer"
        ) {
            orig.tag.text.as_str()
        } else {
            // `image`, `video`, `canvas`, `symbol`, `svg`: non-text boxes.
            "box"
        };
        probe_src.push_str(probe_tag);

        if is_text_element {
            probe_src.push_str(" \"x\"");
        } else if orig.input.is_some() {
            probe_src.push_str(" value=\"x\" change=_c label=\"x\"");
            if orig.input.as_ref().is_some_and(|i| i.placeholder.is_some()) {
                probe_src.push_str(" placeholder=\"x\"");
            }
        } else if probe_tag == words::BUTTON {
            probe_src.push_str(" press=_a label=\"x\"");
        } else if orig.press.is_some() {
            probe_src.push_str(" press=_a");
        }

        if let Some(role) = &orig_role {
            probe_src.push_str(" role=\"");
            probe_src.push_str(role);
            probe_src.push('"');
        }
        if let Some(disabled) = &orig.disabled {
            match disabled {
                Shown::Fixed(Expr { kind: ExprKind::Boolean(true), .. }) => probe_src.push_str(" disabled=true"),
                Shown::Fixed(Expr { kind: ExprKind::Boolean(false), .. }) => probe_src.push_str(" disabled=false"),
                _ => probe_src.push_str(" disabled=_b"),
            }
        }
        if let Some(checked_attr) = orig_checked {
            match &checked_attr.value {
                Shown::Fixed(Expr { kind: ExprKind::Boolean(true), .. }) => probe_src.push_str(" checked=true"),
                Shown::Fixed(Expr { kind: ExprKind::Boolean(false), .. }) => probe_src.push_str(" checked=false"),
                _ => probe_src.push_str(" checked=_b"),
            }
        }
        if let Some(syn_el) = orig_syn
            && let Some(class_attr) = syn_el.attributes.iter().find(|a| a.name.text == words::CLASS)
        {
            match &class_attr.value.kind {
                syn::ExprKind::Name(style_name) => {
                    probe_src.push_str(" class=");
                    probe_src.push_str(style_name);
                }
                _ => {
                    return Err(refuse(
                        ids::STYLE_VALUE,
                        &file_path,
                        class_attr.value.span,
                        "conditional `class=` expressions cannot be lowered incrementally".to_owned(),
                    ));
                }
            }
        }
        for (k, v) in &own_attrs {
            probe_src.push(' ');
            probe_src.push_str(k);
            probe_src.push('=');
            probe_src.push_str(v);
        }
        probe_src.push('\n');
        if !placeholder_part_lines.is_empty() && orig.input.is_some() {
            probe_src.push_str("        ::placeholder\n");
            for (k, v) in &placeholder_part_lines {
                probe_src.push_str("          ");
                probe_src.push_str(k);
                probe_src.push('=');
                probe_src.push_str(v);
                probe_src.push('\n');
            }
        }
        let mut run_dynamic_names: Vec<BTreeSet<String>> = Vec::new();
        let mut run_own_names: Vec<Vec<String>> = Vec::new();
        if orig.paragraph() {
            for child in &orig.children {
                let ViewNode::Element(run) = child else { continue };
                let run_syn = orig_syn.and_then(|syn_el| {
                    syn_el.children.iter().find_map(|node| match node {
                        Node::Element(el) if el.span == run.span => Some(el),
                        _ => None,
                    })
                });
                let mut dyn_names: BTreeSet<String> = BTreeSet::new();
                let mut own_names: Vec<String> = Vec::new();
                probe_src.push_str("        text \"x\"");
                if let (Some(syn_run), Some(src_text)) = (run_syn, orig_source) {
                    for attr in &syn_run.attributes {
                        let name = attr.name.text.as_str();
                        if name == words::CLASS {
                            match &attr.value.kind {
                                syn::ExprKind::Name(style_name) => {
                                    probe_src.push_str(" class=");
                                    probe_src.push_str(style_name);
                                }
                                _ => {
                                    return Err(refuse(
                                        ids::STYLE_VALUE,
                                        &file_path,
                                        attr.value.span,
                                        "conditional `class=` expressions cannot be lowered incrementally".to_owned(),
                                    ));
                                }
                            }
                            continue;
                        }
                        if !is_editable_look_property(name) {
                            continue;
                        }
                        if is_literal_expr(&attr.value)
                            && let Some((start, end)) = byte_range(src_text, attr.value.span)
                            && let Some(slice) = src_text.get(start..end)
                        {
                            probe_src.push(' ');
                            probe_src.push_str(name);
                            probe_src.push('=');
                            probe_src.push_str(slice);
                            own_names.push(name.to_owned());
                        } else {
                            dyn_names.insert(name.to_owned());
                        }
                    }
                }
                probe_src.push('\n');
                run_dynamic_names.push(dyn_names);
                run_own_names.push(own_names);
            }
            if run_dynamic_names.is_empty() {
                probe_src.push_str("        text \"x\"\n");
            }
        }

        let (assets, drawings) = build_probe_assets(snap, &preamble.font_assets);
        let probe_checked = check_lowering_probe(&probe_src, &preamble.aux_files, &assets, &drawings)?;
        let probe_comp = probe_checked.components.iter().find(|c| c.name.text == "_LoweringEdit").ok_or_else(|| {
            refuse(ids::SYNTAX_EXPECTED, &file_path, orig.span, "probe produced no component".to_owned())
        })?;
        let Some(ViewNode::Element(checked_wrapper)) = probe_comp.view.first() else {
            return Err(refuse(ids::SYNTAX_EXPECTED, &file_path, orig.span, "probe produced no wrapper".to_owned()));
        };
        let Some(ViewNode::Element(mut probe_el)) = checked_wrapper.children.first().cloned() else {
            return Err(refuse(ids::SYNTAX_EXPECTED, &file_path, orig.span, "probe produced no element".to_owned()));
        };
        remap_probe_element_tokens(&mut probe_el, &probe_checked, &snap.program, &preamble);

        // Rewrite probe `_b` (`Prop(0)`) conditions in `Shown::Chosen` back to
        // the component's real `checked` condition expression.
        if let Some(real_checked) = orig_checked_expr.as_ref() {
            for attr in &mut probe_el.attributes {
                rewrite_probe_shown(&mut attr.value, real_checked);
                if let Some(disabled) = attr.disabled.as_mut() {
                    rewrite_probe_shown(disabled, real_checked);
                }
            }
        }

        // Splice the re-checked look attributes, face, and color-scheme into a
        // clone of the component's checked element.
        let mut edited_program = snap.program.clone();
        let target_comp = edited_program.components.get_mut(checked_idx).ok_or_else(|| {
            refuse(ids::SYNTAX_EXPECTED, &file_path, orig.span, "component not found in checked program".to_owned())
        })?;
        let target_el = find_element_mut(&mut target_comp.view, elem_idx).ok_or_else(|| {
            refuse(ids::SYNTAX_EXPECTED, &file_path, orig.span, "element not found in checked component".to_owned())
        })?;

        // Keep original non-look attributes (label, role, checked) and any
        // untouched dynamic look attributes (giving untouched dynamic overrides
        // precedence over style-sourced defaults from `probe_el`, while still
        // letting explicit `own_attrs` / edited `property` override them).
        let own_set_names: Vec<&str> = own_attrs.iter().map(|(k, _)| k.as_str()).collect();
        target_el.attributes = merge_probed_attributes(
            &target_el.attributes,
            probe_el.attributes,
            &preserved_dynamic_names,
            &own_set_names,
        );
        let is_face_prop = |name: &str| {
            matches!(name, words::FONT_FAMILY | words::FONT_STYLE | words::FONT_WEIGHT | words::FONT)
        };
        let parent_keeps_dynamic_face = preserved_dynamic_names.iter().any(|dyn_name| {
            is_face_prop(dyn_name)
                && !own_set_names.iter().any(|own| attrs_overlap(own, dyn_name))
        });
        if parent_keeps_dynamic_face && is_face_prop(property) {
            return Err(refuse(
                ids::SYNTAX_EXPECTED,
                &file_path,
                orig.span,
                format!("cannot lower `{property}` edit alongside dynamic font properties"),
            ));
        }
        if !parent_keeps_dynamic_face {
            target_el.face = probe_el.face;
            target_el.face_from = probe_el.face_from;
        }
        target_el.scheme = probe_el.scheme;

        // Propagate paragraph typography edits into each child run while
        // preserving each run's own content, handlers, and dynamic overrides
        // (including untouched dynamic `PARAGRAPH_INHERITED` properties on the
        // paragraph itself, UNIV-8374).
        if orig.paragraph() && !run_dynamic_names.is_empty() {
            let paragraph_inherited_dynamic: Vec<String> = preserved_dynamic_names
                .iter()
                .filter(|name| {
                    (words::PARAGRAPH_INHERITED.contains(&name.as_str())
                        || *name == words::FONT
                        || *name == words::COLOR_PROPERTY)
                        && !own_set_names.iter().any(|own| attrs_overlap(own, name))
                })
                .cloned()
                .collect();
            let mut probe_runs = probe_el.children.into_iter().filter_map(|node| match node {
                ViewNode::Element(el) => Some(el),
                _ => None,
            });
            let mut run_idx: usize = 0;
            for child in &mut target_el.children {
                let ViewNode::Element(target_run) = child else { continue };
                let Some(probe_run) = probe_runs.next() else { break };
                let mut effective_dyn: BTreeSet<String> = run_dynamic_names.get(run_idx).cloned().unwrap_or_default();
                for name in &paragraph_inherited_dynamic {
                    effective_dyn.insert(name.clone());
                }
                let own_names: Vec<&str> = run_own_names
                    .get(run_idx)
                    .map(|names| names.iter().map(String::as_str).collect())
                    .unwrap_or_default();
                target_run.attributes = merge_probed_attributes(
                    &target_run.attributes,
                    probe_run.attributes,
                    &effective_dyn,
                    &own_names,
                );
                // Check dynamic-face preservation per font property (UNIV-8400):
                // a literal `font-family` on a run does not override a dynamic
                // `font-weight` on the same run.
                let keeps_dynamic_face = effective_dyn.iter().any(|dyn_name| {
                    is_face_prop(dyn_name)
                        && !own_names.iter().any(|own| attrs_overlap(own, dyn_name))
                });
                if keeps_dynamic_face
                    && is_face_prop(property)
                    && !own_names.iter().any(|own| attrs_overlap(own, property))
                {
                    return Err(refuse(
                        ids::SYNTAX_EXPECTED,
                        &file_path,
                        orig.span,
                        format!("cannot lower `{property}` edit on paragraph with dynamic-face child run"),
                    ));
                }
                if !keeps_dynamic_face {
                    target_run.face = probe_run.face;
                    target_run.face_from = probe_run.face_from;
                }
                target_run.scheme = probe_run.scheme;
                run_idx = run_idx.saturating_add(1);
            }
        }

        let lowered = emit::lower_component_elements(&edited_program, element.component, &self.header(snap))?;
        Ok(self.diff_component(element, lowered))
    }

    fn require_snapshot(&self) -> Result<&Snapshot, Refused> {
        self.snapshot.as_deref().ok_or_else(|| {
            refuse(
                ids::SYNTAX_EXPECTED,
                "",
                Span::default(),
                "lowering requires a ForHost built with emit_for_host".to_owned(),
            )
        })
    }

    fn component_of<'a>(&self, snap: &'a Snapshot, component: ComponentId) -> Result<(usize, &'a ComponentDecl), Refused> {
        let checked_idx = snap.component_map.get(&component).copied().ok_or_else(|| {
            refuse(
                ids::SYNTAX_EXPECTED,
                "",
                Span::default(),
                format!("unknown component id {}", component.0),
            )
        })?;
        let decl = snap.program.components.get(checked_idx).ok_or_else(|| {
            refuse(
                ids::SYNTAX_EXPECTED,
                "",
                Span::default(),
                format!("component id {} missing from checked program", component.0),
            )
        })?;
        Ok((checked_idx, decl))
    }

    fn file_path<'a>(&self, snap: &'a Snapshot, file: checked::FileId) -> &'a str {
        snap.program.files.get(file.0).map_or("", |f| f.path.as_str())
    }

    fn header<'a>(&self, snap: &'a Snapshot) -> Header<'a> {
        Header {
            app: snap.header_app.as_str(),
            experience: snap.header_experience.as_str(),
            version: snap.header_version,
        }
    }

    fn source_text(&self, normalized_path: &str) -> Option<&str> {
        self.parsed_sources().iter().find(|p| p.path == normalized_path).map(|p| p.source.as_str())
    }

    fn find_syntax_element(&self, normalized_path: &str, span: Span) -> Option<&syn::Element> {
        let parsed = self.parsed_sources().iter().find(|p| p.path == normalized_path)?;
        for decl in &parsed.file.declarations {
            if let Declaration::Component(comp) = decl {
                for member in &comp.members {
                    if let syn::Member::View { nodes, .. } = member
                        && let Some(found) = find_syn_element_in_nodes(nodes, span)
                    {
                        return Some(found);
                    }
                }
            }
        }
        None
    }

    /// O(1) direct literal fast path for common 120Hz interactive look edits
    /// (spacing, sizing, gap, opacity, corner radius, flex grow/shrink, z-index,
    /// and solid background colors when paint rows already exist). Returns
    /// `None` whenever anything needs full probe/emit lowering (expressions,
    /// theme tokens, invalid literals, structural paint changes, paragraphs,
    /// transitions/animations, or CSS shorthand/longhand cascade conflicts).
    fn try_fast_look(
        &self,
        orig: &ElementDecl,
        element: ElementKey,
        elem_idx: usize,
        file_path: &str,
        property: &str,
        raw_value: &str,
    ) -> Option<Vec<ElementObjectRow>> {
        if orig.paragraph()
            || orig.disabled.is_some()
            || orig.symbol.is_some()
            || orig.svg.is_some()
            || orig.input.is_some()
            || orig.tag.text == "scroll"
        {
            return None;
        }
        // Reject elements with transitions/animations/checked branches, or any
        // disabled-variant overlapping look attribute (which needs `:disabled`
        // state handling). Dynamic/environed overlapping attributes from a style
        // or replaced own attr are cleanly superseded by writing a literal here,
        // provided no later own attribute overrides `property` (checked below).
        if orig.attributes.iter().any(|attr| {
            let name = attr.name.text.as_str();
            name == words::CHECKED
                || name == words::TRANSITION
                || name == words::ANIMATION
                || (attrs_overlap(name, property) && attr.disabled.is_some())
        }) {
            return None;
        }
        // Ensure no conditional `class=` and no overlapping own attribute that
        // either appears after `property` or is an untouched dynamic longhand
        // under a shorthand edit. Also track whether `property` is already
        // written on the element's own line so constant order matches full
        // checker + emitter output.
        let mut on_own_line = false;
        if let Some(syn_el) = self.find_syntax_element(file_path, orig.span) {
            let mut seen_target = false;
            for attr in &syn_el.attributes {
                let name = attr.name.text.as_str();
                if name == words::CLASS && !matches!(attr.value.kind, syn::ExprKind::Name(_)) {
                    return None;
                }
                if name == property {
                    seen_target = true;
                    on_own_line = true;
                } else if attrs_overlap(name, property) && (seen_target || !is_literal_expr(&attr.value)) {
                    return None;
                }
            }
        }

        let trimmed = raw_value.trim();
        let pairs: Vec<(&'static str, primer_plan::Value)> = parse_fast_look_values(property, trimmed)?;
        let baseline_rows = self.baseline.get(&element.component)?.get(elem_idx)?;
        if baseline_rows.is_empty() {
            return None;
        }
        // Replacing a runtime-bound attribute (e.g. a theme token `night` or
        // `calc(env(...))`) with a static literal can remove row 0's `ObjectId`
        // unless another non-overlapping binding (`id`, `press`, bound content,
        // or another dynamic attribute) still keeps the element addressed.
        let is_static_shown = |shown: &Shown| {
            matches!(
                shown,
                Shown::Fixed(_)
                    | Shown::Percent(_)
                    | Shown::Keyword(_)
                    | Shown::Sides(_)
                    | Shown::Unset
            ) || matches!(shown, Shown::Color(c) if c.dark.is_none())
        };
        let replaces_dynamic = orig
            .attributes
            .iter()
            .any(|attr| attrs_overlap(&attr.name.text, property) && !is_static_shown(&attr.value));
        if replaces_dynamic && baseline_rows.iter().any(|r| r.object.is_some()) {
            let kept_by_other = orig.id.is_some()
                || orig.press.is_some()
                || matches!(orig.content, Some(Content::Bound(_)))
                || orig.attributes.iter().any(|attr| {
                    !attrs_overlap(&attr.name.text, property) && !is_static_shown(&attr.value)
                });
            if !kept_by_other {
                return None;
            }
        }

        let keys = emit::look::Keys::find().ok()?;
        let layout_type = keys.get("LayoutCssStyleBase");
        let style_type = keys.get("LayoutComponentStyleBase");
        let fill_type = keys.get("FillBase");
        let solid_type = keys.get("SolidColorBase");
        let style_id_key = keys.get("LayoutComponentBase::styleIdPropertyKey");
        let link_corner_key = keys.get("LayoutComponentStyleBase::linkCornerRadiusPropertyKey");
        let unlinks_corners = matches!(
            property,
            "border-top-left-radius"
                | "border-top-right-radius"
                | "border-bottom-right-radius"
                | "border-bottom-left-radius"
        );

        let mut rows = baseline_rows.clone();
        if unlinks_corners {
            let style_idx = rows.iter().position(|r| r.kind == style_type)?;
            let style_consts = &mut rows[style_idx].constants;
            if !style_consts.iter().any(|c| c.property == link_corner_key) {
                style_consts.insert(
                    0,
                    ConstantRow {
                        property: link_corner_key,
                        value: EngineValue::Bool(false),
                    },
                );
            }
        }
        for (sub_prop_name, plan_val) in &pairs {
            let prop = emit::look::property(sub_prop_name)?;
            for aim in prop.aims {
                let row_idx = match aim.record {
                    emit::look::Record::Element => 0,
                    emit::look::Record::Layout => rows.iter().position(|r| r.kind == layout_type)?,
                    emit::look::Record::Style => rows.iter().position(|r| r.kind == style_type)?,
                    emit::look::Record::Background => {
                        let fill_pos = rows
                            .iter()
                            .enumerate()
                            .find(|(_, r)| r.kind == fill_type && r.parent == Some(0))
                            .map(|(i, _)| u32::try_from(i).ok())??;
                        rows.iter()
                            .position(|r| r.kind == solid_type && r.parent == Some(fill_pos))?
                    }
                    _ => return None,
                };
                let key = keys.get(aim.key);
                let written = aim.kind.written(plan_val)?;
                let engine_val = written_to_engine_value(key, written);
                let constants = &mut rows[row_idx].constants;
                if on_own_line {
                    if let Some(existing) = constants.iter_mut().find(|c| c.property == key) {
                        existing.value = engine_val;
                        continue;
                    }
                } else if let Some(pos) = constants.iter().position(|c| c.property == key) {
                    constants.remove(pos);
                }
                let row = ConstantRow {
                    property: key,
                    value: engine_val,
                };
                if aim.record == emit::look::Record::Element
                    && let Some(style_pos) = constants.iter().position(|c| c.property == style_id_key)
                {
                    constants.insert(style_pos, row);
                } else {
                    constants.push(row);
                }
            }
        }
        Some(rows)
    }

    /// Builds the `theme`, `font`, and `style` preamble visible to `file_path`.
    ///
    /// When the program has scoped private theme tokens (or `file_path` does
    /// not see a public theme), already-checked styles are isolated into one
    /// synthetic external package per distinct `owner_scope` (`_lowering_styles_0`,
    /// `_lowering_styles_1`, …) carrying only that scope's private tokens:
    /// imported styles keep access to their own defining scope's private tokens
    /// without colliding across packages, while newly authored edits in
    /// `_lowering.pr` still fail closed on private tokens from other scopes.
    fn probe_preamble(&self, snap: &Snapshot, file_path: &str) -> ProbePreamble {
        let mut out = String::new();
        let mut aux_files: Vec<(String, String)> = Vec::new();
        let mut pkg_to_scope: Vec<(String, String)> = Vec::new();
        let file_id = snap
            .program
            .files
            .iter()
            .position(|f| !f.is_library() && f.path == file_path)
            .map(checked::FileId);
        let target_file_scope = file_id.map(|fid| format!("file:{}", fid.0));
        let theme_visible = file_id.is_some_and(|fid| snap.program.theme_visible_files.contains(&fid));

        let format_theme_block = |header: &str, entries: &[(&str, &checked::Colors)]| -> Option<String> {
            if entries.is_empty() {
                return None;
            }
            let mut t = String::from(header);
            t.push('\n');
            let mut seen_names: BTreeSet<&str> = BTreeSet::new();
            let mut count = 0usize;
            for &(name, colors) in entries {
                if !seen_names.insert(name) {
                    continue;
                }
                count = count.saturating_add(1);
                t.push_str("  ");
                t.push_str(name);
                t.push_str(" = ");
                match &colors.dark {
                    Some(dark) => {
                        t.push_str("\"light-dark(");
                        t.push_str(&colors.light);
                        t.push_str(", ");
                        t.push_str(dark);
                        t.push_str(")\"\n");
                    }
                    None => {
                        t.push_str(&colors.light);
                        t.push('\n');
                    }
                }
            }
            if count == 0 {
                None
            } else {
                t.push('\n');
                Some(t)
            }
        };

        let public_tokens: Vec<(&str, &checked::Colors)> = snap
            .program
            .tokens
            .iter()
            .enumerate()
            .filter_map(|(idx, tok)| {
                let scope = snap.program.token_scopes.get(idx).and_then(|s| s.as_deref());
                scope.is_none().then_some((tok.name.text.as_str(), &tok.colors))
            })
            .collect();
        let tokens_for_scope = |scope_key: &str| -> Vec<(&str, &checked::Colors)> {
            snap.program
                .tokens
                .iter()
                .enumerate()
                .filter_map(|(idx, tok)| {
                    let scope = snap.program.token_scopes.get(idx).and_then(|s| s.as_deref());
                    (scope == Some(scope_key)).then_some((tok.name.text.as_str(), &tok.colors))
                })
                .collect()
        };
        let file_private_tokens: Vec<(&str, &checked::Colors)> = target_file_scope
            .as_deref()
            .map(&tokens_for_scope)
            .unwrap_or_default();
        let has_private_tokens = snap.program.token_scopes.iter().any(Option::is_some);

        let style_items = collect_visible_styles(&snap.program, file_id);
        let isolate_styles = !style_items.is_empty()
            && !snap.program.tokens.is_empty()
            && (!theme_visible || has_private_tokens);
        if isolate_styles {
            let mut scope_to_pkg: BTreeMap<String, String> = BTreeMap::new();
            for item in &style_items {
                if !scope_to_pkg.contains_key(&item.owner_scope) {
                    let pkg_name = format!("_lowering_styles_{}", pkg_to_scope.len());
                    scope_to_pkg.insert(item.owner_scope.clone(), pkg_name.clone());
                    pkg_to_scope.push((pkg_name, item.owner_scope.clone()));
                }
            }

            // `use` lines must appear at the top of `_lowering.pr`, grouped by synthetic package.
            let mut root_uses: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for item in &style_items {
                if item.is_local_binding
                    && let Some(pkg_name) = scope_to_pkg.get(&item.owner_scope)
                {
                    root_uses.entry(pkg_name.clone()).or_default().push(item.name.clone());
                }
            }
            for (pkg_name, names) in &root_uses {
                out.push_str("use ");
                out.push_str(&names.join(", "));
                out.push_str(" from \"");
                out.push_str(pkg_name);
                out.push_str("\"\n");
            }
            if !root_uses.is_empty() {
                out.push('\n');
            }

            if !file_private_tokens.is_empty() {
                if theme_visible
                    && let Some(pub_src) = format_theme_block("export theme", &public_tokens)
                {
                    aux_files.push(("_lowering_public".to_owned(), pub_src));
                    if let Some(t) = format_theme_block("theme from \"_lowering_public\"", &file_private_tokens) {
                        out.push_str(&t);
                    }
                } else if let Some(t) = format_theme_block("theme", &file_private_tokens) {
                    out.push_str(&t);
                }
                // Exporting a marker declaration in `_lowering.pr` keeps its unexported
                // `theme` file-private (`File(0)`) so it never shadows public tokens
                // inside isolated `_lowering_styles_*` packages.
                out.push_str("export style __nux_lowering_file_marker\n  opacity = 1\n\n");
            } else if theme_visible
                && let Some(t) = format_theme_block("theme", &public_tokens)
            {
                out.push_str(&t);
            }

            for (pkg_name, scope_key) in &pkg_to_scope {
                let mut aux = String::new();
                let mut pkg_uses: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for item in &style_items {
                    if item.owner_scope == *scope_key
                        && let Some((base_name, base_scope)) = &item.base
                        && base_scope != scope_key
                        && let Some(base_pkg) = scope_to_pkg.get(base_scope)
                    {
                        let list = pkg_uses.entry(base_pkg.clone()).or_default();
                        if !list.contains(base_name) {
                            list.push(base_name.clone());
                        }
                    }
                }
                for (base_pkg, names) in &pkg_uses {
                    aux.push_str("use ");
                    aux.push_str(&names.join(", "));
                    aux.push_str(" from \"");
                    aux.push_str(base_pkg);
                    aux.push_str("\"\n");
                }
                if !pkg_uses.is_empty() {
                    aux.push('\n');
                }
                let scope_tokens = tokens_for_scope(scope_key);
                if let Some(t) = format_theme_block("theme", &scope_tokens) {
                    aux.push_str(&t);
                }
                for item in &style_items {
                    if item.owner_scope != *scope_key {
                        continue;
                    }
                    aux.push_str("export style ");
                    aux.push_str(&item.name);
                    if let Some((base_name, _)) = &item.base {
                        aux.push_str(" from ");
                        aux.push_str(base_name);
                    }
                    aux.push_str(&item.body);
                    aux.push_str("\n\n");
                }
                aux_files.push((pkg_name.clone(), aux));
            }
        } else {
            let mut merged_tokens: Vec<(&str, &checked::Colors)> = file_private_tokens;
            if theme_visible {
                merged_tokens.extend(public_tokens);
            }
            if let Some(t) = format_theme_block("theme", &merged_tokens) {
                out.push_str(&t);
            }
        }

        // Fonts are visible across the folder.
        let mut font_assets: Vec<String> = Vec::new();
        let mut seen_fonts: BTreeSet<String> = BTreeSet::new();
        for parsed in self.parsed_sources() {
            for decl in &parsed.file.declarations {
                if let Declaration::Font(font) = decl
                    && seen_fonts.insert(font.name.text.clone())
                    && let Some((start, end)) = byte_range(&parsed.source, font.span)
                    && let Some(slice) = parsed.source.get(start..end)
                {
                    out.push_str(slice);
                    out.push_str("\n\n");
                    for face in &font.faces {
                        font_assets.push(face.path.text.clone());
                    }
                }
            }
        }

        if !isolate_styles {
            for item in style_items {
                out.push_str("style ");
                out.push_str(&item.name);
                if let Some((base_name, _)) = &item.base {
                    out.push_str(" from ");
                    out.push_str(base_name);
                }
                out.push_str(&item.body);
                out.push_str("\n\n");
            }
        }

        ProbePreamble {
            source: out,
            aux_files,
            pkg_to_scope,
            target_file_scope,
            isolated: isolate_styles,
            font_assets,
        }
    }

    /// Returns `target` first, followed by every other element in the same
    /// component whose lowered [`ElementObjectRow`]s differ from the baseline.
    fn diff_component(&self, target: ElementKey, lowered: Vec<Vec<ElementObjectRow>>) -> Vec<(ElementKey, Vec<ElementObjectRow>)> {
        let baseline = self.baseline.get(&target.component);
        let mut out = Vec::new();
        let target_idx = usize::try_from(target.element).unwrap_or(usize::MAX);
        if let Some(rows) = lowered.get(target_idx) {
            out.push((target, rows.clone()));
        }
        for (idx, rows) in lowered.into_iter().enumerate() {
            if idx == target_idx {
                continue;
            }
            let same = baseline.and_then(|base| base.get(idx)).is_some_and(|base| *base == rows);
            if !same {
                let key = ElementKey {
                    component: target.component,
                    element: u32::try_from(idx).unwrap_or(u32::MAX),
                };
                out.push((key, rows));
            }
        }
        out
    }
}

struct ProbePreamble {
    source: String,
    aux_files: Vec<(String, String)>,
    pkg_to_scope: Vec<(String, String)>,
    target_file_scope: Option<String>,
    isolated: bool,
    font_assets: Vec<String>,
}

struct ProbeStyleItem {
    name: String,
    base: Option<(String, String)>,
    body: String,
    owner_scope: String,
    is_local_binding: bool,
}

/// Returns visible styles in parent-before-child order along with each style's
/// defining scope (`owner_scope`) so isolated probes can place each scope's
/// styles into a separate synthetic package with only that scope's private tokens.
fn collect_visible_styles(program: &Checked, file_id: Option<checked::FileId>) -> Vec<ProbeStyleItem> {
    let Some(fid) = file_id else {
        return Vec::new();
    };
    let Some(bindings) = program.file_styles.get(fid.0) else {
        return Vec::new();
    };
    let default_scope = format!("file:{}", fid.0);
    let mut reserved: BTreeSet<String> = bindings.iter().map(|(name, _)| name.clone()).collect();
    let mut base_info: BTreeMap<usize, (String, String)> = BTreeMap::new();
    let mut out: Vec<ProbeStyleItem> = Vec::new();

    let ensure_base_iter = |root_base: usize,
                            reserved: &mut BTreeSet<String>,
                            base_info: &mut BTreeMap<usize, (String, String)>,
                            out: &mut Vec<ProbeStyleItem>|
     -> Option<(String, String)> {
        if let Some(existing) = base_info.get(&root_base) {
            return Some(existing.clone());
        }
        let mut chain: Vec<usize> = Vec::new();
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        let mut cur = Some(root_base);
        while let Some(id) = cur {
            if base_info.contains_key(&id) || !seen.insert(id) {
                break;
            }
            let Some(style) = program.probe_styles.get(id) else {
                break;
            };
            chain.push(id);
            cur = style.base;
        }
        for id in chain.into_iter().rev() {
            let Some(style) = program.probe_styles.get(id) else {
                continue;
            };
            let parent = style.base.and_then(|parent_id| base_info.get(&parent_id).cloned());
            let mut synthetic = format!("__nux_probe_base_{id}");
            while !reserved.insert(synthetic.clone()) {
                synthetic.push('_');
            }
            let owner_scope = style.owner_scope.clone().unwrap_or_else(|| default_scope.clone());
            out.push(ProbeStyleItem {
                name: synthetic.clone(),
                base: parent,
                body: style.body.clone(),
                owner_scope: owner_scope.clone(),
                is_local_binding: false,
            });
            base_info.insert(id, (synthetic, owner_scope));
        }
        base_info.get(&root_base).cloned()
    };

    for (local_name, style_id) in bindings {
        let Some(style) = program.probe_styles.get(*style_id) else {
            continue;
        };
        let parent = style
            .base
            .and_then(|parent_id| ensure_base_iter(parent_id, &mut reserved, &mut base_info, &mut out));
        let owner_scope = style.owner_scope.clone().unwrap_or_else(|| default_scope.clone());
        out.push(ProbeStyleItem {
            name: local_name.clone(),
            base: parent,
            body: style.body.clone(),
            owner_scope,
            is_local_binding: true,
        });
    }
    out
}

fn strip_nux_suffix(path: &str) -> &str {
    path.strip_suffix(words::SOURCE_EXTENSION).unwrap_or(path)
}

fn written_to_engine_value(key: u16, written: primer_plan::property::Written) -> EngineValue {
    match written {
        primer_plan::property::Written::Number(v) => EngineValue::Number(v),
        primer_plan::property::Written::Unsigned(v) => {
            let is_bool = crate::emit::engine_keys::property_field_type(key)
                == Some(crate::emit::engine_keys::CoreFieldType::Bool);
            if is_bool {
                EngineValue::Bool(v != 0)
            } else {
                EngineValue::Unsigned(v)
            }
        }
        primer_plan::property::Written::Bool(v) => EngineValue::Bool(v),
        primer_plan::property::Written::Color(v) => EngineValue::Color(v),
        primer_plan::property::Written::Text(v) => EngineValue::Text(v),
    }
}

fn unquote_simple_string(raw: &str) -> Option<&str> {
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        if inner.contains('"') || inner.contains('\\') || inner.contains('{') || inner.contains('\n') {
            return None;
        }
        Some(inner)
    } else {
        None
    }
}

fn parse_finite_number(raw: &str) -> Option<f64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+')) {
        return None;
    }
    // Reject bare leading '+' or trailing '.' which Nux syntax rejects.
    if raw.starts_with('+') || raw.ends_with('.') || raw.starts_with('.') || raw.starts_with("-.") {
        return None;
    }
    let v = raw.parse::<f64>().ok()?;
    v.is_finite().then_some(v)
}

/// Parses a single literal length (`16`, `16.5`, `-8`, `"50%"`) into a
/// `primer_plan::Value`. Rejects bare percentages (which Nux requires in
/// quotes), `px`, `rem`, `em`, `calc(...)`, `auto`, `none`, and any non-literal
/// syntax so the full lowering path validates or refuses them.
fn parse_fast_length_token(raw: &str, non_negative: bool) -> Option<primer_plan::Value> {
    if let Some(quoted) = unquote_simple_string(raw) {
        let token = quoted.trim();
        let pct = token.strip_suffix('%')?;
        let v = parse_finite_number(pct)?;
        if non_negative && v < 0.0 {
            return None;
        }
        return Some(primer_plan::Value::Text(format!("{v}%")));
    }
    let v = parse_finite_number(raw)?;
    if non_negative && v < 0.0 {
        return None;
    }
    Some(primer_plan::Value::Number(primer_plan::Number::new(v)?))
}

fn parse_fast_edge_part(part: &str, non_negative: bool) -> Option<primer_plan::Value> {
    if let Some(pct) = part.strip_suffix('%') {
        let v = parse_finite_number(pct)?;
        if non_negative && v < 0.0 {
            return None;
        }
        return Some(primer_plan::Value::Text(format!("{v}%")));
    }
    let v = parse_finite_number(part)?;
    if non_negative && v < 0.0 {
        return None;
    }
    Some(primer_plan::Value::Number(primer_plan::Number::new(v)?))
}

fn parse_fast_edges(raw: &str, non_negative: bool) -> Option<[primer_plan::Value; 4]> {
    if let Some(single) = parse_fast_length_token(raw, non_negative) {
        return Some([single.clone(), single.clone(), single.clone(), single]);
    }
    let inner = unquote_simple_string(raw)?;
    let parts: Vec<&str> = inner.split_whitespace().collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut vals = Vec::with_capacity(parts.len());
    for part in parts {
        vals.push(parse_fast_edge_part(part, non_negative)?);
    }
    match vals.as_slice() {
        [a] => Some([a.clone(), a.clone(), a.clone(), a.clone()]),
        [v, h] => Some([v.clone(), h.clone(), v.clone(), h.clone()]),
        [t, h, b] => Some([t.clone(), h.clone(), b.clone(), h.clone()]),
        [t, r, b, l] => Some([t.clone(), r.clone(), b.clone(), l.clone()]),
        _ => None,
    }
}

fn parse_fast_opaque_hex_color(raw: &str) -> Option<primer_plan::Value> {
    let inner = unquote_simple_string(raw).unwrap_or(raw).trim();
    let hex = inner.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let alpha = match hex.len() {
        3 | 6 => 0xFFu8,
        4 => {
            let a = u8::from_str_radix(&hex[3..4], 16).ok()?;
            a * 17
        }
        8 => u8::from_str_radix(&hex[6..8], 16).ok()?,
        _ => return None,
    };
    // Zero-alpha backgrounds may drop the Fill/SolidColor rows; let full
    // lowering decide structural paint changes.
    if alpha == 0 {
        return None;
    }
    Some(primer_plan::Value::Text(inner.to_owned()))
}

fn parse_fast_look_values(property: &str, trimmed: &str) -> Option<Vec<(&'static str, primer_plan::Value)>> {
    match property {
        "opacity" => {
            let v = parse_finite_number(trimmed)?;
            if !(0.0..=1.0).contains(&v) {
                return None;
            }
            Some(vec![("opacity", primer_plan::Value::Number(primer_plan::Number::new(v)?))])
        }
        "padding" => {
            let [t, r, b, l] = parse_fast_edges(trimmed, true)?;
            Some(vec![
                ("padding-top", t),
                ("padding-right", r),
                ("padding-bottom", b),
                ("padding-left", l),
            ])
        }
        "margin" => {
            let [t, r, b, l] = parse_fast_edges(trimmed, false)?;
            Some(vec![
                ("margin-top", t),
                ("margin-right", r),
                ("margin-bottom", b),
                ("margin-left", l),
            ])
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left"
        | "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height"
        | "gap" | "row-gap" | "column-gap"
        | "border-radius" | "border-top-left-radius" | "border-top-right-radius"
        | "border-bottom-right-radius" | "border-bottom-left-radius" => {
            let val = parse_fast_length_token(trimmed, true)?;
            let name = emit::look::property(property)?.name;
            Some(vec![(name, val)])
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            let val = parse_fast_length_token(trimmed, false)?;
            let name = emit::look::property(property)?.name;
            Some(vec![(name, val)])
        }
        "flex-grow" | "flex-shrink" => {
            let v = parse_finite_number(trimmed)?;
            if v < 0.0 {
                return None;
            }
            let name = emit::look::property(property)?.name;
            Some(vec![(name, primer_plan::Value::Number(primer_plan::Number::new(v)?))])
        }
        "z-index" => {
            let v = parse_finite_number(trimmed)?;
            if v.fract() != 0.0 {
                return None;
            }
            Some(vec![("z-index", primer_plan::Value::Number(primer_plan::Number::new(v)?))])
        }
        "background-color" => {
            let val = parse_fast_opaque_hex_color(trimmed)?;
            Some(vec![("background-color", val)])
        }
        _ => None,
    }
}

fn is_editable_look_property(property: &str) -> bool {
    words::takes(property).is_some() || property == words::COLOR_SCHEME
}

fn is_probe_managed_attr(name: &str) -> bool {
    words::takes(name).is_some()
        || name == words::PLACEHOLDER_COLOR
        || words::ACTIVE_KEYS.contains(&name)
}

fn attrs_overlap(a: &str, b: &str) -> bool {
    a == b
        || words::longhands(a).is_some_and(|sides| sides.contains(&b))
        || words::longhands(b).is_some_and(|sides| sides.contains(&a))
        || (a == words::FONT && matches!(b, words::FONT_SIZE | words::FONT_WEIGHT))
        || (b == words::FONT && matches!(a, words::FONT_SIZE | words::FONT_WEIGHT))
        || (a == "flex" && matches!(b, "flex-grow" | "flex-shrink" | "flex-basis"))
        || (b == "flex" && matches!(a, "flex-grow" | "flex-shrink" | "flex-basis"))
}

fn merge_probed_attributes(
    original: &[AttributeDecl],
    probed: Vec<AttributeDecl>,
    preserved_dynamic_names: &BTreeSet<String>,
    own_set_names: &[&str],
) -> Vec<AttributeDecl> {
    let mut merged: Vec<AttributeDecl> = Vec::new();
    let mut kept_dynamic: Vec<String> = Vec::new();
    for attr in original {
        let name = attr.name.text.as_str();
        if !is_probe_managed_attr(name) {
            merged.push(attr.clone());
        } else if preserved_dynamic_names.iter().any(|dyn_name| attrs_overlap(dyn_name, name))
            && !own_set_names.iter().any(|own| attrs_overlap(own, name))
        {
            kept_dynamic.push(attr.name.text.clone());
            merged.push(attr.clone());
        }
    }
    for attr in probed {
        if is_probe_managed_attr(&attr.name.text)
            && !kept_dynamic.iter().any(|kept| attrs_overlap(kept, &attr.name.text))
        {
            merged.push(attr);
        }
    }
    merged
}

fn build_probe_assets<'a>(snap: &'a Snapshot, font_assets: &'a [String]) -> (Vec<Asset<'a>>, Vec<crate::Drawing<'a>>) {
    let mut seen: BTreeSet<&'a str> = BTreeSet::new();
    let mut assets: Vec<Asset<'a>> = Vec::new();
    for asset in &snap.program.assets {
        if seen.insert(asset.path.as_str()) {
            assets.push(Asset { path: asset.path.as_str(), kind: asset.kind, bytes: asset.bytes });
        }
    }
    for path in font_assets {
        if seen.insert(path.as_str()) {
            assets.push(Asset { path: path.as_str(), kind: AssetKind::Font, bytes: 0 });
        }
    }
    let drawings: Vec<crate::Drawing<'a>> = snap
        .program
        .drawings
        .iter()
        .map(|d| crate::Drawing {
            set: d.set.as_str(),
            name: d.name.as_str(),
            width: d.width,
            height: d.height,
            body: d.body.as_str(),
        })
        .collect();
    (assets, drawings)
}

/// Checks an incremental lowering probe (`_lowering.pr`), passing any isolated
/// `_lowering_styles_*` / `_lowering_public` modules as synthetic external
/// packages so each defining scope's private theme tokens stay isolated from
/// both `_lowering.pr`'s editable scope and other packages' private tokens.
fn check_lowering_probe(
    probe_src: &str,
    aux_files: &[(String, String)],
    assets: &[Asset<'_>],
    drawings: &[crate::Drawing<'_>],
) -> Result<Checked, Refused> {
    if aux_files.is_empty() {
        return check_in(&[("_lowering.pr", probe_src)], assets, drawings, "_lowering.pr");
    }
    let prefixes: Vec<&str> = aux_files.iter().map(|(name, _)| name.as_str()).collect();
    let package_modules: Vec<crate::ExternalModule<'_>> = aux_files
        .iter()
        .map(|(name, src)| crate::ExternalModule {
            specifier: name.as_str(),
            aliases: &[],
            package: name.as_str(),
            internal_path: "main",
            public: true,
            text: src.as_str(),
        })
        .collect();
    let external = crate::ExternalPackages {
        prefixes: &prefixes,
        modules: &[],
        package_modules: &package_modules,
        direct_dependencies: &[],
        assets: &[],
    };
    crate::check_with_options(
        &[("_lowering.pr", probe_src)],
        crate::CheckOptions {
            assets,
            drawings,
            external,
            ..crate::CheckOptions::default()
        },
        "_lowering.pr",
    )
}

fn is_literal_expr(expr: &syn::Expr) -> bool {
    match &expr.kind {
        syn::ExprKind::Number(_)
        | syn::ExprKind::Percent(_)
        | syn::ExprKind::Rem(_)
        | syn::ExprKind::Duration { .. }
        | syn::ExprKind::Time { .. }
        | syn::ExprKind::TimeOfDay { .. }
        | syn::ExprKind::Text(_)
        | syn::ExprKind::Color(_)
        | syn::ExprKind::Boolean(_)
        | syn::ExprKind::None => true,
        syn::ExprKind::Negative(inner) => is_literal_expr(inner),
        syn::ExprKind::Name(_)
        | syn::ExprKind::Field { .. }
        | syn::ExprKind::Index { .. }
        | syn::ExprKind::QualifiedCall { .. }
        | syn::ExprKind::Is { .. }
        | syn::ExprKind::Template(_)
        | syn::ExprKind::If { .. }
        | syn::ExprKind::Match { .. }
        | syn::ExprKind::Call { .. }
        | syn::ExprKind::Not(_)
        | syn::ExprKind::Binary { .. }
        | syn::ExprKind::List(_)
        | syn::ExprKind::Lambda { .. } => false,
    }
}

fn validate_single_literal_value(property: &str, value: &str, file: &str, at: Span) -> Result<(), Refused> {
    let trimmed = value.trim();
    if !is_attribute_name(property) || trimmed.is_empty() || trimmed.contains('\n') || trimmed.contains('\r') {
        return Err(refuse(
            ids::STYLE_VALUE,
            file,
            at,
            format!("`{property}` expects a single literal value"),
        ));
    }
    let probe = format!("component _P\n  view\n    box {property}={trimmed}\n");
    let parsed = read(&probe);
    if let Some(first) = parsed.refusals.first() {
        return Err(refuse_from_syntax(file, first));
    }
    let Some(el) = probe_wrapper_element(&parsed.file) else {
        return Err(refuse(ids::STYLE_VALUE, file, at, format!("could not read value `{trimmed}` for `{property}`")));
    };
    if el.attributes.len() != 1 || el.content.is_some() || !el.children.is_empty() {
        return Err(refuse(
            ids::STYLE_VALUE,
            file,
            at,
            format!("`{property}` takes one literal value, not extra attributes or elements"),
        ));
    }
    let Some(attr) = el.attributes.first() else {
        return Err(refuse(ids::STYLE_VALUE, file, at, format!("missing attribute `{property}`")));
    };
    if attr.name.text != property || !is_literal_expr(&attr.value) {
        return Err(refuse(
            ids::STYLE_VALUE,
            file,
            at,
            format!("`{property}` requires a literal value, not a dynamic expression"),
        ));
    }
    Ok(())
}

fn validate_builtin_element_tree(element: &syn::Element, file: &str) -> Result<(), Refused> {
    if element.arguments.is_some() {
        return Err(refuse(
            ids::SYNTAX_EXPECTED,
            file,
            element.span,
            format!("new_element lowers built-in elements, not component uses like `{}`", element.tag.text),
        ));
    }
    for child in &element.children {
        match child {
            Node::Element(child_el) => validate_builtin_element_tree(child_el, file)?,
            Node::If { span, .. } | Node::IfCase { span, .. } | Node::For { span, .. } | Node::Match { span, .. } => {
                return Err(refuse(
                    ids::SYNTAX_EXPECTED,
                    file,
                    *span,
                    "new_element only accepts built-in elements, not dynamic control flow".to_owned(),
                ));
            }
        }
    }
    Ok(())
}

/// Every tag of an inserted element tree ([`validate_builtin_element_tree`]).
fn element_tree_tags(element: &syn::Element) -> Vec<&str> {
    let mut tags = Vec::new();
    let mut pending = vec![element];
    while let Some(next) = pending.pop() {
        tags.push(next.tag.text.as_str());
        pending.extend(next.children.iter().filter_map(|child| match child {
            Node::Element(child) => Some(child),
            _ => None,
        }));
    }
    tags
}

/// The `use` lines `element` needs that `uses` does not hold: one for each
/// tag it writes that a shipped library declares.
fn library_tag_uses(element: &syn::Element, uses: &[syn::Use]) -> String {
    let brought = |tag: &str| uses.iter().any(|used| used.names.iter().any(|name| name.local().text == tag));
    let tags: BTreeSet<&str> = element_tree_tags(element).into_iter().filter(|tag| !brought(tag)).collect();
    tags.into_iter()
        .filter_map(|tag| crate::library::tag_library(tag).map(|path| format!("{} {tag} {} \"{path}\"\n", words::USE, words::FROM)))
        .collect()
}

fn is_literal_element_tree(element: &syn::Element) -> bool {
    if let Some(content) = &element.content
        && !is_literal_expr(content)
    {
        return false;
    }
    for attr in &element.attributes {
        let name = attr.name.text.as_str();
        // Animations reference program-global `keyframes` (and any `haptic`
        // pulse patterns, `fn`s, or scroll/drag timelines they depend on), so
        // lower animated insertions in full component/folder scope instead of
        // the isolated single-file probe.
        if matches!(
            name,
            words::ANIMATION
                | words::ENTER_ANIMATION
                | words::EXIT_ANIMATION
                | words::ANIMATION_TIMELINE
        ) {
            return false;
        }
        let is_class = name == words::CLASS;
        let ok = if is_class {
            matches!(attr.value.kind, syn::ExprKind::Name(_))
        } else {
            is_literal_expr(&attr.value)
        };
        if !ok {
            return false;
        }
    }
    for part in &element.parts {
        for attr in &part.attributes {
            if !is_literal_expr(&attr.value) {
                return false;
            }
        }
    }
    for child in &element.children {
        match child {
            Node::Element(child_el) => {
                if !is_literal_element_tree(child_el) {
                    return false;
                }
            }
            Node::If { .. } | Node::IfCase { .. } | Node::For { .. } | Node::Match { .. } => return false,
        }
    }
    true
}

fn validate_insert_parent(comp: &ComponentDecl, parent: Option<u32>, file_path: &str) -> Result<bool, Refused> {
    if let Some(parent_idx_u32) = parent {
        let parent_idx = usize::try_from(parent_idx_u32).map_err(|_| {
            refuse(ids::SYNTAX_EXPECTED, file_path, comp.span, format!("parent index {parent_idx_u32} is out of range"))
        })?;
        let found = find_element(&comp.view, parent_idx).ok_or_else(|| {
            refuse(
                ids::SYNTAX_EXPECTED,
                file_path,
                comp.span,
                format!("component `{}` has no parent element at index {parent_idx_u32}", comp.name.text),
            )
        })?;
        let p = found.element;
        if p.picture.is_some()
            || p.picture_placeholder
            || p.picture_choices.is_some()
            || p.runtime_picture.is_some()
            || p.video.is_some()
            || p.canvas.is_some()
            || p.shader.is_some()
            || p.model3d.is_some()
            || p.scene3d.is_some()
            || p.symbol.is_some()
            || p.svg.is_some()
            || p.input.is_some()
            || p.tag.text == words::SPACER
            || (p.tag.text == words::TEXT && p.content.is_some())
        {
            return Err(refuse(
                ids::SYNTAX_EXPECTED,
                file_path,
                p.span,
                format!("`{}` cannot hold child elements", p.tag.text),
            ));
        }
        Ok(p.tag.text == words::STACK)
    } else {
        Ok(false)
    }
}

fn build_element_probe_source(preamble: &str, parent_is_stack: bool, dedented: &str) -> String {
    let wrapper_tag = if parent_is_stack { words::STACK } else { "column" };
    let mut probe_src = preamble.to_owned();
    probe_src.push_str(
        "routes _r\n  p \"/p\"\n\ncomponent _LoweringRoot\n  view\n    for e in stack(_r) key=e.id\n      if e.name == \"p\"\n        _LoweringNew()\n\ncomponent _LoweringNew\n  view\n    ",
    );
    probe_src.push_str(wrapper_tag);
    probe_src.push('\n');
    for line in dedented.lines() {
        if line.trim().is_empty() {
            probe_src.push('\n');
        } else {
            probe_src.push_str("      ");
            probe_src.push_str(line);
            probe_src.push('\n');
        }
    }
    probe_src
}

fn locate_inserted_element_range(
    probe_comp: &ComponentDecl,
    parent: Option<u32>,
    file_path: &str,
    comp_span: Span,
) -> Result<(usize, usize), Refused> {
    if let Some(parent_idx_u32) = parent {
        let parent_idx = usize::try_from(parent_idx_u32).unwrap_or(usize::MAX);
        let parent_el = find_element(&probe_comp.view, parent_idx)
            .ok_or_else(|| refuse(ids::SYNTAX_EXPECTED, file_path, comp_span, "parent element not found in probe".to_owned()))?
            .element;
        let Some(last_child) = parent_el.children.last() else {
            return Err(refuse(ids::SYNTAX_EXPECTED, file_path, comp_span, "inserted element missing in probe".to_owned()));
        };
        let new_count = count_view_elements(std::slice::from_ref(last_child));
        let existing_descendants = count_view_elements(&parent_el.children[..parent_el.children.len() - 1]);
        Ok((parent_idx.saturating_add(1).saturating_add(existing_descendants), new_count))
    } else {
        let Some(last_root) = probe_comp.view.last() else {
            return Err(refuse(ids::SYNTAX_EXPECTED, file_path, comp_span, "inserted element missing in probe".to_owned()));
        };
        let new_count = count_view_elements(std::slice::from_ref(last_root));
        let existing = count_view_elements(&probe_comp.view[..probe_comp.view.len() - 1]);
        Ok((existing, new_count))
    }
}

fn splice_into_indented_block(
    source: &str,
    block_start_line: usize,
    block_indent: usize,
    dedented: &str,
) -> Option<String> {
    let lines: Vec<&str> = source.lines().collect();
    if block_start_line == 0 || block_start_line > lines.len() {
        return None;
    }
    let mut insert_after_idx = block_start_line - 1;
    for (idx, line) in lines.iter().enumerate().skip(block_start_line) {
        let trimmed = line.trim_start();
        // Match lines.rs: blank lines and `//` comments never terminate an indented block.
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        if indent <= block_indent {
            break;
        }
        insert_after_idx = idx;
    }
    let child_pad = " ".repeat(block_indent + 2);
    let mut out = String::with_capacity(source.len() + dedented.len() + 64);
    for (idx, line) in lines.iter().enumerate() {
        out.push_str(line);
        out.push('\n');
        if idx == insert_after_idx {
            for added in dedented.lines() {
                if added.trim().is_empty() {
                    out.push('\n');
                } else {
                    out.push_str(&child_pad);
                    out.push_str(added);
                    out.push('\n');
                }
            }
        }
    }
    Some(out)
}

fn probe_wrapper_element(file: &File) -> Option<&syn::Element> {
    let Declaration::Component(comp) = file.declarations.last()? else {
        return None;
    };
    let syn::Member::View { nodes, .. } = comp.members.iter().find(|m| matches!(m, syn::Member::View { .. }))? else {
        return None;
    };
    match nodes.first()? {
        Node::Element(el) => Some(el),
        _ => None,
    }
}

fn find_syn_element_in_nodes(nodes: &[Node], span: Span) -> Option<&syn::Element> {
    for node in nodes {
        match node {
            Node::Element(el) => {
                if el.span == span {
                    return Some(el);
                }
                if let Some(found) = find_syn_element_in_nodes(&el.children, span) {
                    return Some(found);
                }
            }
            Node::If { then, otherwise, .. } | Node::IfCase { then, otherwise, .. } => {
                if let Some(found) = find_syn_element_in_nodes(then, span) {
                    return Some(found);
                }
                if let Some(otherwise) = otherwise
                    && let Some(found) = find_syn_element_in_nodes(&otherwise.nodes, span)
                {
                    return Some(found);
                }
            }
            Node::Match { cases, .. } => {
                for case in cases {
                    if let Some(found) = find_syn_element_in_nodes(&case.nodes, span) {
                        return Some(found);
                    }
                }
            }
            Node::For { body, .. } => {
                if let Some(found) = find_syn_element_in_nodes(body, span) {
                    return Some(found);
                }
            }
        }
    }
    None
}

struct LocatedElement<'a> {
    element: &'a ElementDecl,
    parent_is_stack: bool,
}

fn find_element(nodes: &[ViewNode], target: usize) -> Option<LocatedElement<'_>> {
    let mut cursor = 0usize;
    find_element_in(nodes, target, false, &mut cursor)
}

fn find_element_in<'a>(nodes: &'a [ViewNode], target: usize, parent_is_stack: bool, cursor: &mut usize) -> Option<LocatedElement<'a>> {
    for node in nodes {
        if let Some(found) = find_element_in_node(node, target, parent_is_stack, cursor) {
            return Some(found);
        }
    }
    None
}

fn find_element_in_node<'a>(node: &'a ViewNode, target: usize, parent_is_stack: bool, cursor: &mut usize) -> Option<LocatedElement<'a>> {
    match node {
        ViewNode::Element(el) => {
            if *cursor == target {
                return Some(LocatedElement { element: el, parent_is_stack });
            }
            *cursor = cursor.saturating_add(1);
            if !el.paragraph() {
                return find_element_in(&el.children, target, el.tag.text == words::STACK, cursor);
            }
            None
        }
        ViewNode::If { then, otherwise, .. } => {
            if let Some(found) = find_element_in_node(then, target, parent_is_stack, cursor) {
                return Some(found);
            }
            if let Some(otherwise) = otherwise {
                return find_element_in_node(otherwise, target, parent_is_stack, cursor);
            }
            None
        }
        ViewNode::Match { cases, .. } => {
            for case in cases {
                if let Some(found) = find_element_in_node(&case.shows, target, parent_is_stack, cursor) {
                    return Some(found);
                }
            }
            None
        }
        ViewNode::Use(_) | ViewNode::For(_) | ViewNode::Children { .. } => None,
    }
}

fn find_element_mut(nodes: &mut [ViewNode], target: usize) -> Option<&mut ElementDecl> {
    let mut cursor = 0usize;
    find_element_mut_in(nodes, target, &mut cursor)
}

fn find_element_mut_in<'a>(nodes: &'a mut [ViewNode], target: usize, cursor: &mut usize) -> Option<&'a mut ElementDecl> {
    for node in nodes {
        if let Some(found) = find_element_mut_in_node(node, target, cursor) {
            return Some(found);
        }
    }
    None
}

fn find_element_mut_in_node<'a>(node: &'a mut ViewNode, target: usize, cursor: &mut usize) -> Option<&'a mut ElementDecl> {
    match node {
        ViewNode::Element(el) => {
            if *cursor == target {
                return Some(el);
            }
            *cursor = cursor.saturating_add(1);
            if !el.paragraph() {
                return find_element_mut_in(&mut el.children, target, cursor);
            }
            None
        }
        ViewNode::If { then, otherwise, .. } => {
            if let Some(found) = find_element_mut_in_node(then, target, cursor) {
                return Some(found);
            }
            if let Some(otherwise) = otherwise {
                return find_element_mut_in_node(otherwise, target, cursor);
            }
            None
        }
        ViewNode::Match { cases, .. } => {
            for case in cases {
                if let Some(found) = find_element_mut_in_node(&mut case.shows, target, cursor) {
                    return Some(found);
                }
            }
            None
        }
        ViewNode::Use(_) | ViewNode::For(_) | ViewNode::Children { .. } => None,
    }
}

fn count_view_elements(nodes: &[ViewNode]) -> usize {
    let mut count = 0usize;
    for node in nodes {
        count = count.saturating_add(count_view_node_elements(node));
    }
    count
}

fn count_view_node_elements(node: &ViewNode) -> usize {
    match node {
        ViewNode::Element(el) => {
            let children = if el.paragraph() { 0 } else { count_view_elements(&el.children) };
            1usize.saturating_add(children)
        }
        ViewNode::If { then, otherwise, .. } => {
            let t = count_view_node_elements(then);
            let o = otherwise.as_deref().map_or(0, count_view_node_elements);
            t.saturating_add(o)
        }
        ViewNode::Match { cases, .. } => {
            let mut total = 0usize;
            for case in cases {
                total = total.saturating_add(count_view_node_elements(&case.shows));
            }
            total
        }
        ViewNode::Use(_) | ViewNode::For(_) | ViewNode::Children { .. } => 0,
    }
}

fn shift_span(span: &mut Span, line_offset: u32) {
    span.start = Pos::new(span.start.line.saturating_add(line_offset), span.start.column);
    span.end = Pos::new(span.end.line.saturating_add(line_offset), span.end.column);
}

fn shift_element_spans(el: &mut ElementDecl, line_offset: u32) {
    shift_span(&mut el.span, line_offset);
    shift_span(&mut el.tag.span, line_offset);
    if let Some(id) = el.id.as_mut() {
        shift_span(&mut id.span, line_offset);
    }
    for attr in &mut el.attributes {
        shift_span(&mut attr.span, line_offset);
        shift_span(&mut attr.name.span, line_offset);
    }
    for child in &mut el.children {
        if let ViewNode::Element(child_el) = child {
            shift_element_spans(child_el, line_offset);
        }
    }
}

fn rewrite_probe_shown(shown: &mut Shown, real_checked: &Expr) {
    if let Shown::Chosen { condition, then, otherwise } = shown {
        rewrite_probe_expr(condition, real_checked);
        rewrite_probe_shown(then, real_checked);
        rewrite_probe_shown(otherwise, real_checked);
    }
}

/// Remaps `Shown::Token(TokenId)` indices emitted by an isolated lowering probe
/// back to the baseline `snap_program.tokens` indices by `(name, scope)` so
/// splicing a probe element into `snap_program` preserves each defining scope's
/// private tokens and never indexes past `tokens`.
fn remap_probe_element_tokens(
    el: &mut ElementDecl,
    probe: &Checked,
    baseline: &Checked,
    preamble: &ProbePreamble,
) {
    for attr in &mut el.attributes {
        remap_probe_shown_tokens(&mut attr.value, probe, baseline, preamble);
        if let Some(disabled) = attr.disabled.as_mut() {
            remap_probe_shown_tokens(disabled, probe, baseline, preamble);
        }
    }
    for child in &mut el.children {
        if let ViewNode::Element(child_el) = child {
            remap_probe_element_tokens(child_el, probe, baseline, preamble);
        }
    }
}

fn find_baseline_token(baseline: &Checked, name: &str, scope: Option<&str>) -> Option<usize> {
    baseline.tokens.iter().enumerate().find_map(|(i, b)| {
        let b_scope = baseline.token_scopes.get(i).and_then(|s| s.as_deref());
        (b.name.text == name && b_scope == scope).then_some(i)
    })
}

fn remap_probe_shown_tokens(
    shown: &mut Shown,
    probe: &Checked,
    baseline: &Checked,
    preamble: &ProbePreamble,
) {
    match shown {
        Shown::Token(id) => {
            if let Some(tok) = probe.tokens.get(id.0) {
                let probe_scope = probe.token_scopes.get(id.0).and_then(|s| s.as_deref());
                let mapped = match probe_scope {
                    None => {
                        if !preamble.isolated
                            && let Some(target_scope) = preamble.target_file_scope.as_deref()
                        {
                            find_baseline_token(baseline, &tok.name.text, Some(target_scope))
                                .or_else(|| find_baseline_token(baseline, &tok.name.text, None))
                        } else {
                            find_baseline_token(baseline, &tok.name.text, None)
                        }
                    }
                    Some("file:0") => preamble
                        .target_file_scope
                        .as_deref()
                        .and_then(|scope| find_baseline_token(baseline, &tok.name.text, Some(scope)))
                        .or_else(|| find_baseline_token(baseline, &tok.name.text, None)),
                    Some(scope) => {
                        let baseline_scope = scope.strip_prefix("pkg:").and_then(|pkg| {
                            preamble
                                .pkg_to_scope
                                .iter()
                                .find(|(p, _)| p == pkg)
                                .map(|(_, s)| s.as_str())
                        });
                        baseline_scope
                            .and_then(|orig| find_baseline_token(baseline, &tok.name.text, Some(orig)))
                            .or_else(|| find_baseline_token(baseline, &tok.name.text, None))
                    }
                }
                .or_else(|| {
                    baseline
                        .tokens
                        .iter()
                        .position(|b| b.name.text == tok.name.text)
                });
                if let Some(new_idx) = mapped {
                    id.0 = new_idx;
                }
            }
        }
        Shown::Chosen { then, otherwise, .. } => {
            remap_probe_shown_tokens(then, probe, baseline, preamble);
            remap_probe_shown_tokens(otherwise, probe, baseline, preamble);
        }
        _ => {}
    }
}

fn rewrite_probe_expr(expr: &mut Expr, real_checked: &Expr) {
    match &mut expr.kind {
        ExprKind::Read(checked::Read::Prop(0)) => *expr = real_checked.clone(),
        ExprKind::Not(inner) | ExprKind::Negative(inner) => rewrite_probe_expr(inner, real_checked),
        ExprKind::Binary { left, right, .. } => {
            rewrite_probe_expr(left, real_checked);
            rewrite_probe_expr(right, real_checked);
        }
        ExprKind::If { condition, then, otherwise } => {
            rewrite_probe_expr(condition, real_checked);
            rewrite_probe_expr(then, real_checked);
            rewrite_probe_expr(otherwise, real_checked);
        }
        _ => {}
    }
}

fn dedent_source(source: &str) -> String {
    let min_indent = source
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.bytes().take_while(|&b| b == b' ').count())
        .min()
        .unwrap_or(0);
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        if line.trim().is_empty() {
            out.push('\n');
        } else {
            out.push_str(line.get(min_indent..).unwrap_or(line));
            out.push('\n');
        }
    }
    out
}

fn refuse(kind: Kind, file: &str, at: Span, message: String) -> Refused {
    Refused {
        refusals: vec![Refusal {
            id: kind.id,
            file: file.to_owned(),
            at,
            message,
            write: None,
            fix: kind.fix.to_owned(),
            also: Vec::new(),
            repeats: 0,
            written: None,
            path: Vec::new(),
            ways: 1,
        }],
        faults: Vec::new(),
        more: 0,
        stage: Stage::Checking,
        ran_out: false,
    }
}

fn refuse_from_syntax(file: &str, syntax_refused: &syn::Refused) -> Refused {
    Refused {
        refusals: vec![Refusal {
            id: syntax_refused.id,
            file: file.to_owned(),
            at: syntax_refused.at,
            message: syntax_refused.message.clone(),
            write: syntax_refused.write.clone(),
            fix: syntax_refused.fix.as_str().to_owned(),
            also: Vec::new(),
            repeats: 0,
            written: None,
            path: Vec::new(),
            ways: 1,
        }],
        faults: Vec::new(),
        more: 0,
        stage: Stage::Reading,
        ran_out: false,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::{Header, check, emit_for_host};

    const HEADER: Header<'static> = Header {
        app: "stillwater",
        experience: "stillwater",
        version: 1,
    };

    const STILLWATER_FILES: &[(&str, &str)] = &[
        ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
        ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
        ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
        ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
        ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
    ];

    fn compile_folder(files: &[(&str, &str)]) -> ForHost {
        let checked = check(files, "main.pr").unwrap_or_else(|r| panic!("check failed:\n{}", r.text(files)));
        emit_for_host(&checked, files, &HEADER).unwrap_or_else(|r| panic!("emit_for_host failed:\n{}", r.text(files)))
    }

    fn find_element_by_id(host: &ForHost, comp_name: &str, id: &str) -> ElementKey {
        let comp = host.map.components.iter().find(|c| c.name == comp_name).expect("component in map");
        comp.elements.iter().find(|e| e.id.as_deref() == Some(id)).expect("element by id").key
    }

    fn find_component(host: &ForHost, comp_name: &str) -> ComponentId {
        host.map.components.iter().find(|c| c.name == comp_name).expect("component in map").component
    }

    /// Splices `property=value` (or removes `property` when `value` is `None`)
    /// directly on the element's line in `source`, matching how `primer_writeback`
    /// edits an element's own line, so the oracle test can compare against a
    /// full recompile of the edited folder.
    fn edit_attr_in_source(source: &str, elem_span: Span, property: &str, value: Option<&str>) -> String {
        let parsed = read(source);
        let syn_el = find_syn_element_in_nodes_in_file(&parsed.file, elem_span).expect("syn element in file");
        if let Some(existing) = syn_el.attributes.iter().find(|a| a.name.text == property) {
            if let Some(new_val) = value {
                let (s, e) = byte_range(source, existing.value.span).expect("attr value range");
                format!("{}{new_val}{}", &source[..s], &source[e..])
            } else {
                let (s, e) = byte_range(source, existing.span).expect("attr range");
                let start = if s > 0 && source.as_bytes()[s - 1] == b' ' { s - 1 } else { s };
                format!("{}{}", &source[..start], &source[e..])
            }
        } else if let Some(new_val) = value {
            // Insert at the end of the element's head line.
            let line_idx = (elem_span.start.line as usize) - 1;
            let mut offset = 0usize;
            for (i, line) in source.split_inclusive('\n').enumerate() {
                if i == line_idx {
                    let trimmed_end = line.trim_end_matches(['\r', '\n']);
                    let insert_at = offset + trimmed_end.len();
                    return format!("{} {property}={new_val}{}", &source[..insert_at], &source[insert_at..]);
                }
                offset += line.len();
            }
            panic!("line {line_idx} not found");
        } else {
            source.to_owned()
        }
    }

    fn edit_words_in_source(source: &str, elem_span: Span, words: &str) -> String {
        let parsed = read(source);
        let syn_el = find_syn_element_in_nodes_in_file(&parsed.file, elem_span).expect("syn element in file");
        let content = syn_el.content.as_ref().expect("element content");
        let (s, e) = byte_range(source, content.span).expect("content range");
        let quoted = quoted_text(words).expect("valid words");
        format!("{}{quoted}{}", &source[..s], &source[e..])
    }

    fn insert_child_in_source(source: &str, parent_span: Span, child_source: &str) -> String {
        let lines: Vec<&str> = source.split_inclusive('\n').collect();
        let parent_line_idx = (parent_span.start.line as usize) - 1;
        let parent_indent = lines[parent_line_idx].bytes().take_while(|&b| b == b' ').count();
        let child_indent = " ".repeat(parent_indent + 2);
        let end_line_idx = (parent_span.end.line as usize) - 1;
        let mut insert_at = 0usize;
        for line in &lines[..=end_line_idx] {
            insert_at += line.len();
        }
        let mut block = String::new();
        if !source[..insert_at].ends_with('\n') {
            block.push('\n');
        }
        for line in dedent_source(child_source).lines() {
            if line.trim().is_empty() {
                block.push('\n');
            } else {
                block.push_str(&child_indent);
                block.push_str(line);
                block.push('\n');
            }
        }
        format!("{}{block}{}", &source[..insert_at], &source[insert_at..])
    }

    fn find_syn_element_in_nodes_in_file(file: &File, span: Span) -> Option<&syn::Element> {
        for decl in &file.declarations {
            if let Declaration::Component(comp) = decl {
                for member in &comp.members {
                    if let syn::Member::View { nodes, .. } = member
                        && let Some(found) = find_syn_element_in_nodes(nodes, span)
                    {
                        return Some(found);
                    }
                }
            }
        }
        None
    }

    fn with_edited_file(file_name: &str, new_text: &str) -> ForHost {
        let owned: Vec<(&str, String)> = STILLWATER_FILES
            .iter()
            .map(|&(name, text)| (name, if name == file_name { new_text.to_owned() } else { text.to_owned() }))
            .collect();
        let refs: Vec<(&str, &str)> = owned.iter().map(|(n, t)| (*n, t.as_str())).collect();
        compile_folder(&refs)
    }

    #[test]
    fn stillwater_oracle_with_look_matches_full_recompile_across_properties() {
        let host = compile_folder(STILLWATER_FILES);
        let lowering = Lowering::of(&host);

        let paywall_src = STILLWATER_FILES.iter().find(|(n, _)| *n == "paywall.pr").unwrap().1;
        let plan_card_src = STILLWATER_FILES.iter().find(|(n, _)| *n == "plan-card.pr").unwrap().1;

        let paywall_comp = host.map.components.iter().find(|c| c.name == "Paywall").unwrap();
        let root_col = paywall_comp.elements[0].key;
        let root_col_span = paywall_comp.elements[0].at.span;
        let buy_btn = find_element_by_id(&host, "Paywall", "buy");
        let buy_btn_span = paywall_comp.elements[buy_btn.element as usize].at.span;
        let title_txt = find_element_by_id(&host, "Paywall", "title");
        let title_txt_span = paywall_comp.elements[title_txt.element as usize].at.span;
        let terms_txt = find_element_by_id(&host, "Paywall", "terms");
        let terms_txt_span = paywall_comp.elements[terms_txt.element as usize].at.span;
        let footer_col = find_element_by_id(&host, "Paywall", "footer");
        let footer_col_span = paywall_comp.elements[footer_col.element as usize].at.span;

        let plan_card_comp = host.map.components.iter().find(|c| c.name == "PlanCard").unwrap();
        let card_btn = plan_card_comp.elements[0].key;
        let card_btn_span = plan_card_comp.elements[0].at.span;

        // Every look kind Properties offers, tested on representative Stillwater elements.
        let cases: &[(&str, &str, ElementKey, Span, &str, &str)] = &[
            ("paywall.pr", paywall_src, root_col, root_col_span, "background-color", "\"#112233\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "padding", "\"16 24\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "padding-top", "20"),
            ("paywall.pr", paywall_src, root_col, root_col_span, "gap", "16"),
            ("paywall.pr", paywall_src, root_col, root_col_span, "opacity", "0.75"),
            ("paywall.pr", paywall_src, root_col, root_col_span, "width", "320"),
            ("paywall.pr", paywall_src, root_col, root_col_span, "height", "\"80%\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "min-width", "200"),
            ("paywall.pr", paywall_src, root_col, root_col_span, "max-width", "400"),
            ("paywall.pr", paywall_src, root_col, root_col_span, "margin", "\"8 12\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "border-radius", "16"),
            ("paywall.pr", paywall_src, root_col, root_col_span, "border-top-left-radius", "24"),
            ("paywall.pr", paywall_src, root_col, root_col_span, "border-width", "2"),
            ("paywall.pr", paywall_src, root_col, root_col_span, "border-color", "\"#334455\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "border-style", "\"dashed\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "box-shadow", "\"0 4 12 #00000033\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "flex-direction", "\"row\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "justify-content", "\"center\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "align-items", "\"center\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "overflow", "\"hidden\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "visibility", "\"hidden\""),
            ("paywall.pr", paywall_src, root_col, root_col_span, "rotate", "15"),
            ("paywall.pr", paywall_src, root_col, root_col_span, "scale", "1.1"),
            ("paywall.pr", paywall_src, root_col, root_col_span, "translate", "\"8 -4\""),
            ("paywall.pr", paywall_src, buy_btn, buy_btn_span, "background-color", "\"#225544\""),
            ("paywall.pr", paywall_src, buy_btn, buy_btn_span, "border-radius", "12"),
            ("paywall.pr", paywall_src, buy_btn, buy_btn_span, "opacity", "0.5"),
            ("paywall.pr", paywall_src, title_txt, title_txt_span, "font-size", "28"),
            ("paywall.pr", paywall_src, title_txt, title_txt_span, "font-weight", "500"),
            ("paywall.pr", paywall_src, title_txt, title_txt_span, "line-height", "34"),
            ("paywall.pr", paywall_src, title_txt, title_txt_span, "letter-spacing", "0.5"),
            ("paywall.pr", paywall_src, title_txt, title_txt_span, "color", "\"#abcdef\""),
            ("paywall.pr", paywall_src, title_txt, title_txt_span, "text-align", "\"center\""),
            ("paywall.pr", paywall_src, title_txt, title_txt_span, "text-decoration", "\"underline\""),
            ("paywall.pr", paywall_src, title_txt, title_txt_span, "white-space", "\"nowrap\""),
            ("paywall.pr", paywall_src, title_txt, title_txt_span, "text-transform", "\"uppercase\""),
            ("paywall.pr", paywall_src, terms_txt, terms_txt_span, "font-size", "14"),
            // Inherited color & color-scheme on a container with descendants:
            ("paywall.pr", paywall_src, footer_col, footer_col_span, "color", "\"#ff0088\""),
            ("paywall.pr", paywall_src, footer_col, footer_col_span, "color-scheme", "\"dark\""),
            // Element with `:checked` style part in PlanCard:
            ("plan-card.pr", plan_card_src, card_btn, card_btn_span, "border-radius", "10"),
            ("plan-card.pr", plan_card_src, card_btn, card_btn_span, "padding", "\"12 16\""),
            ("plan-card.pr", plan_card_src, card_btn, card_btn_span, "border-width", "3"),
        ];

        for &(file_name, src, key, span, prop, val) in cases {
            let lowered = lowering
                .with_look(key, prop, val)
                .unwrap_or_else(|e| panic!("with_look({prop}={val}) refused: {e:#?}"));
            let edited_src = edit_attr_in_source(src, span, prop, Some(val));
            let recompiled = with_edited_file(file_name, &edited_src);

            assert!(!lowered.is_empty(), "with_look({prop}={val}) returned no rows");
            assert_eq!(lowered[0].0, key, "first entry must be the edited element for {prop}={val}");

            // Every returned element must match the full recompile byte-for-byte.
            for (changed_key, got_rows) in &lowered {
                let want_rows = ElementObjectRow::from_plan(&recompiled.plan, *changed_key)
                    .unwrap_or_else(|| panic!("missing element {changed_key:?} in recompiled plan"));
                assert_eq!(
                    *got_rows, want_rows,
                    "oracle mismatch for with_look({file_name}, {prop}={val}) on {changed_key:?}"
                );
            }

            // And no OTHER element in the same component changed in the full recompile
            // without being returned by `with_look`!
            let returned_keys: BTreeSet<ElementKey> = lowered.iter().map(|(k, _)| *k).collect();
            let comp_len = recompiled.plan.tables().elements_of(key.component).unwrap().len();
            for idx in 0..comp_len {
                let k = ElementKey { component: key.component, element: idx as u32 };
                if returned_keys.contains(&k) {
                    continue;
                }
                let before = ElementObjectRow::from_plan(&host.plan, k).unwrap();
                let after = ElementObjectRow::from_plan(&recompiled.plan, k).unwrap();
                assert_eq!(
                    before, after,
                    "full recompile changed {k:?} for with_look({file_name}, {prop}={val}) but lowering did not return it"
                );
            }
        }
    }

    #[test]
    fn stillwater_oracle_without_look_matches_full_recompile() {
        let host = compile_folder(STILLWATER_FILES);
        let lowering = Lowering::of(&host);
        let paywall_src = STILLWATER_FILES.iter().find(|(n, _)| *n == "paywall.pr").unwrap().1;
        let paywall_comp = host.map.components.iter().find(|c| c.name == "Paywall").unwrap();

        let root_col = paywall_comp.elements[0].key;
        let root_col_span = paywall_comp.elements[0].at.span;
        let terms_txt = find_element_by_id(&host, "Paywall", "terms");
        let terms_txt_span = paywall_comp.elements[terms_txt.element as usize].at.span;
        let close_btn = find_element_by_id(&host, "Paywall", "close");
        let close_btn_span = paywall_comp.elements[close_btn.element as usize].at.span;

        // Removing `font-size="0.76rem"` on `terms` falls back to `style Note`'s `font-size="0.82rem"`.
        // Removing `background-color="night"` on root column drops its FillBase/SolidColorBase.
        // Removing `min-height=44` on `close` resets minHeight to auto.
        let cases: &[(ElementKey, Span, &str)] = &[
            (terms_txt, terms_txt_span, "font-size"),
            (terms_txt, terms_txt_span, "color"),
            (root_col, root_col_span, "background-color"),
            (close_btn, close_btn_span, "min-height"),
        ];

        for &(key, span, prop) in cases {
            let lowered = lowering
                .without_look(key, prop)
                .unwrap_or_else(|e| panic!("without_look({prop}) refused: {e:#?}"));
            let edited_src = edit_attr_in_source(paywall_src, span, prop, None);
            let recompiled = with_edited_file("paywall.pr", &edited_src);

            assert_eq!(lowered[0].0, key);
            for (changed_key, got_rows) in &lowered {
                let want_rows = ElementObjectRow::from_plan(&recompiled.plan, *changed_key).unwrap();
                assert_eq!(*got_rows, want_rows, "oracle mismatch for without_look({prop}) on {changed_key:?}");
            }
        }
    }

    #[test]
    fn stillwater_oracle_with_words_matches_full_recompile() {
        let host = compile_folder(STILLWATER_FILES);
        let lowering = Lowering::of(&host);
        let paywall_src = STILLWATER_FILES.iter().find(|(n, _)| *n == "paywall.pr").unwrap().1;
        let paywall_comp = host.map.components.iter().find(|c| c.name == "Paywall").unwrap();

        let error_txt = find_element_by_id(&host, "Paywall", "error");
        let error_span = paywall_comp.elements[error_txt.element as usize].at.span;
        let title_txt = find_element_by_id(&host, "Paywall", "title");
        let title_span = paywall_comp.elements[title_txt.element as usize].at.span;

        for (key, span, new_words) in [
            (error_txt, error_span, "Please try again."),
            (title_txt, title_span, "Calm every day."),
        ] {
            let lowered = lowering
                .with_words(key, new_words)
                .unwrap_or_else(|e| panic!("with_words refused: {e:#?}"));
            let edited_src = edit_words_in_source(paywall_src, span, new_words);
            let recompiled = with_edited_file("paywall.pr", &edited_src);

            assert_eq!(lowered[0].0, key);
            let want_rows = ElementObjectRow::from_plan(&recompiled.plan, key).unwrap();
            assert_eq!(lowered[0].1, want_rows, "oracle mismatch for with_words({new_words})");
        }
    }

    #[test]
    fn stillwater_oracle_new_element_matches_full_recompile() {
        let host = compile_folder(STILLWATER_FILES);
        let lowering = Lowering::of(&host);
        let paywall_src = STILLWATER_FILES.iter().find(|(n, _)| *n == "paywall.pr").unwrap().1;
        let paywall_id = find_component(&host, "Paywall");
        let footer_key = find_element_by_id(&host, "Paywall", "footer");
        let paywall_comp = host.map.components.iter().find(|c| c.name == "Paywall").unwrap();
        let footer_span = paywall_comp.elements[footer_key.element as usize].at.span;
        let existing_count = paywall_comp.elements.len() as u32;

        let snippet = "box padding=12 border-radius=8 background-color=\"#223344\"\n  text \"Saved!\" color=\"#ffffff\" font-size=14";
        let lowered = lowering
            .new_element(paywall_id, Some(footer_key.element), snippet)
            .unwrap_or_else(|e| panic!("new_element refused: {e:#?}"));
        assert_eq!(lowered.len(), 2, "box + child text");

        let edited_src = insert_child_in_source(paywall_src, footer_span, snippet);
        let recompiled = with_edited_file("paywall.pr", &edited_src);

        let want_box = ElementObjectRow::from_plan(&recompiled.plan, ElementKey { component: paywall_id, element: existing_count }).unwrap();
        let want_text = ElementObjectRow::from_plan(&recompiled.plan, ElementKey { component: paywall_id, element: existing_count + 1 }).unwrap();
        assert_eq!(lowered[0], want_box, "oracle mismatch for new_element root box");
        assert_eq!(lowered[1], want_text, "oracle mismatch for new_element child text");
    }

    #[test]
    fn refuses_non_literal_values_and_invalid_edits() {
        let host = compile_folder(STILLWATER_FILES);
        let lowering = Lowering::of(&host);
        let paywall_id = find_component(&host, "Paywall");
        let buy_btn = find_element_by_id(&host, "Paywall", "buy");
        let footer_col = find_element_by_id(&host, "Paywall", "footer");

        // Non-literal values (props, expressions, calls, templates) are refused.
        assert!(lowering.with_look(buy_btn, "opacity", "busy ? 0.5 : 1").is_err());
        assert!(lowering.with_look(buy_btn, "padding", "x").is_err());
        assert!(lowering.with_look(buy_btn, "padding", "10 + 6").is_err());
        assert!(lowering.with_look(buy_btn, "color", "headline").is_err());
        // Attribute injection attempt is refused.
        assert!(lowering.with_look(buy_btn, "padding", "16 gap=8").is_err());
        // Non-look / unknown property is refused.
        assert!(lowering.with_look(buy_btn, "press", "buy").is_err());
        assert!(lowering.with_look(buy_btn, "not-a-prop", "12").is_err());
        // Text-only property on a non-text element is refused (`style.text_only`).
        assert!(lowering.with_look(footer_col, "font-size", "16").is_err());
        // Pin outside a `stack` is refused.
        assert!(lowering.with_look(buy_btn, "top", "10").is_err());
        // `with_words` on a non-text element is refused.
        assert!(lowering.with_words(footer_col, "Nope").is_err());
        // `new_element` refuses invalid expressions, unknown bindings, duplicate
        // ids, and component uses even in component scope.
        assert!(lowering.new_element(paywall_id, Some(footer_col.element), "text unknown_prop").is_err());
        assert!(lowering.new_element(paywall_id, Some(footer_col.element), "box opacity=(missing_prop ? 0.5 : 1)").is_err());
        assert!(lowering.new_element(paywall_id, Some(footer_col.element), "PlanCard(name=\"Yearly\")").is_err());
        assert!(lowering.new_element(paywall_id, Some(footer_col.element), "button id=\"buy\" press=buy").is_err());
    }

    #[test]
    fn stillwater_new_element_lowers_pasted_component_scoped_button_in_frame() {
        let host = compile_folder(STILLWATER_FILES);
        let lowering = Lowering::of(&host);
        let paywall_id = find_component(&host, "Paywall");
        let buy_key = find_element_by_id(&host, "Paywall", "buy");
        let buy_parent_idx = host
            .map
            .components
            .iter()
            .find(|c| c.name == "Paywall")
            .and_then(|c| c.elements.get(buy_key.element as usize))
            .and_then(|el| el.parent)
            .expect("Paywall buy button parent");

        let pasted_buy = "\
button class=Buy disabled=busy press=buy id=\"buy_2\"
  text (selected == \"annual_offer\" ? \"Claim the offer\" : \"Continue\") class=BuyLabel";
        let lowered = lowering
            .new_element(paywall_id, Some(buy_parent_idx), pasted_buy)
            .unwrap_or_else(|e| panic!("component-scoped new_element refused pasted buy button: {e:#?}"));
        assert_eq!(lowered.len(), 2, "pasted buy button should lower button + child text");

        // Oracle: compare against a full recompile of Stillwater with the same
        // pasted button appended inside the buy button's parent column.
        let mut modified_paywall = String::new();
        for line in STILLWATER_FILES.iter().find(|(p, _)| *p == "paywall.pr").unwrap().1.lines() {
            modified_paywall.push_str(line);
            modified_paywall.push('\n');
            if line.contains("The purchase did not go through") {
                modified_paywall.push_str("            button class=Buy disabled=busy press=buy id=\"buy_2\"\n");
                modified_paywall.push_str("              text (selected == \"annual_offer\" ? \"Claim the offer\" : \"Continue\") class=BuyLabel\n");
            }
        }
        let oracle_files: Vec<(&str, &str)> = STILLWATER_FILES
            .iter()
            .map(|(p, s)| if *p == "paywall.pr" { (*p, modified_paywall.as_str()) } else { (*p, *s) })
            .collect();
        let oracle_host = compile_folder(&oracle_files);
        let want_btn_key = find_element_by_id(&oracle_host, "Paywall", "buy_2");
        let want_btn = ElementObjectRow::from_plan(&oracle_host.plan, want_btn_key).expect("oracle button");
        let want_txt = ElementObjectRow::from_plan(
            &oracle_host.plan,
            ElementKey { component: want_btn_key.component, element: want_btn_key.element + 1 },
        )
        .expect("oracle text");
        assert_eq!(lowered[0], want_btn, "pasted button lowering must match full recompile");
        assert_eq!(lowered[1], want_txt, "pasted dynamic text lowering must match full recompile");
    }

    #[test]
    fn color_inheritance_returns_affected_descendants() {
        let files: &[(&str, &str)] = &[(
            "main.pr",
            "\
routes nav
  page \"/page\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"page\"
        Page()

component Page
  view
    column id=\"container\" color=\"#111111\"
      text \"Child 1\" id=\"c1\"
      box
        text \"Child 2\" id=\"c2\"
      text \"Own color\" color=\"#222222\" id=\"c3\"
",
        )];
        let host = compile_folder(files);
        let lowering = Lowering::of(&host);
        let root = find_element_by_id(&host, "Page", "container");
        let c1 = find_element_by_id(&host, "Page", "c1");
        let c2 = find_element_by_id(&host, "Page", "c2");
        let c3 = find_element_by_id(&host, "Page", "c3");

        let changed = lowering.with_look(root, "color", "\"#ff0000\"").expect("with_look color");
        let keys: BTreeSet<ElementKey> = changed.iter().map(|(k, _)| *k).collect();
        assert!(keys.contains(&root), "target root returned");
        assert!(keys.contains(&c1), "inheriting direct child returned");
        assert!(keys.contains(&c2), "inheriting grandchild returned");
        assert!(!keys.contains(&c3), "child with own color unaffected");

        // Verify exact match against a full recompile.
        let edited = files[0].1.replace("#111111", "#ff0000");
        let recompiled = compile_folder(&[("main.pr", &edited)]);
        for (k, rows) in changed {
            assert_eq!(rows, ElementObjectRow::from_plan(&recompiled.plan, k).unwrap());
        }
    }

    /// UNIV-8374 P2 #1: paragraph typography edits propagate `PARAGRAPH_INHERITED`
    /// properties into child runs while preserving each run's own overrides.
    #[test]
    fn paragraph_typography_edit_propagates_to_runs_and_matches_oracle() {
        let base_src = "\
routes nav
  page \"/page\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"page\"
        Page()

component Page
  view
    column
      text id=\"para\" font-size=16 letter-spacing=0
        text \"Hello \"
        text \"world\" font-weight=700 color=\"#cc0000\"
";
        let host = compile_folder(&[("main.pr", base_src)]);
        let lowering = Lowering::of(&host);
        let para = find_element_by_id(&host, "Page", "para");

        let changed = lowering.with_look(para, "font-size", "24").expect("paragraph font-size");
        let edited = base_src.replace("font-size=16", "font-size=24");
        let recompiled = compile_folder(&[("main.pr", &edited)]);
        let expected = ElementObjectRow::from_plan(&recompiled.plan, para).unwrap();
        assert_eq!(changed[0].1, expected);

        let changed_ls = lowering.with_look(para, "letter-spacing", "1.5").expect("paragraph letter-spacing");
        let edited_ls = base_src.replace("letter-spacing=0", "letter-spacing=1.5");
        let recompiled_ls = compile_folder(&[("main.pr", &edited_ls)]);
        let expected_ls = ElementObjectRow::from_plan(&recompiled_ls.plan, para).unwrap();
        assert_eq!(changed_ls[0].1, expected_ls);
    }

    /// UNIV-8374 P2 #2: untouched dynamic look overrides take precedence over
    /// style-sourced defaults, while explicit edits (including shorthand overlaps)
    /// override them.
    #[test]
    fn untouched_dynamic_look_beats_style_default_until_overridden() {
        let base_src = "\
routes nav
  page \"/page\"

style Card
  padding-top=10
  background-color=\"#eeeeee\"

component App
  state pad = 28
  view
    for e in stack(nav) key=e.id
      if e.name == \"page\"
        Page(top_pad=pad)

component Page
  props
    top_pad: number
  view
    box id=\"card\" class=Card padding-top=top_pad opacity=1
      text \"Hi\"
";
        let host = compile_folder(&[("main.pr", base_src)]);
        let lowering = Lowering::of(&host);
        let card = find_element_by_id(&host, "Page", "card");

        // Editing an unrelated property (`opacity`) must NOT let `Card`'s
        // `padding-top=10` clobber the untouched dynamic `padding-top=top_pad`.
        let changed = lowering.with_look(card, "opacity", "0.5").expect("edit opacity");
        let edited = base_src.replace("opacity=1", "opacity=0.5");
        let recompiled = compile_folder(&[("main.pr", &edited)]);
        assert_eq!(changed[0].1, ElementObjectRow::from_plan(&recompiled.plan, card).unwrap());

        // Setting shorthand `padding=20` explicitly overrides dynamic `padding-top`.
        let changed_pad = lowering.with_look(card, "padding", "20").expect("edit padding shorthand");
        let edited_pad = base_src.replace("padding-top=top_pad opacity=1", "padding=20 opacity=1");
        let recompiled_pad = compile_folder(&[("main.pr", &edited_pad)]);
        assert_eq!(changed_pad[0].1, ElementObjectRow::from_plan(&recompiled_pad.plan, card).unwrap());
    }

    /// UNIV-8374 P2 #3: conditional `class=(cond ? StyleA : StyleB)` is refused
    /// instead of silently dropping style properties.
    #[test]
    fn conditional_class_is_refused() {
        let base_src = "\
routes nav
  page \"/page\"

style A
  padding=8

style B
  padding=20

component App
  state on = true
  view
    for e in stack(nav) key=e.id
      if e.name == \"page\"
        Page(on=on)

component Page
  props
    on: boolean
  view
    box id=\"card\" class=(on ? A : B)
      text \"Hi\"
";
        let host = compile_folder(&[("main.pr", base_src)]);
        let lowering = Lowering::of(&host);
        let card = find_element_by_id(&host, "Page", "card");
        assert!(lowering.with_look(card, "opacity", "0.5").is_err());
    }

    /// UNIV-8374 P2 #4: `new_element` preserves build assets and drawings so
    /// literal `image`, `video`, `symbol`, and `svg` elements lower accurately.
    #[test]
    fn new_element_supports_build_assets_and_drawings() {
        let base_src = "\
routes nav
  page \"/page\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"page\"
        Page()

component Page
  view
    column id=\"container\"
      text \"Hello\"
";
        let files = [("main.pr", base_src)];
        let assets = [
            Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 320, height: 180 }, bytes: 1024 },
            Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 640, height: 360 }, bytes: 2048 },
        ];
        let drawings = [crate::Drawing {
            set: "lucide",
            name: "x",
            width: 24.0,
            height: 24.0,
            body: "<path d=\"M18 6L6 18M6 6l12 12\" stroke=\"currentColor\" stroke-width=\"2\"/>",
        }];
        let program = check_in(&files, &assets, &drawings, "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let header = Header { app: "app", experience: "lowering", version: 1 };
        let host = emit_for_host(&program, &files, &header).unwrap_or_else(|r| panic!("{}", r.text(&files)));
        let lowering = Lowering::of(&host);
        let root = find_element_by_id(&host, "Page", "container");

        for snippet in [
            "image \"assets/hero.png\" width=160 height=90",
            "video \"assets/intro.mp4\" width=160 height=90",
            "symbol \"lucide:x\" width=24 height=24",
            "svg viewBox=\"0 0 24 24\" width=24 height=24\n  circle cx=12 cy=12 r=10",
        ] {
            let inserted = lowering.new_element(root.component, Some(root.element), snippet).unwrap_or_else(|r| panic!("snippet `{snippet}` failed: {r:?}"));
            assert_eq!(inserted.len(), 1, "snippet `{snippet}` should lower to 1 element");

            let indented = snippet.lines().map(|l| format!("      {l}")).collect::<Vec<_>>().join("\n");
            let full_src = format!("{base_src}{indented}\n");
            let full_files = [("main.pr", full_src.as_str())];
            let full_prog = check_in(&full_files, &assets, &drawings, "main").unwrap_or_else(|r| panic!("{}", r.text(&full_files)));
            let full_host = emit_for_host(&full_prog, &full_files, &header).unwrap_or_else(|r| panic!("{}", r.text(&full_files)));
            let full_key = ElementKey { component: root.component, element: 2 };
            let expected = ElementObjectRow::from_plan(&full_host.plan, full_key).unwrap();
            assert_eq!(inserted[0], expected, "oracle mismatch for `{snippet}`");
        }
    }

    /// UNIV-8374 follow-up P2: editing an unrelated property (`opacity`) on a
    /// paragraph with a dynamic `PARAGRAPH_INHERITED` property (`font-size`)
    /// preserves the inherited dynamic property on child runs (matching full recompile).
    #[test]
    fn paragraph_unrelated_edit_preserves_dynamic_inherited_font_size_on_runs() {
        let base_src = "\
routes nav
  page \"/page\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"page\"
        Page(dyn_size=18, dyn_color=\"#112233\")

component Page
  props
    dyn_size: number
    dyn_color: string
  view
    column
      text id=\"para\" font-size=dyn_size color=dyn_color opacity=1
        text \"Hello \"
        text \"world\" font-weight=700
";
        let edited_src = base_src.replace("opacity=1", "opacity=0.5");
        let host = compile_folder(&[("main.pr", base_src)]);
        let expected_host = compile_folder(&[("main.pr", &edited_src)]);
        let lowering = Lowering::of(&host);
        let para = find_element_by_id(&host, "Page", "para");
        let updates = lowering.with_look(para, "opacity", "0.5").expect("opacity edit succeeds");
        let actual = updates.into_iter().find(|(k, _)| *k == para).map(|(_, rows)| rows).expect("para row");
        let expected = ElementObjectRow::from_plan(&expected_host.plan, para).expect("expected para row");
        assert_eq!(actual, expected, "paragraph child runs must preserve dynamic inherited font-size/color");
    }

    /// UNIV-8400 P2 #3: a child run with literal `font-family="Brand"` and
    /// dynamic `font-weight=(bold ? 700 : 400)` keeps its dynamic `FaceDecl::Running`
    /// when an unrelated property (`opacity`) is edited on the paragraph.
    #[test]
    fn paragraph_unrelated_edit_preserves_run_dynamic_weight_alongside_literal_font_family() {
        let base_src = "\
routes nav
  page \"/page\"

font \"Brand\"
  400 = \"assets/brand-regular.ttf\"
  700 = \"assets/brand-bold.ttf\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"page\"
        Page(bold=true)

component Page
  props
    bold: boolean
  view
    column
      text id=\"para\" opacity=1
        text \"Brand \" font-family=\"Brand\" font-weight=(bold ? 700 : 400)
        text \"plain\"
";
        let edited_src = base_src.replace("opacity=1", "opacity=0.5");
        let assets = [
            crate::Asset { path: "assets/brand-regular.ttf", kind: AssetKind::Font, bytes: 1024 },
            crate::Asset { path: "assets/brand-bold.ttf", kind: AssetKind::Font, bytes: 1024 },
        ];
        let header = Header { app: "app", experience: "lowering", version: 1 };
        let base_files = [("main.pr", base_src)];
        let base_prog = check_in(&base_files, &assets, &[], "main").unwrap_or_else(|r| panic!("{}", r.text(&base_files)));
        let host = emit_for_host(&base_prog, &base_files, &header).unwrap_or_else(|r| panic!("{}", r.text(&base_files)));
        let edited_files = [("main.pr", edited_src.as_str())];
        let edited_prog = check_in(&edited_files, &assets, &[], "main").unwrap_or_else(|r| panic!("{}", r.text(&edited_files)));
        let expected_host = emit_for_host(&edited_prog, &edited_files, &header).unwrap_or_else(|r| panic!("{}", r.text(&edited_files)));

        let lowering = Lowering::of(&host);
        let para = find_element_by_id(&host, "Page", "para");
        let updates = lowering.with_look(para, "opacity", "0.5").expect("opacity edit succeeds");
        let actual = updates.into_iter().find(|(k, _)| *k == para).map(|(_, rows)| rows).expect("para row");
        let expected = ElementObjectRow::from_plan(&expected_host.plan, para).expect("expected para row");
        assert_eq!(actual, expected, "run with literal font-family + dynamic font-weight must keep its dynamic face");
    }

    #[test]
    fn fast_look_matches_full_compile_for_common_literal_properties() {
        let base_src = "\
routes nav
  page \"/page\"

style Card
  width=\"100%\" padding=16 gap=12 border-radius=12 background-color=\"#112233\" opacity=1

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"page\"
        Page()

component Page
  view
    column id=\"card\" class=Card
      text \"Hello\"
";
        let host = compile_folder(&[("main.pr", base_src)]);
        let lowering = Lowering::of(&host);
        let card = find_element_by_id(&host, "Page", "card");
        for (prop, val, replacement) in [
            ("padding", "24", "column id=\"card\" class=Card padding=24"),
            ("padding", "\"10 20 30 40\"", "column id=\"card\" class=Card padding=\"10 20 30 40\""),
            ("padding-top", "18", "column id=\"card\" class=Card padding-top=18"),
            ("gap", "20", "column id=\"card\" class=Card gap=20"),
            ("width", "320", "column id=\"card\" class=Card width=320"),
            ("width", "\"50%\"", "column id=\"card\" class=Card width=\"50%\""),
            ("opacity", "0.5", "column id=\"card\" class=Card opacity=0.5"),
            ("border-radius", "24", "column id=\"card\" class=Card border-radius=24"),
            ("background-color", "\"#336699\"", "column id=\"card\" class=Card background-color=\"#336699\""),
        ] {
            let edited_src = base_src.replace("column id=\"card\" class=Card", replacement);
            let expected_host = compile_folder(&[("main.pr", &edited_src)]);
            let expected = ElementObjectRow::from_plan(&expected_host.plan, card).expect("expected rows");
            let updates = lowering.with_look(card, prop, val).unwrap_or_else(|e| panic!("{prop}={val}: {e:?}"));
            let actual = updates.into_iter().find(|(k, _)| *k == card).map(|(_, rows)| rows).expect("actual rows");
            assert_eq!(actual, expected, "fast look mismatch for {prop}={val}");
        }

        // Also verify overriding a style-inherited `calc(env(...))` padding with a literal.
        let env_src = "\
routes nav
  page \"/page\"

style Screen
  width=\"100%\" height=\"100%\"
  padding=\"calc(env(safe-area-inset-top) + 64) 24 34 24\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"page\"
        Page()

component Page
  view
    column id=\"screen\" class=Screen
      text \"Hi\"
";
        let env_host = compile_folder(&[("main.pr", env_src)]);
        let env_lowering = Lowering::of(&env_host);
        let screen = find_element_by_id(&env_host, "Page", "screen");
        let edited_env = env_src.replace("column id=\"screen\" class=Screen", "column id=\"screen\" class=Screen padding=16");
        let expected_env = ElementObjectRow::from_plan(&compile_folder(&[("main.pr", &edited_env)]).plan, screen).expect("expected env rows");
        let actual_env = env_lowering.with_look(screen, "padding", "16").expect("env override").into_iter().find(|(k, _)| *k == screen).map(|(_, r)| r).expect("actual env rows");
        assert_eq!(actual_env, expected_env, "fast look mismatch overriding calc(env(...)) padding");
    }

    #[test]
    fn from_checked_matches_lowering_of_for_live_edits() {
        let src = "\
routes nav
  page \"/page\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"page\"
        Page()

component Page
  view
    column id=\"card\" padding=12 background-color=\"#ffffff\"
      text \"Hello\" id=\"title\" color=\"#111111\"
";
        let files = [("main.pr", src)];
        let checked = check_in(&files, &[], &[], "main").expect("checked");
        let header = Header { app: "app", experience: "main", version: 1 };
        let host = emit_for_host(&checked, &files, &header).expect("emit_for_host");
        let from_host = Lowering::of(&host);
        let from_checked = Lowering::from_checked(&checked, &files, &header, &host.plan);

        let card = find_element_by_id(&host, "Page", "card");
        let title = find_element_by_id(&host, "Page", "title");
        assert_eq!(
            from_checked.with_look(card, "padding", "24").expect("from_checked look"),
            from_host.with_look(card, "padding", "24").expect("from_host look"),
        );
        assert_eq!(
            from_checked.with_words(title, "Updated").expect("from_checked words"),
            from_host.with_words(title, "Updated").expect("from_host words"),
        );
    }

    #[test]
    fn new_element_targets_same_named_component_by_file() {
        let main_src = "\
use Card from \"first\"

routes nav
  home \"/home\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Card(title=\"Alpha\")
";
        let first_src = "\
component Card
  props
    title: string
  view
    column id=\"first_body\"
      text title
";
        let second_src = "\
component Card
  props
    label: string
  view
    column id=\"second_body\"
      text label
";
        let host = compile_folder(&[
            ("main.pr", main_src),
            ("first.pr", first_src),
            ("second.pr", second_src),
        ]);
        let lowering = Lowering::of(&host);
        let second_body = host
            .map
            .components
            .iter()
            .find_map(|c| {
                let comp_file = host.map.files.get(c.at.file as usize).map(|f| f.path.as_str());
                if comp_file != Some("second.pr") || c.name != "Card" {
                    return None;
                }
                c.elements.iter().find(|e| e.id.as_deref() == Some("second_body")).map(|e| e.key)
            })
            .expect("second.pr Card#second_body");

        // `label` exists only on second.pr's Card; selecting first.pr's Card would fail or return the wrong element.
        let inserted = lowering
            .new_element(second_body.component, Some(second_body.element), "text label id=\"dup\"")
            .expect("second.pr Card lowers prop `label`");
        assert_eq!(inserted.len(), 1);
        let plan = lowering
            .new_element_plan(second_body.component, Some(second_body.element), "text label id=\"dup\"")
            .expect("second.pr Card emits insert plan");
        assert_eq!(plan.rows, inserted);
        assert_eq!(plan.inserted_elements.len(), 1);
    }

    #[test]
    fn new_element_skips_aligned_comments_when_splicing_into_parent() {
        let src = "\
routes nav
  home \"/home\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page(label=\"Go\")

component Page
  props
    label: string
  view
    column id=\"body\"
      text \"First\"
// aligned comment inside column must not end its block
      text \"Existing\"
";
        let host = compile_folder(&[("main.pr", src)]);
        let lowering = Lowering::of(&host);
        let body = find_element_by_id(&host, "Page", "body");
        let pasted = "button id=\"pasted\"\n  text label";
        let rows = lowering
            .new_element(body.component, Some(body.element), pasted)
            .expect("comment inside parent block does not misplace inserted subtree");
        assert_eq!(rows.len(), 2, "must return pasted button + child text, not Existing");
        let plan = lowering
            .new_element_plan(body.component, Some(body.element), pasted)
            .expect("insert plan succeeds past aligned comment");
        assert_eq!(plan.rows, rows);
        assert_eq!(plan.inserted_elements.len(), 2);
    }

    #[test]
    fn new_element_resolves_pattern_backed_haptic_animation_and_matches_plan() {
        let brand_src = "\
haptic coin_burst
  0ms duration=20ms intensity=0.4
  80ms duration=35ms intensity=0.9

keyframes celebrate
  0ms opacity=0
  300ms opacity=1
  haptic \"coin_burst\"
";
        let main_src = "\
routes nav
  home \"/home\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page()

component Page
  view
    column id=\"body\"
      text \"Existing\"
";
        let files = [("brand.pr", brand_src), ("main.pr", main_src)];
        let host = compile_folder(&files);
        let lowering = Lowering::of(&host);
        let body = find_element_by_id(&host, "Page", "body");

        for snippet in [
            "text \"Hi\" animation=\"celebrate\"",
            "text \"Enter\" -primer-enter-animation=\"celebrate\"",
            "box\n  text \"Nested\" animation=\"celebrate\"",
        ] {
            let inserted = lowering
                .new_element(body.component, Some(body.element), snippet)
                .unwrap_or_else(|r| panic!("new_element failed for `{snippet}`: {r:?}"));
            let plan = lowering
                .new_element_plan(body.component, Some(body.element), snippet)
                .unwrap_or_else(|r| panic!("new_element_plan failed for `{snippet}`: {r:?}"));
            assert_eq!(plan.rows, inserted, "new_element vs new_element_plan mismatch for `{snippet}`");

            // Also verify against a full recompile oracle.
            let indented = snippet.lines().map(|l| format!("      {l}")).collect::<Vec<_>>().join("\n");
            let full_main = format!("{main_src}{indented}\n");
            let full_host = compile_folder(&[("brand.pr", brand_src), ("main.pr", full_main.as_str())]);
            for (offset, actual_row) in inserted.iter().enumerate() {
                let key = ElementKey { component: body.component, element: 2 + offset as u32 };
                let expected = ElementObjectRow::from_plan(&full_host.plan, key).expect("oracle row");
                assert_eq!(*actual_row, expected, "oracle mismatch at offset {offset} for `{snippet}`");
            }
        }
    }

    #[test]
    fn precomputed_lowering_insert_plan_matches_live_lowering_and_runtime_eval() {
        let src = "\
theme
  surface = \"light-dark(#FFFFFF, #111827)\"
  ink = \"light-dark(#111827, #F9FAFB)\"

style pill
  padding=\"8 16\"
  border-radius=999
  background-color=\"surface\"

routes nav
  home \"/home\"

component App
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Card(label=\"Continue\", enabled=true)

component Card
  props
    label: string
    enabled: boolean

  state selected: boolean = false

  action toggle
    selected = not selected

  view
    column id=\"body\" padding=16 gap=8
      text \"Static\" id=\"leaf\"
      stack id=\"layer\"
        box id=\"overlay\" width=24 height=24
";
        let host = compile_folder(&[("main.pr", src)]);
        let live: Arc<dyn ElementLowering> = Arc::new(Lowering::of(&host));
        let body = find_element_by_id(&host, "Card", "body");
        let layer = find_element_by_id(&host, "Card", "layer");
        let leaf = find_element_by_id(&host, "Card", "leaf");

        let cases: &[(Option<u32>, &str, usize)] = &[
            // Root-level insert (`parent = None`) with theme + rem sizing.
            (
                None,
                "box id=\"root_box\" background-color=\"surface\" padding=\"1rem\"",
                1,
            ),
            // Child insert with prop text binding + style class.
            (
                Some(body.element),
                "text label id=\"prop_text\" class=pill color=\"ink\" font-size=\"1.25rem\"",
                1,
            ),
            // Nested multi-element subtree with own state, props, `:disabled`, and action binding.
            (
                Some(body.element),
                "box id=\"group\" gap=8 opacity=(selected ? 1 : 0.6)\n  button id=\"cta\" disabled=(not enabled) press=toggle\n    text label id=\"cta_label\"\n  text (selected ? \"On\" : \"Off\") id=\"status\"",
                4,
            ),
            // Stack parent insert testing child placement under `stack`.
            (
                Some(layer.element),
                "box id=\"badge\" width=12 height=12 background-color=\"ink\"",
                1,
            ),
            // A shipped library's tags, which the file does not bring in.
            (
                Some(body.element),
                "model3d \"\" width=260 height=160",
                1,
            ),
            (
                Some(body.element),
                "box id=\"held\"\n  model3d \"\" width=20 height=20\n  model3d \"\" width=20 height=20",
                3,
            ),
        ];

        let mut precomputed = PrecomputedLowering::new();
        let mut expected_plans = Vec::new();
        for &(parent, snippet, expected_count) in cases {
            let live_plan = live
                .new_element_plan(body.component, parent, snippet)
                .unwrap_or_else(|e| panic!("live new_element_plan failed for `{snippet}`: {e}"));
            let live_rows = live
                .new_element(body.component, parent, snippet)
                .unwrap_or_else(|e| panic!("live new_element failed for `{snippet}`: {e}"));
            assert_eq!(
                live_plan.rows, live_rows,
                "live rows mismatch for `{snippet}`"
            );
            assert_eq!(
                live_plan.inserted_elements.len(),
                expected_count,
                "element count mismatch for `{snippet}`"
            );
            assert_eq!(
                live_plan.validate(),
                Ok(()),
                "live plan failed validate for `{snippet}`"
            );

            // Simulate the `primer-compiler-wasm` -> wire JSON -> `nux_lowering_json` boundary:
            // encode only the plan bytes + IDs + component map and reconstruct via `primer-map`.
            let plan_bytes = live_plan
                .encode_plan_bytes()
                .unwrap_or_else(|e| panic!("encode_plan_bytes failed for `{snippet}`: {e:?}"));
            let limits = live_plan.limits();
            let decoded = LoweredInsertPlan::from_plan_bytes(
                &plan_bytes,
                live_plan.target_component,
                live_plan.inserted_elements.clone(),
                live_plan.component_map.clone(),
                limits,
            )
            .unwrap_or_else(|e| panic!("from_plan_bytes failed for `{snippet}`: {e}"));
            assert_eq!(
                decoded, live_plan,
                "byte-roundtripped insert plan diverged for `{snippet}`"
            );

            let decoded_with_rows = LoweredInsertPlan::from_plan_bytes_with_rows(
                live_plan.rows.clone(),
                &plan_bytes,
                live_plan.target_component,
                live_plan.inserted_elements.clone(),
                live_plan.component_map.clone(),
                limits,
            )
            .unwrap_or_else(|e| panic!("from_plan_bytes_with_rows failed for `{snippet}`: {e}"));
            assert_eq!(decoded_with_rows, live_plan);

            precomputed.insert_element_plan(body.component, parent, snippet, decoded);
            expected_plans.push((parent, snippet, live_plan, live_rows));
        }

        let precomputed_dyn: Arc<dyn ElementLowering> = Arc::new(precomputed);
        for (parent, snippet, live_plan, live_rows) in expected_plans {
            let pre_plan = precomputed_dyn
                .new_element_plan(body.component, parent, snippet)
                .unwrap_or_else(|e| {
                    panic!("precomputed new_element_plan failed for `{snippet}`: {e}")
                });
            let pre_rows = precomputed_dyn
                .new_element(body.component, parent, snippet)
                .unwrap_or_else(|e| panic!("precomputed new_element failed for `{snippet}`: {e}"));
            assert_eq!(
                pre_plan, live_plan,
                "precomputed vs live LoweredInsertPlan mismatch for `{snippet}`"
            );
            assert_eq!(
                pre_rows, live_rows,
                "precomputed vs live new_element mismatch for `{snippet}`"
            );

            // Evaluate runtime bindings (`light-dark`, `rem`, props, own state, `:disabled`)
            // on BOTH live and roundtripped plans and assert exact `nux_machine::component_view` parity.
            let card_in_live = *live_plan
                .component_map
                .get(&body.component)
                .expect("Card in live component_map");
            let card_in_pre = *pre_plan
                .component_map
                .get(&body.component)
                .expect("Card in precomputed component_map");
            assert_eq!(card_in_pre, card_in_live);

            for (dark, selected, enabled) in [(false, false, true), (true, true, false)] {
                let props = vec![
                    (0, primer_plan::Value::Text("Upgrade".to_owned())),
                    (1, primer_plan::Value::Bool(enabled)),
                ];
                let own = vec![(0, primer_plan::Value::Bool(selected))];
                let env = nux_machine::Environment {
                    dark,
                    ..nux_machine::Environment::default()
                };
                let place = nux_machine::Place {
                    width: primer_plan::Number::new(390.0).expect("finite width"),
                    height: primer_plan::Number::new(844.0).expect("finite height"),
                    ..nux_machine::Place::default()
                };
                let live_eval = nux_machine::component_view(
                    &live_plan.plan,
                    card_in_live,
                    &props,
                    &own,
                    env.clone(),
                    place,
                )
                .unwrap_or_else(|e| panic!("live component_view failed for `{snippet}`: {e:?}"));
                let pre_eval = nux_machine::component_view(
                    &pre_plan.plan,
                    card_in_pre,
                    &props,
                    &own,
                    env,
                    place,
                )
                .unwrap_or_else(|e| {
                    panic!("precomputed component_view failed for `{snippet}`: {e:?}")
                });
                assert_eq!(
                    pre_eval, live_eval,
                    "component_view runtime parity mismatch for `{snippet}` (dark={dark}, selected={selected})"
                );
            }
        }

        // Edge cases: invalid inserts must fail on both live and precomputed backends.
        let invalid_cases: &[(ComponentId, Option<u32>, &str)] = &[
            (ComponentId(999), Some(0), "text \"Unknown component\""),
            (body.component, Some(999), "text \"Unknown parent\""),
            (
                body.component,
                Some(leaf.element),
                "text \"Leaf cannot hold children\"",
            ),
            (body.component, Some(body.element), "unknown_tag \"Nope\""),
            (body.component, Some(body.element), "text missing_prop"),
            (
                body.component,
                Some(body.element),
                "Card(label=\"x\", enabled=true)",
            ),
            (
                body.component,
                Some(body.element),
                "if selected\n  text \"branch\"",
            ),
        ];
        for &(comp, parent, snippet) in invalid_cases {
            assert!(
                live.new_element_plan(comp, parent, snippet).is_err(),
                "live lowering must reject invalid insert `{snippet}` under ({comp:?}, {parent:?})"
            );
            assert!(
                precomputed_dyn
                    .new_element_plan(comp, parent, snippet)
                    .is_err(),
                "precomputed lowering must reject missing/invalid insert `{snippet}` under ({comp:?}, {parent:?})"
            );
        }
        // Mismatched lookup keys (wrong parent or wrong source) must miss on `PrecomputedLowering`.
        assert!(
            precomputed_dyn
                .new_element_plan(
                    body.component,
                    Some(layer.element),
                    "text label id=\"prop_text\" class=pill color=\"ink\" font-size=\"1.25rem\""
                )
                .is_err()
        );
        assert!(
            precomputed_dyn
                .new_element_plan(
                    body.component,
                    None,
                    "text label id=\"prop_text\" class=pill color=\"ink\" font-size=\"1.25rem\""
                )
                .is_err()
        );
    }
}
