//! Instance overrides (`override "<path>"` blocks and inline root look /
//! `press=` attributes on component `use` call sites).
//!
//! Parsing and caller-scope typing run inside [`Checker::use_of`]; target
//! resolution, property/content/animation/control validation, and text-face /
//! symbol-geometry computation run in [`Checker::check_use_overrides`] once
//! every component view, `animator`, and `keyframes` heading has been checked.

use crate::hashed::{HashMap, HashSet};

use super::look::{Within, expand_collapsed_shorthands, fill_unset_shown, resolve_borders_and_shorthands};
use super::view::motion_props_overlap;
use super::Checker;
use crate::checked::{
    AttributeDecl, AttributeFrom, Call, Content, ElementDecl, Expr, ExprKind, ImageFit, NamedSlotFill,
    OverrideContent, Picture, Press, Shown, StyleLines, Symbol, UseDecl, UseOverride, ViewNode,
    eval_slot_bool, reachable_slot_arms,
};
use crate::refusals::{self as ids, Raised, Remedy, Seen, Written};
use crate::syntax::{self as syn, Span};
use crate::words;

#[derive(Clone, Copy)]
enum ViewStep {
    Index(usize),
    Then,
    Otherwise,
    Case(usize),
    UseChild(usize),
    NamedSlot(usize, usize),
    Fallback(usize),
}

struct IdMatch {
    is_element: bool,
    steps: Vec<ViewStep>,
    parent_is_stack: bool,
    in_for: bool,
}

#[derive(Clone)]
struct UseHop {
    owner_comp: usize,
    use_span: Span,
    use_steps: Vec<ViewStep>,
    target_comp: usize,
}

struct ResolvedTarget {
    hops: Vec<UseHop>,
    comp: usize,
    steps: Vec<ViewStep>,
    parent_is_stack: bool,
}

type InstanceKey = (Vec<(usize, Span)>, usize, Span);

fn is_symbol_sizing_prop(name: &str) -> bool {
    matches!(
        name,
        "width"
            | "height"
            | "min-width"
            | "max-width"
            | "min-height"
            | "max-height"
            | "padding-top"
            | "padding-right"
            | "padding-bottom"
            | "padding-left"
            | "border-width"
            | "border-top-width"
            | "border-right-width"
            | "border-bottom-width"
            | "border-left-width"
            | "border-style"
            | "border-top-style"
            | "border-right-style"
            | "border-bottom-style"
            | "border-left-style"
    )
}

fn press_span(press: &Press) -> Span {
    match press {
        Press::Action { span, .. } | Press::Prop { span, .. } => *span,
    }
}

struct SlotFills<'v> {
    owner_comp: usize,
    file: usize,
    default: &'v [ViewNode],
    named: &'v [NamedSlotFill],
    caller_visited_len: usize,
    parent: Option<&'v SlotFills<'v>>,
}

struct FoundControl {
    file: usize,
    at: Span,
    tag: String,
}

struct FontRunMeta {
    span: Span,
    owns_family: bool,
    owns_style: bool,
    owns_weight: bool,
    own_family_raw: Option<Shown>,
    own_style_raw: Option<Shown>,
    own_weight_raw: Option<Shown>,
    family: Option<String>,
    slants: (bool, bool),
    weights: Option<Vec<f64>>,
}

#[derive(Clone, Default)]
struct TypoOverrideVals {
    family: Option<Option<String>>,
    family_shown: Option<(Shown, Span)>,
    slants: Option<(bool, bool)>,
    style_shown: Option<Shown>,
    weights: Option<Option<Vec<f64>>>,
    weight_shown: Option<Shown>,
}

struct TypoTarget {
    file: usize,
    hops: Vec<UseHop>,
    hop_keys: Vec<(usize, Span)>,
    comp: usize,
    steps: Vec<ViewStep>,
    target_span: Span,
    target_run: bool,
    target_paragraph: bool,
    prior_direct: Vec<(usize, Vec<ViewStep>, usize)>,
    prior_para: Vec<(usize, Vec<ViewStep>, usize)>,
    ov_idx: usize,
}

fn expr_mentions_has_slot(meter: &super::meter::Meter, expr: &Expr) -> bool {
    if !meter.charge(1) {
        return true;
    }
    if matches!(expr.kind, ExprKind::Call(Call::HasSlot(_))) {
        return true;
    }
    let mut found = false;
    expr.each_part(&mut |child| {
        if !found && expr_mentions_has_slot(meter, child) {
            found = true;
        }
    });
    found
}

impl<'a> Checker<'a> {
    /// Parses and types one `override "<path>"` child block beneath a component
    /// use in `parent`. Called from [`Checker::use_of`].
    pub(super) fn parse_use_override(
        &mut self,
        parent: usize,
        file: usize,
        used_name: &str,
        override_el: &'a syn::Element,
        seen_overrides: &mut HashMap<String, Span>,
    ) -> Option<UseOverride> {
        let target_text = match &override_el.content {
            Some(expr) if override_el.arguments.is_none() && override_el.parts.is_empty() => match &expr.kind {
                syn::ExprKind::Text(path) if !path.is_empty() => Some((path.as_str(), expr.span)),
                _ => None,
            },
            _ => None,
        };
        let Some((target_path, target_span)) = target_text else {
            let message = format!(
                "expected `{} \"<id>\"` with a quoted target path beneath a use of `{used_name}`",
                words::OVERRIDE
            );
            self.refuse(file, override_el.span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
            return None;
        };
        let head_span = Span::new(override_el.tag.span.start, target_span.end);
        if let Some(&first_at) = seen_overrides.get(target_path) {
            let message = format!(
                "`{} \"{target_path}\"` is given twice on this use of `{used_name}`",
                words::OVERRIDE
            );
            let also = vec![Seen {
                file,
                at: first_at,
                note: format!("the first `{} \"{target_path}\"` is here", words::OVERRIDE),
            }];
            self.raise(Raised {
                also,
                ..Raised::new(file, head_span, ids::OVERRIDE_TWICE, message, ids::OVERRIDE_TWICE.remedy())
            });
            return None;
        }
        seen_overrides.insert(target_path.to_owned(), head_span);

        let mut given: HashSet<&'a str> = HashSet::new();
        let mut attributes: Vec<AttributeDecl> = Vec::new();
        let mut press: Option<Press> = None;
        for attr in self.meter.each(&override_el.attributes) {
            let attr_name = attr.name.text.as_str();
            if !given.insert(attr_name) {
                let message = format!("`{attr_name}` is given twice inside `{} \"{target_path}\"`", words::OVERRIDE);
                self.refuse(file, attr.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                continue;
            }
            if attr_name == words::PRESS {
                press = self.press(parent, &attr.value);
            } else if attr_name != words::TRANSITION && let Some(takes) = words::takes(attr_name) {
                if let Some(shown) = self.look_value(file, Within::Tag(parent), attr_name, takes, &attr.value) {
                    attributes.push(AttributeDecl {
                        span: attr.span,
                        name: attr.name.clone(),
                        value: shown,
                        from: AttributeFrom::Element,
                        disabled: None,
                        lines: StyleLines::default(),
                    });
                }
            } else {
                let message = format!(
                    "`{attr_name}` cannot be set inside `{} \"{target_path}\"`: only look properties and `{}=` are allowed",
                    words::OVERRIDE,
                    words::PRESS
                );
                self.refuse(file, attr.name.span, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
            }
        }

        let mut content: Option<OverrideContent> = None;
        for child in self.meter.each(&override_el.children) {
            let syn::Node::Element(child_el) = child else {
                let at = match child {
                    syn::Node::If { span, .. }
                    | syn::Node::IfCase { span, .. }
                    | syn::Node::For { span, .. }
                    | syn::Node::Match { span, .. } => *span,
                    syn::Node::Element(e) => e.span,
                };
                let message = format!(
                    "control-flow blocks cannot appear inside `{} \"{target_path}\"`",
                    words::OVERRIDE
                );
                self.refuse(file, at, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
                continue;
            };
            let tag = child_el.tag.text.as_str();
            if !matches!(tag, words::TEXT | words::IMAGE | words::SYMBOL) {
                let message = format!(
                    "`{tag}` cannot appear inside `{} \"{target_path}\"`: only static `{}`, `{}`, or `{}` content overrides are allowed",
                    words::OVERRIDE,
                    words::TEXT,
                    words::IMAGE,
                    words::SYMBOL
                );
                self.refuse(file, child_el.tag.span, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
                continue;
            }
            if content.is_some() {
                let message = format!(
                    "`{} \"{target_path}\"` already overrides this element's content",
                    words::OVERRIDE
                );
                self.refuse(file, child_el.span, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
                continue;
            }
            if child_el.arguments.is_some()
                || !child_el.attributes.is_empty()
                || !child_el.parts.is_empty()
                || !child_el.children.is_empty()
            {
                let message = format!(
                    "a `{tag}` content override inside `{} \"{target_path}\"` takes only a quoted literal with no attributes or children",
                    words::OVERRIDE
                );
                self.refuse(file, child_el.span, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
                continue;
            }
            let Some(written) = &child_el.content else {
                let message = format!(
                    "`{tag}` inside `{} \"{target_path}\"` needs a quoted literal",
                    words::OVERRIDE
                );
                self.refuse(file, child_el.span, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
                continue;
            };
            let syn::ExprKind::Text(lit) = &written.kind else {
                let message = format!(
                    "`{tag}` inside `{} \"{target_path}\"` takes a static quoted literal, not a dynamic expression: pass a prop on `{used_name}` instead",
                    words::OVERRIDE
                );
                self.refuse(file, child_el.span, ids::OVERRIDE_DYNAMIC_CONTENT, message, ids::OVERRIDE_DYNAMIC_CONTENT.remedy());
                continue;
            };
            match tag {
                words::TEXT => {
                    self.meter.charge(lit.len());
                    content = Some(OverrideContent::Text { span: child_el.span, text: lit.clone() });
                }
                words::IMAGE => {
                    if let Some((path, width, height)) = self.picture(parent, file, written, false) {
                        content = Some(OverrideContent::Image {
                            span: child_el.span,
                            picture: Picture { path, width, height, fit: ImageFit::Cover },
                        });
                    }
                }
                words::SYMBOL => {
                    if let Some(drawn) = self.symbol_drawing(file, written) {
                        content = Some(OverrideContent::Symbol {
                            span: child_el.span,
                            symbol: Symbol {
                                set: drawn.set,
                                name: drawn.name,
                                view: drawn.view,
                                size: (24.0, 24.0),
                                least: (Some(24.0), Some(24.0)),
                                written: (false, false),
                                shapes: drawn.shapes,
                            },
                        });
                    }
                }
                _ => {}
            }
        }

        Some(UseOverride {
            span: override_el.span,
            target: syn::Text { text: target_path.to_owned(), span: target_span },
            inline_root: false,
            attributes: self.apart(attributes),
            press,
            content,
            symbol_box: None,
        })
    }

    /// Post-headings pass: validates every `UseDecl::overrides` against the
    /// resolved target `ElementDecl` (target existence, ambiguity, transferable,
    /// alias collisions, property validity, nested controls, animated writers,
    /// dynamic content, pins, font face, paragraph runs, and symbol geometry).
    pub(super) fn check_use_overrides(&mut self) {
        let comp_count = self.components.len();
        for owner in self.meter.each(0..comp_count) {
            let Some(file) = self.components.get(owner).map(|c| c.file) else { continue };
            let mut view = match self.components.get_mut(owner) {
                Some(info) => core::mem::take(&mut info.view),
                None => continue,
            };
            self.check_overrides_in_nodes(owner, file, false, &mut view);
            if let Some(info) = self.components.get_mut(owner) {
                info.view = view;
            }
        }
    }

    fn check_overrides_in_nodes(&mut self, owner: usize, file: usize, parent_is_stack: bool, nodes: &mut [ViewNode]) {
        for node in self.meter.each(nodes.iter_mut()) {
            match node {
                ViewNode::Element(el) => {
                    let is_stack = el.tag.text == words::STACK;
                    self.check_overrides_in_nodes(owner, file, is_stack, &mut el.children);
                }
                ViewNode::Use(used) => {
                    if !used.overrides.is_empty() {
                        self.validate_use_overrides(owner, file, parent_is_stack, used);
                    }
                    self.check_overrides_in_nodes(owner, file, false, &mut used.children);
                    for sf in self.meter.each(used.named_slots.iter_mut()) {
                        self.check_overrides_in_nodes(owner, file, false, &mut sf.nodes);
                    }
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.check_overrides_in_nodes(owner, file, false, &mut row.body);
                    } else {
                        if !row.row.overrides.is_empty() {
                            self.validate_use_overrides(owner, file, false, &mut row.row);
                        }
                        self.check_overrides_in_nodes(owner, file, false, &mut row.row.children);
                        for sf in self.meter.each(row.row.named_slots.iter_mut()) {
                            self.check_overrides_in_nodes(owner, file, false, &mut sf.nodes);
                        }
                    }
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.check_overrides_in_nodes(owner, file, parent_is_stack, core::slice::from_mut(then.as_mut()));
                    if let Some(other) = otherwise {
                        self.check_overrides_in_nodes(owner, file, parent_is_stack, core::slice::from_mut(other.as_mut()));
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases.iter_mut()) {
                        self.check_overrides_in_nodes(owner, file, parent_is_stack, core::slice::from_mut(case.shows.as_mut()));
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    self.check_overrides_in_nodes(owner, file, parent_is_stack, fallback);
                }
            }
        }
    }

    fn validate_use_overrides(&mut self, owner: usize, file: usize, use_parent_is_stack: bool, used: &mut UseDecl) {
        let target_comp = used.component.0;
        let used_name = used.name.text.clone();
        if self.incomplete_component(target_comp) {
            return;
        }
        // `transferable` components preserve one live instance across pages and
        // cannot specialize per call site for instance overrides.
        if self.components.get(target_comp).is_some_and(|info| info.syntax.transferable.is_some()) {
            for ov in self.meter.each(&used.overrides) {
                let message = format!(
                    "`{used_name}` is `{}`, so it cannot take instance overrides",
                    words::TRANSFERABLE
                );
                self.refuse(file, ov.target.span, ids::TRANSFERABLE_SLOT, message, ids::TRANSFERABLE_SLOT.remedy());
            }
            return;
        }
        let mut seen_resolved: HashMap<InstanceKey, Span> = HashMap::new();
        let mut typo_targets: Vec<TypoTarget> = Vec::new();
        let slot_fills = SlotFills {
            owner_comp: owner,
            file,
            default: &used.children,
            named: &used.named_slots,
            caller_visited_len: 1,
            parent: None,
        };
        for (ov_idx, ov) in self.meter.each(used.overrides.iter_mut().enumerate()) {
            self.validate_one_override(
                owner,
                file,
                &used_name,
                target_comp,
                use_parent_is_stack,
                &slot_fills,
                &mut seen_resolved,
                &mut typo_targets,
                ov_idx,
                ov,
            );
        }
        if !typo_targets.is_empty() {
            self.validate_combined_typography(used, &typo_targets);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn validate_one_override(
        &mut self,
        owner: usize,
        file: usize,
        used_name: &str,
        target_comp: usize,
        use_parent_is_stack: bool,
        slot_fills: &SlotFills<'_>,
        seen_resolved: &mut HashMap<InstanceKey, Span>,
        typo_targets: &mut Vec<TypoTarget>,
        ov_idx: usize,
        ov: &mut UseOverride,
    ) {
        let path = ov.target.text.clone();
        let path_span = ov.target.span;
        let Some(resolved) = self.resolve_override_target(
            file,
            used_name,
            target_comp,
            use_parent_is_stack,
            &path,
            path_span,
            ov.inline_root,
        ) else {
            return;
        };

        // Borrow the resolved target without cloning its subtree; extract only
        // compact validation metadata.
        let Some(target_el) = self.borrow_element(resolved.comp, &resolved.steps) else {
            return;
        };
        let target_span = target_el.span;
        let hop_keys: Vec<(usize, Span)> = self
            .meter
            .each(&resolved.hops)
            .map(|h| (h.owner_comp, h.use_span))
            .collect();
        let instance_key: InstanceKey = (hop_keys.clone(), resolved.comp, target_span);
        if let Some(&first_at) = seen_resolved.get(&instance_key) {
            let message = format!(
                "`{path}` on this use of `{used_name}` targets the same element as an earlier override"
            );
            let also = vec![Seen {
                file,
                at: first_at,
                note: "the earlier override for this element is here".to_owned(),
            }];
            self.raise(Raised {
                also,
                ..Raised::new(file, path_span, ids::OVERRIDE_TWICE, message, ids::OVERRIDE_TWICE.remedy())
            });
            return;
        }
        seen_resolved.insert(instance_key, path_span);

        let target_tag = target_el.tag.text.clone();
        let target_run = target_el.run;
        let target_shows_text = target_el.shows_text() || target_el.paragraph();
        let target_paragraph = target_el.paragraph();
        let target_has_input = target_el.input.is_some();
        let target_el_has_press = target_el.press.is_some();
        let target_has_children = !target_el.children.is_empty();
        let target_static_text = match &target_el.content {
            None => true,
            Some(Content::Fixed(expr)) => matches!(expr.kind, ExprKind::Text(_)),
            Some(Content::Bound(_)) => false,
        };
        let target_dynamic_picture = target_el.picture_choices.is_some() || target_el.runtime_picture.is_some();
        let target_picture_fit = target_el.picture.as_ref().map(|p| p.fit);
        let target_symbol_view = target_el.symbol.as_ref().map(|s| s.view);
        let target_disabled = target_el.disabled.clone();
        let animated_props = self.animated_properties_of_element(target_el);
        let keyed_border_sides = self.keyed_border_sides_of_element(target_el);

        // Collect every prior wrapper override along `resolved.hops` (innermost
        // to outermost) that canonically resolves to this exact element instance.
        let (prior_has_press, prior_direct) =
            self.collect_prior_overrides(&resolved.hops, &hop_keys, resolved.comp, target_span);
        let target_has_press = target_el_has_press || prior_has_press;

        // Collect descendant nestable controls carrying the full wrapper slot stack
        // and excluding branches folded away by concrete `has_slot(...)` fills.
        let nested_controls: Vec<FoundControl> = if ov.press.is_some() {
            let mut found = Vec::new();
            let mut visited = vec![owner, target_comp];
            self.collect_controls_through_hops(
                &resolved.hops,
                slot_fills,
                resolved.comp,
                &resolved.steps,
                &mut visited,
                0,
                &mut found,
            );
            found
        } else {
            Vec::new()
        };

        // 1. Validate pin properties against the target element's effective parent (`stack`).
        if !resolved.parent_is_stack {
            for attr in self.meter.each(&ov.attributes) {
                if words::PINS.contains(&attr.name.text.as_str()) { // unmetered: four words
                    self.pin_outside_stack(file, &attr.name, "override target");
                }
            }
        }

        // 2. Validate run-only and complete text-only properties on the target tag.
        for attr in self.meter.each(&ov.attributes) {
            let prop = attr.name.text.as_str();
            if target_run && !words::RUN_TAKES.contains(&prop) { // unmetered: fixed word list
                let message = format!("`{prop}` cannot override a text run `{path}` inside `{used_name}`");
                self.refuse(file, attr.name.span, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
            } else if !target_shows_text
                && (matches!(prop, words::FONT | words::FONT_FAMILY | words::FONT_STYLE)
                    || crate::emit::look::property(prop).is_some_and(|meta| meta.text))
            {
                let message = format!(
                    "`{prop}` is a text look property, and `{path}` (`{target_tag}`) in `{used_name}` shows no text"
                );
                self.refuse(file, attr.name.span, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
            } else if prop == words::TEXT_DECORATION && target_has_input {
                let message = format!(
                    "`{prop}` draws nothing on an `{}` (`{path}` in `{used_name}`)",
                    words::INPUT
                );
                self.refuse(file, attr.name.span, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
            }
        }

        // 3. Validate `press=` override against target tag, existing effective `press=`,
        //    and descendant nestable controls (`input.in_button`).
        if let Some(press) = &ov.press {
            let at = press_span(press);
            let non_pressable = target_run
                || matches!(
                    target_tag.as_str(),
                    words::INPUT | words::TOGGLE | words::SLIDER | words::SELECT | words::OPTION | words::PROGRESS
                );
            if non_pressable {
                let message = format!(
                    "`{}=` cannot override `{path}` (`{target_tag}`) inside `{used_name}`",
                    words::PRESS
                );
                self.refuse(file, at, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
            } else if target_has_press {
                let message = format!(
                    "`{path}` in `{used_name}` already binds `{}=`, so this use cannot override `{}=` directly",
                    words::PRESS,
                    words::PRESS
                );
                self.refuse(file, at, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
            } else {
                for control in self.meter.each(nested_controls) {
                    let article = if matches!(control.tag.as_str(), "input" | "option") { "an" } else { "a" };
                    let message = format!(
                        "`{path}` in `{used_name}` holds {article} `{}`, so adding `{}=` puts a control inside a press",
                        control.tag,
                        words::PRESS
                    );
                    let mut raised = Raised::new(file, at, ids::INPUT_IN_BUTTON, message, ids::INPUT_IN_BUTTON.remedy());
                    raised.also.push(Seen {
                        file: control.file,
                        at: control.at,
                        note: format!("the `{}` is here", control.tag),
                    });
                    self.raise(raised);
                }
            }
        }

        // 4. Validate static content override (`text`, `image`, `symbol`).
        if let Some(content) = &mut ov.content {
            match content {
                OverrideContent::Text { span, .. } => {
                    if target_tag != words::TEXT {
                        let message = format!(
                            "`{}` content override requires a `{}` element, and `{path}` in `{used_name}` is a `{target_tag}`",
                            words::TEXT,
                            words::TEXT
                        );
                        self.refuse(file, *span, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
                    } else if target_has_children {
                        let message = format!(
                            "`{path}` in `{used_name}` is a rich text paragraph with runs and cannot take a `{}` content override",
                            words::TEXT
                        );
                        self.refuse(file, *span, ids::OVERRIDE_DYNAMIC_CONTENT, message, ids::OVERRIDE_DYNAMIC_CONTENT.remedy());
                    } else if !target_static_text {
                        let message = format!(
                            "`{path}` in `{used_name}` gets its text from a prop or expression: pass a prop on `{used_name}` instead of overriding its `{}`",
                            words::TEXT
                        );
                        self.refuse(file, *span, ids::OVERRIDE_DYNAMIC_CONTENT, message, ids::OVERRIDE_DYNAMIC_CONTENT.remedy());
                    }
                }
                OverrideContent::Image { span, picture } => {
                    if target_tag != words::IMAGE {
                        let message = format!(
                            "`{}` content override requires an `{}` element, and `{path}` in `{used_name}` is a `{target_tag}`",
                            words::IMAGE,
                            words::IMAGE
                        );
                        self.refuse(file, *span, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
                    } else if target_dynamic_picture {
                        let message = format!(
                            "`{path}` in `{used_name}` chooses its image dynamically: pass a prop on `{used_name}` instead of overriding `{}`",
                            words::IMAGE
                        );
                        self.refuse(file, *span, ids::OVERRIDE_DYNAMIC_CONTENT, message, ids::OVERRIDE_DYNAMIC_CONTENT.remedy());
                    } else if let Some(fit) = target_picture_fit {
                        picture.fit = fit;
                    }
                }
                OverrideContent::Symbol { span, .. } => {
                    if target_tag != words::SYMBOL {
                        let message = format!(
                            "`{}` content override requires a `{}` element, and `{path}` in `{used_name}` is a `{target_tag}`",
                            words::SYMBOL,
                            words::SYMBOL
                        );
                        self.refuse(file, *span, ids::OVERRIDE_PROPERTY_INVALID, message, ids::OVERRIDE_PROPERTY_INVALID.remedy());
                    }
                }
            }
        }

        // 5. Expand `font` shorthand and validate `font-family` (`font.runs`);
        //    combined font-face asset limits run in `validate_combined_typography`
        //    after all sibling overrides on this use are resolved.
        if target_shows_text {
            self.expand_font_shorthand(&mut ov.attributes);
            if let Some(fam) = self.meter.each(&ov.attributes).find(|a| a.name.text == words::FONT_FAMILY)
                && self.written_family(&fam.value).is_none()
            {
                let message = format!("`{}` here is not a font's name written out", words::FONT_FAMILY);
                let fix = if target_run {
                    Remedy::here(
                        Written::FontRunsRun,
                        "Write the paragraph once under each side of an `if`, with that run's own `font-family` on each side.",
                    )
                } else {
                    ids::FONT_RUNS.remedy()
                };
                self.refuse(file, fam.name.span, ids::FONT_RUNS, message, fix);
            }
            let touches_typo = self.meter.each(&ov.attributes).any(|a| {
                matches!(
                    a.name.text.as_str(),
                    words::FONT_FAMILY | words::FONT_STYLE | words::FONT_WEIGHT
                )
            });
            if touches_typo {
                let mut prior_para = Vec::new();
                if target_run && !resolved.hops.is_empty() {
                    for len in self.meter.each((1..resolved.steps.len()).rev()) {
                        if let Some(anc) = self.borrow_element(resolved.comp, &resolved.steps[..len])
                            && anc.paragraph()
                        {
                            let (_, pp) =
                                self.collect_prior_overrides(&resolved.hops, &hop_keys, resolved.comp, anc.span);
                            prior_para = pp;
                            break;
                        }
                    }
                }
                typo_targets.push(TypoTarget {
                    file,
                    hops: resolved.hops.clone(),
                    hop_keys: hop_keys.clone(),
                    comp: resolved.comp,
                    steps: resolved.steps.clone(),
                    target_span,
                    target_run,
                    target_paragraph,
                    prior_direct: prior_direct.clone(),
                    prior_para,
                    ov_idx,
                });
            }
        }

        // 6. Recalculate symbol geometry against the full effective override chain
        //    (target + pre-fold raw border widths + prior wrapper overrides + current
        //    override, folded through `resolve_borders_and_shorthands`).
        let needs_symbol_sizing = target_tag == words::SYMBOL
            && (matches!(ov.content, Some(OverrideContent::Symbol { .. }))
                || self.meter.each(&ov.attributes).any(|a| is_symbol_sizing_prop(&a.name.text)));
        if needs_symbol_sizing {
            let mut effective_view = target_symbol_view;
            let mut merged: Vec<AttributeDecl> = self
                .borrow_element(resolved.comp, &resolved.steps)
                .map(|el| {
                    let mut base = el.attributes.clone();
                    expand_collapsed_shorthands(self.meter, &mut base);
                    for raw in self.meter.each(&el.raw_border_widths) {
                        self.meter.charge(base.len());
                        base.retain(|existing| existing.name.text != raw.name.text); // unmetered: charged above
                        base.push(raw.clone());
                    }
                    base
                })
                .unwrap_or_default();
            for &(h_comp, ref h_steps, ov_idx) in self.meter.each(&prior_direct) {
                let Some(prior_ov) = self.borrow_use(h_comp, h_steps).and_then(|u| u.overrides.get(ov_idx)) else {
                    continue;
                };
                if let Some(OverrideContent::Symbol { symbol, .. }) = &prior_ov.content {
                    effective_view = Some(symbol.view);
                }
                for attr in self.meter.each(&prior_ov.attributes) {
                    self.meter.charge(merged.len());
                    merged.retain(|existing| existing.name.text != attr.name.text); // unmetered: charged above
                    merged.push(attr.clone());
                }
            }
            if let Some(OverrideContent::Symbol { symbol, .. }) = &ov.content {
                effective_view = Some(symbol.view);
            }
            for attr in self.meter.each(&ov.attributes) {
                self.meter.charge(merged.len());
                merged.retain(|existing| existing.name.text != attr.name.text); // unmetered: charged above
                merged.push(attr.clone());
            }
            resolve_borders_and_shorthands(self.meter, target_disabled.as_ref(), &mut merged);
            if let Some(view) = effective_view
                && let Some(fitted) = self.symbol_sized_override(file, view, &merged)
            {
                ov.symbol_box = Some((fitted.size, fitted.least, fitted.written));
                if let Some(OverrideContent::Symbol { symbol, .. }) = &mut ov.content {
                    symbol.size = fitted.size;
                    symbol.least = fitted.least;
                    symbol.written = fitted.written;
                }
            }
        }

        // 7. Refuse overriding any property driven by `keyframes` or `animator` on
        //    the target element, and refuse setting a `border-*-style` to `"none"`
        //    on a side whose border width is keyed by an animation.
        if !animated_props.is_empty() {
            for attr in self.meter.each(&ov.attributes) {
                if self
                    .meter
                    .each(&animated_props)
                    .any(|anim_prop| motion_props_overlap(&attr.name.text, anim_prop.as_str()))
                {
                    let message = format!(
                        "`{}` on `{path}` in `{used_name}` is driven by an animation or `{}` and cannot be overridden per instance",
                        attr.name.text,
                        words::ANIMATOR
                    );
                    self.refuse(file, attr.span, ids::OVERRIDE_ANIMATED, message, ids::OVERRIDE_ANIMATED.remedy());
                }
            }
        }
        if !keyed_border_sides.is_empty() {
            for (side, block, keyed_prop) in self.meter.each(keyed_border_sides) {
                let Some(&style_side) = words::BORDER_STYLE_SIDES.get(side) else { continue };
                let Some(style_attr) = self.meter.each(&ov.attributes).find(|a| a.name.text == style_side) else {
                    continue;
                };
                if self.style_may_be_none(&style_attr.value) {
                    let message = format!(
                        "`{style_side}` cannot be `\"none\"` on `{path}` in `{used_name}` because `{block}` animates `{keyed_prop}`"
                    );
                    self.refuse(file, style_attr.name.span, ids::OVERRIDE_ANIMATED, message, ids::OVERRIDE_ANIMATED.remedy());
                }
            }
        }
    }

    fn extract_typo_vals(&self, attrs: &[AttributeDecl]) -> TypoOverrideVals {
        let fam_attr = self.meter.each(attrs).find(|a| a.name.text == words::FONT_FAMILY);
        let family = fam_attr.and_then(|fam| self.written_family(&fam.value));
        let family_shown = fam_attr.map(|fam| (fam.value.clone(), fam.name.span));
        let style_attr = self.meter.each(attrs).find(|a| a.name.text == words::FONT_STYLE);
        let slants = style_attr.map(|s| self.slants(&s.value));
        let style_shown = style_attr.map(|s| s.value.clone());
        let weight_attr = self.meter.each(attrs).find(|a| a.name.text == words::FONT_WEIGHT);
        let weights = weight_attr.map(|w| {
            let mut ws = Vec::new();
            self.weights(&w.value, &mut ws).then_some(ws)
        });
        let weight_shown = weight_attr.map(|w| w.value.clone());
        TypoOverrideVals {
            family,
            family_shown,
            slants,
            style_shown,
            weights,
            weight_shown,
        }
    }

    fn merge_typo_vals(base: TypoOverrideVals, top: TypoOverrideVals) -> TypoOverrideVals {
        TypoOverrideVals {
            family: top.family.or(base.family),
            family_shown: top.family_shown.or(base.family_shown),
            slants: top.slants.or(base.slants),
            style_shown: top.style_shown.or(base.style_shown),
            weights: top.weights.or(base.weights),
            weight_shown: top.weight_shown.or(base.weight_shown),
        }
    }

    fn effective_typo_vals(
        &self,
        prior_direct: &[(usize, Vec<ViewStep>, usize)],
        ov_attrs: &[AttributeDecl],
    ) -> TypoOverrideVals {
        let mut acc = TypoOverrideVals::default();
        for &(h_comp, ref h_steps, ov_idx) in self.meter.each(prior_direct) {
            let Some(prior_ov) = self.borrow_use(h_comp, h_steps).and_then(|u| u.overrides.get(ov_idx)) else {
                continue;
            };
            acc = Self::merge_typo_vals(acc, self.extract_typo_vals(&prior_ov.attributes));
        }
        Self::merge_typo_vals(acc, self.extract_typo_vals(ov_attrs))
    }

    /// Validates font-face asset limits and partial run-family consistency
    /// using the exact combined typography of every paragraph override,
    /// direct run override, and prior wrapper override on `used`, matching
    /// the final typography `emit/slots.rs::select_face` uses.
    fn validate_combined_typography(&mut self, used: &UseDecl, typo_targets: &[TypoTarget]) {
        let mut para_overrides: HashMap<InstanceKey, TypoOverrideVals> = HashMap::new();
        let mut direct_run_keys: HashSet<InstanceKey> = HashSet::new();
        for t in self.meter.each(typo_targets) {
            let Some(ov) = used.overrides.get(t.ov_idx) else { continue };
            let key: InstanceKey = (t.hop_keys.clone(), t.comp, t.target_span);
            if t.target_paragraph {
                let vals = self.effective_typo_vals(&t.prior_direct, &ov.attributes);
                para_overrides.insert(key, vals);
            } else if t.target_run {
                direct_run_keys.insert(key);
            }
        }

        let mut checks: Vec<(Option<String>, (bool, bool), Option<Vec<f64>>)> = Vec::new();
        let mut mixed_families: Vec<(usize, Span)> = Vec::new();
        for t in self.meter.each(typo_targets) {
            let Some(ov) = used.overrides.get(t.ov_idx) else { continue };
            let eff_ov = self.effective_typo_vals(&t.prior_direct, &ov.attributes);
            let Some(target_el) = self.borrow_element(t.comp, &t.steps) else { continue };
            if t.target_paragraph {
                let mut runs = Vec::new();
                self.collect_run_font_meta(&target_el.children, &mut runs);
                for run in self.meter.each(runs) {
                    let run_key: InstanceKey = (t.hop_keys.clone(), t.comp, run.span);
                    if direct_run_keys.contains(&run_key) {
                        continue;
                    }
                    let run_prior_vals = if !t.hops.is_empty() {
                        let (_, rp) = self.collect_prior_overrides(&t.hops, &t.hop_keys, t.comp, run.span);
                        self.effective_typo_vals(&rp, &[])
                    } else {
                        TypoOverrideVals::default()
                    };
                    let fam = if let Some(rf) = run_prior_vals.family {
                        rf
                    } else if let (Some(own_raw), Some((p_shown, p_span))) = (&run.own_family_raw, &eff_ov.family_shown) {
                        let merged = fill_unset_shown(self.meter, own_raw, p_shown);
                        match self.written_family(&merged) {
                            Some(name) => name,
                            None => {
                                mixed_families.push((t.file, *p_span));
                                None
                            }
                        }
                    } else if run.owns_family {
                        run.family
                    } else {
                        eff_ov.family.clone().unwrap_or(run.family)
                    };
                    let sl = if let Some(rs) = run_prior_vals.slants {
                        rs
                    } else if let (Some(own_raw), Some(p_shown)) = (&run.own_style_raw, &eff_ov.style_shown) {
                        let merged = fill_unset_shown(self.meter, own_raw, p_shown);
                        self.slants(&merged)
                    } else if run.owns_style {
                        run.slants
                    } else {
                        eff_ov.slants.unwrap_or(run.slants)
                    };
                    let wt = if let Some(rw) = run_prior_vals.weights {
                        rw
                    } else if let (Some(own_raw), Some(p_shown)) = (&run.own_weight_raw, &eff_ov.weight_shown) {
                        let merged = fill_unset_shown(self.meter, own_raw, p_shown);
                        let mut ws = Vec::new();
                        self.weights(&merged, &mut ws).then_some(ws)
                    } else if run.owns_weight {
                        run.weights
                    } else {
                        eff_ov.weights.clone().unwrap_or(run.weights)
                    };
                    checks.push((fam, sl, wt));
                }
            } else if t.target_run {
                let mut para_vals = self.effective_typo_vals(&t.prior_para, &[]);
                for len in self.meter.each((1..t.steps.len()).rev()) {
                    if let Some(anc) = self.borrow_element(t.comp, &t.steps[..len])
                        && anc.paragraph()
                    {
                        let para_key: InstanceKey = (t.hop_keys.clone(), t.comp, anc.span);
                        if let Some(pv) = para_overrides.get(&para_key) {
                            para_vals = Self::merge_typo_vals(para_vals, pv.clone());
                        }
                        break;
                    }
                }
                let (base_fam, base_sl, base_wt) = self.element_font_meta(target_el);
                let own_raw_of = |name: &str| -> Option<Shown> {
                    self.meter
                        .each(&target_el.run_own_attributes)
                        .find(|a| a.name.text == name)
                        .map(|a| a.value.clone())
                };
                let owns_full = |name: &str, in_face_from: bool| -> bool {
                    let has = if in_face_from {
                        self.meter.each(&target_el.face_from).any(|a| a.name.text == name)
                    } else {
                        self.meter.each(&target_el.attributes).any(|a| a.name.text == name)
                    };
                    let partial = self.meter.each(&target_el.run_own_attributes).any(|a| a.name.text == name);
                    has && !partial && !self.meter.each(&target_el.run_inherited).any(|k| k == name)
                };
                let fam = if let Some(rf) = eff_ov.family {
                    rf
                } else if let (Some(own_raw), Some((p_shown, p_span))) = (own_raw_of(words::FONT_FAMILY), &para_vals.family_shown) {
                    let merged = fill_unset_shown(self.meter, &own_raw, p_shown);
                    match self.written_family(&merged) {
                        Some(name) => name,
                        None => {
                            mixed_families.push((t.file, *p_span));
                            None
                        }
                    }
                } else if owns_full(words::FONT_FAMILY, true) {
                    base_fam
                } else {
                    para_vals.family.unwrap_or(base_fam)
                };
                let sl = if let Some(rs) = eff_ov.slants {
                    rs
                } else if let (Some(own_raw), Some(p_shown)) = (own_raw_of(words::FONT_STYLE), &para_vals.style_shown) {
                    let merged = fill_unset_shown(self.meter, &own_raw, p_shown);
                    self.slants(&merged)
                } else if owns_full(words::FONT_STYLE, true) {
                    base_sl
                } else {
                    para_vals.slants.unwrap_or(base_sl)
                };
                let wt = if let Some(rw) = eff_ov.weights {
                    rw
                } else if let (Some(own_raw), Some(p_shown)) = (own_raw_of(words::FONT_WEIGHT), &para_vals.weight_shown) {
                    let merged = fill_unset_shown(self.meter, &own_raw, p_shown);
                    let mut ws = Vec::new();
                    self.weights(&merged, &mut ws).then_some(ws)
                } else if owns_full(words::FONT_WEIGHT, false) {
                    base_wt
                } else {
                    para_vals.weights.unwrap_or(base_wt)
                };
                checks.push((fam, sl, wt));
            } else {
                let (base_fam, base_sl, base_wt) = self.element_font_meta(target_el);
                let fam = eff_ov.family.unwrap_or(base_fam);
                let sl = eff_ov.slants.unwrap_or(base_sl);
                let wt = eff_ov.weights.unwrap_or(base_wt);
                checks.push((fam, sl, wt));
            }
        }
        let mut reported_mixed: HashSet<(usize, Span)> = HashSet::new();
        for (ref_file, span) in self.meter.each(mixed_families) {
            if reported_mixed.insert((ref_file, span)) {
                let message = format!(
                    "`{}` here mixes font families on a conditional text run",
                    words::FONT_FAMILY
                );
                let fix = Remedy::here(
                    Written::FontRunsRun,
                    "Write the paragraph once under each side of an `if`, with that run's own `font-family` on each side.",
                );
                self.refuse(ref_file, span, ids::FONT_RUNS, message, fix);
            }
        }
        for (fam, sl, wt) in self.meter.each(checks) {
            self.check_override_font_fits(fam.as_deref(), sl, wt.as_deref());
        }
    }

    fn element_font_meta(&self, el: &ElementDecl) -> (Option<String>, (bool, bool), Option<Vec<f64>>) {
        let disabled = el.disabled.as_ref();
        let family = self
            .meter
            .each(&el.face_from)
            .find(|a| a.name.text == words::FONT_FAMILY)
            .and_then(|fam| {
                let (value, part) = fam.held(disabled);
                let name = self.written_family(value)?;
                let fixed = match (&name, part) {
                    (Some(_), Some((_, p))) => self.written_family(p) == Some(name.clone()),
                    (_, None) => true,
                    (None, Some(_)) => false,
                };
                fixed.then_some(name).flatten()
            });
        let slants = match self.meter.each(&el.face_from).find(|a| a.name.text == words::FONT_STYLE).map(|s| s.held(disabled)) {
            None => (true, false),
            Some((value, part)) => {
                let (u, i) = self.slants(value);
                let (pu, pi) = part.map_or((false, false), |(_, p)| self.slants(p));
                (u || pu, i || pi)
            }
        };
        let weights = match self.meter.each(&el.attributes).find(|a| a.name.text == words::FONT_WEIGHT).map(|w| w.held(disabled)) {
            None => Some(vec![primer_plan::property::words::NORMAL_WEIGHT]),
            Some((value, part)) => {
                let mut ws = Vec::new();
                let known = self.weights(value, &mut ws) && part.is_none_or(|(_, p)| self.weights(p, &mut ws));
                known.then_some(ws)
            }
        };
        (family, slants, weights)
    }

    fn collect_run_font_meta(&self, nodes: &[ViewNode], out: &mut Vec<FontRunMeta>) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(run_el) if run_el.run => {
                    let (family, slants, weights) = self.element_font_meta(run_el);
                    let owns = |name: &str, in_face_from: bool| -> bool {
                        let has = if in_face_from {
                            self.meter.each(&run_el.face_from).any(|a| a.name.text == name)
                        } else {
                            self.meter.each(&run_el.attributes).any(|a| a.name.text == name)
                        };
                        let partial = self.meter.each(&run_el.run_own_attributes).any(|a| a.name.text == name);
                        has && !partial && !self.meter.each(&run_el.run_inherited).any(|k| k == name)
                    };
                    let own_raw = |name: &str| -> Option<Shown> {
                        self.meter
                            .each(&run_el.run_own_attributes)
                            .find(|a| a.name.text == name)
                            .map(|a| a.value.clone())
                    };
                    out.push(FontRunMeta {
                        span: run_el.span,
                        owns_family: owns(words::FONT_FAMILY, true),
                        owns_style: owns(words::FONT_STYLE, true),
                        owns_weight: owns(words::FONT_WEIGHT, false),
                        own_family_raw: own_raw(words::FONT_FAMILY),
                        own_style_raw: own_raw(words::FONT_STYLE),
                        own_weight_raw: own_raw(words::FONT_WEIGHT),
                        family,
                        slants,
                        weights,
                    });
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.collect_run_font_meta(core::slice::from_ref(then.as_ref()), out);
                    if let Some(other) = otherwise {
                        self.collect_run_font_meta(core::slice::from_ref(other.as_ref()), out);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.collect_run_font_meta(core::slice::from_ref(case.shows.as_ref()), out);
                    }
                }
                _ => {}
            }
        }
    }

    /// Collects every prior wrapper override along `hops` (innermost
    /// to outermost) whose canonical resolved target equals `(suffix_hops,
    /// target_comp, target_span)`.
    fn collect_prior_overrides(
        &self,
        hops: &[UseHop],
        target_hop_keys: &[(usize, Span)],
        target_comp: usize,
        target_span: Span,
    ) -> (bool, Vec<(usize, Vec<ViewStep>, usize)>) {
        let mut prior_has_press = false;
        let mut prior_direct: Vec<(usize, Vec<ViewStep>, usize)> = Vec::new();
        for hop_idx in self.meter.each((0..hops.len()).rev()) {
            let Some(hop) = hops.get(hop_idx) else { continue };
            let Some(hop_use) = self.borrow_use(hop.owner_comp, &hop.use_steps) else { continue };
            let suffix_hops = &target_hop_keys[hop_idx + 1..];
            for (ov_idx, inner_ov) in self.meter.each(hop_use.overrides.iter().enumerate()) {
                let Some(inner_rt) = self.resolve_override_target_silent(hop.target_comp, &inner_ov.target.text) else {
                    continue;
                };
                if inner_rt.comp != target_comp || inner_rt.hops.len() != suffix_hops.len() {
                    continue;
                }
                let Some(inner_el) = self.borrow_element(inner_rt.comp, &inner_rt.steps) else {
                    continue;
                };
                if inner_el.span != target_span {
                    continue;
                }
                let same_hops = self
                    .meter
                    .each(inner_rt.hops.iter().zip(suffix_hops.iter()))
                    .all(|(h, &(c, s))| h.owner_comp == c && h.use_span == s);
                if same_hops {
                    if inner_ov.press.is_some() {
                        prior_has_press = true;
                    }
                    self.meter.charge(hop.use_steps.len());
                    prior_direct.push((hop.owner_comp, hop.use_steps.clone(), ov_idx));
                }
            }
        }
        (prior_has_press, prior_direct)
    }

    /// Builds the full nested `SlotFills` chain through every traversed wrapper
    /// `Use` hop before collecting descendant controls under the target element.
    #[allow(clippy::too_many_arguments)]
    fn collect_controls_through_hops(
        &self,
        hops: &[UseHop],
        current_slots: &SlotFills<'_>,
        target_comp: usize,
        target_steps: &[ViewStep],
        visited: &mut Vec<usize>,
        depth: usize,
        out: &mut Vec<FoundControl>,
    ) {
        if let Some((first, rest)) = hops.split_first() {
            let max_depth = primer_plan::PlanLimits::for_budget(self.budget).max_view_depth as usize;
            self.meter.charge(visited.len().saturating_add(1));
            if depth >= max_depth || visited.len() >= max_depth || visited.contains(&first.target_comp) { // unmetered: charged above
                return;
            }
            let Some(hop_use) = self.borrow_use(first.owner_comp, &first.use_steps) else {
                return;
            };
            let hop_file = self.components.get(first.owner_comp).map_or(current_slots.file, |c| c.file);
            let next_slots = SlotFills {
                owner_comp: first.owner_comp,
                file: hop_file,
                default: &hop_use.children,
                named: &hop_use.named_slots,
                caller_visited_len: visited.len(),
                parent: Some(current_slots),
            };
            visited.push(first.target_comp);
            self.collect_controls_through_hops(rest, &next_slots, target_comp, target_steps, visited, depth.saturating_add(1), out);
            visited.pop();
            return;
        }
        let Some(target_el) = self.borrow_element(target_comp, target_steps) else {
            return;
        };
        let target_file = self.components.get(target_comp).map_or(current_slots.file, |c| c.file);
        for child in self.meter.each(&target_el.children) {
            self.controls_under_target(target_file, child, Some(current_slots), visited, depth, out);
        }
    }

    fn component_declares_slot(&self, comp: usize, slot: &Option<String>) -> bool {
        let Some(info) = self.components.get(comp) else { return false };
        match slot {
            None => info.slot.is_some() || self.meter.each(&info.slots).any(|s| s.name.is_none()),
            Some(name) => self.meter.each(&info.slots).any(|s| s.name.as_deref() == Some(name.as_str())),
        }
    }

    fn override_slot_is_filled(&self, slot: &Option<String>, sf: &SlotFills<'_>, depth: usize) -> Option<bool> {
        if depth > 16 || self.meter.out() {
            return None;
        }
        let fill_nodes: Option<&[ViewNode]> = match slot {
            None => (!sf.default.is_empty()).then_some(sf.default),
            Some(name) => self
                .meter
                .each(sf.named)
                .find(|n| n.name.text == *name && !n.nodes.is_empty())
                .map(|n| n.nodes.as_slice()),
        };
        let Some(nodes) = fill_nodes else {
            return Some(false);
        };
        self.override_nodes_survive_opt(nodes, sf.parent, sf.owner_comp, depth.saturating_add(1))
    }

    fn override_nodes_survive_opt(
        &self,
        nodes: &[ViewNode],
        parent_slots: Option<&SlotFills<'_>>,
        owner_comp: usize,
        depth: usize,
    ) -> Option<bool> {
        if depth > 16 || self.meter.out() {
            return None;
        }
        let mut saw_unknown = false;
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Children { slot, fallback, .. } => {
                    let key = slot.as_ref().map(|n| n.text.clone());
                    if let Some(parent) = parent_slots {
                        match self.override_slot_is_filled(&key, parent, depth.saturating_add(1)) {
                            Some(true) => return Some(true),
                            None => saw_unknown = true,
                            Some(false) => {}
                        }
                    } else if self.component_declares_slot(owner_comp, &key) {
                        saw_unknown = true;
                    }
                    match self.override_nodes_survive_opt(fallback, parent_slots, owner_comp, depth.saturating_add(1)) {
                        Some(true) => return Some(true),
                        None => saw_unknown = true,
                        Some(false) => {}
                    }
                }
                ViewNode::If { condition, then, otherwise, .. } => {
                    let lookup = |s: &Option<String>| match parent_slots {
                        Some(sf) => self.override_slot_is_filled(s, sf, depth.saturating_add(1)),
                        None => if self.component_declares_slot(owner_comp, s) { None } else { Some(false) },
                    };
                    let branch = eval_slot_bool(condition, &lookup, Some(self.meter), depth.saturating_add(1));
                    let res = match branch {
                        Some(true) => self.override_nodes_survive_opt(
                            core::slice::from_ref(then.as_ref()),
                            parent_slots,
                            owner_comp,
                            depth.saturating_add(1),
                        ),
                        Some(false) => match otherwise {
                            Some(o) => self.override_nodes_survive_opt(
                                core::slice::from_ref(o.as_ref()),
                                parent_slots,
                                owner_comp,
                                depth.saturating_add(1),
                            ),
                            None => Some(false),
                        },
                        None => {
                            let a = self.override_nodes_survive_opt(
                                core::slice::from_ref(then.as_ref()),
                                parent_slots,
                                owner_comp,
                                depth.saturating_add(1),
                            );
                            let b = match otherwise {
                                Some(o) => self.override_nodes_survive_opt(
                                    core::slice::from_ref(o.as_ref()),
                                    parent_slots,
                                    owner_comp,
                                    depth.saturating_add(1),
                                ),
                                None => Some(false),
                            };
                            if expr_mentions_has_slot(self.meter, condition) {
                                match (a, b) {
                                    (Some(true), Some(true)) => Some(true),
                                    (Some(false), Some(false)) => Some(false),
                                    _ => None,
                                }
                            } else {
                                match (a, b) {
                                    (Some(true), _) | (_, Some(true)) => Some(true),
                                    (None, _) | (_, None) => None,
                                    _ => Some(false),
                                }
                            }
                        }
                    };
                    match res {
                        Some(true) => return Some(true),
                        None => saw_unknown = true,
                        Some(false) => {}
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let lookup = |s: &Option<String>| match parent_slots {
                        Some(sf) => self.override_slot_is_filled(s, sf, depth.saturating_add(1)),
                        None => if self.component_declares_slot(owner_comp, s) { None } else { Some(false) },
                    };
                    let reachable = reachable_slot_arms(arm, cases.len(), &lookup, Some(self.meter), depth.saturating_add(1));
                    let slot_guarded = expr_mentions_has_slot(self.meter, arm);
                    let mut all_true = !cases.is_empty();
                    let mut any_true = false;
                    let mut any_non_false = false;
                    let mut checked_any = false;
                    for (i, case) in self.meter.each(cases.iter().enumerate()) {
                        if !reachable.contains(i) {
                            continue;
                        }
                        checked_any = true;
                        match self.override_nodes_survive_opt(
                            core::slice::from_ref(case.shows.as_ref()),
                            parent_slots,
                            owner_comp,
                            depth.saturating_add(1),
                        ) {
                            Some(true) => {
                                any_true = true;
                                any_non_false = true;
                            }
                            None => {
                                all_true = false;
                                any_non_false = true;
                            }
                            Some(false) => all_true = false,
                        }
                    }
                    if !slot_guarded {
                        if any_true {
                            return Some(true);
                        }
                        if any_non_false {
                            saw_unknown = true;
                        }
                    } else if checked_any && all_true && reachable.unconditional_single().is_some() {
                        return Some(true);
                    } else if any_non_false {
                        saw_unknown = true;
                    }
                }
                ViewNode::Element(_) | ViewNode::Use(_) | ViewNode::For(_) => return Some(true),
            }
        }
        if saw_unknown { None } else { Some(false) }
    }

    #[allow(clippy::too_many_arguments)]
    fn controls_under_target(
        &self,
        file: usize,
        node: &ViewNode,
        slots: Option<&SlotFills<'_>>,
        visited: &mut Vec<usize>,
        depth: usize,
        out: &mut Vec<FoundControl>,
    ) {
        if !self.meter.charge(1) {
            return;
        }
        let max_depth = primer_plan::PlanLimits::for_budget(self.budget).max_view_depth as usize;
        if depth >= max_depth {
            return;
        }
        match node {
            ViewNode::Element(el) if el.is_nested_control() => {
                out.push(FoundControl { file, at: el.tag.span, tag: el.tag.text.clone() });
            }
            ViewNode::Element(el) if el.read_as_button() || el.press.is_some() => {}
            ViewNode::Element(el) => {
                for child in self.meter.each(&el.children) {
                    self.controls_under_target(file, child, slots, visited, depth, out);
                }
            }
            ViewNode::If { condition, then, otherwise, .. } => {
                let branch = slots.and_then(|sf| {
                    let lookup = |s: &Option<String>| self.override_slot_is_filled(s, sf, 0);
                    eval_slot_bool(condition, &lookup, Some(self.meter), 0)
                });
                match branch {
                    Some(true) => self.controls_under_target(file, then, slots, visited, depth, out),
                    Some(false) => {
                        if let Some(other) = otherwise {
                            self.controls_under_target(file, other, slots, visited, depth, out);
                        }
                    }
                    None => {
                        self.controls_under_target(file, then, slots, visited, depth, out);
                        if let Some(other) = otherwise {
                            self.controls_under_target(file, other, slots, visited, depth, out);
                        }
                    }
                }
            }
            ViewNode::Match { arm, cases, .. } => {
                let reachable = slots.map(|sf| {
                    let lookup = |s: &Option<String>| self.override_slot_is_filled(s, sf, 0);
                    reachable_slot_arms(arm, cases.len(), &lookup, Some(self.meter), 0)
                });
                for (i, case) in self.meter.each(cases.iter().enumerate()) {
                    if let Some(ref r) = reachable
                        && !r.contains(i)
                    {
                        continue;
                    }
                    self.controls_under_target(file, &case.shows, slots, visited, depth, out);
                }
            }
            ViewNode::For(row) if row.inline => {
                for child in self.meter.each(&row.body) {
                    self.controls_under_target(file, child, slots, visited, depth, out);
                }
            }
            ViewNode::Use(one) | ViewNode::For(crate::checked::ForDecl { row: one, .. }) => {
                let comp = one.component.0;
                self.meter.charge(visited.len());
                if visited.len() >= max_depth || visited.contains(&comp) { // unmetered: charged above
                    return;
                }
                let owner_comp = visited.last().copied().unwrap_or(0);
                let inner_slots = SlotFills {
                    owner_comp,
                    file,
                    default: &one.children,
                    named: &one.named_slots,
                    caller_visited_len: visited.len(),
                    parent: slots,
                };
                if let Some(info) = self.components.get(comp) {
                    visited.push(comp);
                    for child in self.meter.each(&info.view) {
                        self.controls_under_target(info.file, child, Some(&inner_slots), visited, depth.saturating_add(1), out);
                    }
                    visited.pop();
                }
            }
            ViewNode::Children { slot, fallback, .. } => {
                if let Some(sf) = slots {
                    let fill_nodes: Option<&[ViewNode]> = match slot {
                        None => (!sf.default.is_empty()).then_some(sf.default),
                        Some(name) => self
                            .meter
                            .each(sf.named)
                            .find(|n| n.name.text == name.text && !n.nodes.is_empty())
                            .map(|n| n.nodes.as_slice()),
                    };
                    if let Some(nodes) = fill_nodes {
                        let survives = self.override_nodes_survive_opt(nodes, sf.parent, sf.owner_comp, 0);
                        if survives != Some(false) {
                            let restore_len = sf.caller_visited_len.min(visited.len());
                            let saved = visited.split_off(restore_len);
                            for child in self.meter.each(nodes) {
                                self.controls_under_target(sf.file, child, sf.parent, visited, depth.saturating_add(1), out);
                            }
                            visited.extend(saved);
                            if survives == Some(true) {
                                return;
                            }
                        }
                    }
                }
                for child in self.meter.each(fallback) {
                    self.controls_under_target(file, child, slots, visited, depth, out);
                }
            }
        }
    }

    fn keyed_border_sides_of_element(&self, el: &ElementDecl) -> Vec<(usize, String, String)> {
        let mut out = Vec::new();
        for anim in self.meter.each(
            [el.animation.as_ref(), el.enter_animation.as_ref(), el.exit_animation.as_ref()]
                .into_iter() // unmetered: fixed array of 3
                .flatten()
                .chain(el.joins.iter())
                .chain(el.exit_joins.iter()),
        ) {
            let block = self.block_name(anim);
            for property in self.meter.each(self.keyed_by(anim)) {
                let sides: &[usize] = if property == "border-width" {
                    &[0, 1, 2, 3]
                } else if let Some(side) = words::BORDER_WIDTH_SIDES.iter().position(|&s| s == property.as_str()) { // unmetered: four sides
                    match side {
                        0 => &[0],
                        1 => &[1],
                        2 => &[2],
                        _ => &[3],
                    }
                } else {
                    continue;
                };
                for &side in sides { // unmetered: at most four sides
                    out.push((side, block.clone(), property.clone()));
                }
            }
        }
        out
    }

    fn animated_properties_of_element(&self, el: &ElementDecl) -> Vec<String> {
        let mut props: Vec<String> = Vec::new();
        for anim in self.meter.each(
            [el.animation.as_ref(), el.enter_animation.as_ref(), el.exit_animation.as_ref()]
                .into_iter() // unmetered: fixed array of 3
                .flatten()
                .chain(el.joins.iter())
                .chain(el.exit_joins.iter()),
        ) {
            props.extend(self.meter.each(self.keyed_properties(anim)));
        }
        for gjoin in self.meter.each(&el.graphics_keys) {
            for frame in self.meter.each(&gjoin.box_frames) {
                for key in self.meter.each(&frame.keys) {
                    props.push(key.property.clone());
                }
            }
        }
        props
    }

    fn borrow_node(&self, comp: usize, steps: &[ViewStep]) -> Option<&ViewNode> {
        let mut cur_nodes = self.components.get(comp)?.view.as_slice();
        let mut cur_node: Option<&ViewNode> = None;
        for &step in self.meter.each(steps) {
            match step {
                ViewStep::Index(i) => {
                    let node = cur_nodes.get(i)?;
                    cur_node = Some(node);
                    if let ViewNode::Element(el) = node {
                        cur_nodes = &el.children;
                    } else {
                        cur_nodes = &[];
                    }
                }
                ViewStep::Then => {
                    let Some(ViewNode::If { then, .. }) = cur_node else { return None };
                    cur_node = Some(then.as_ref());
                    cur_nodes = match then.as_ref() {
                        ViewNode::Element(el) => &el.children,
                        _ => &[],
                    };
                }
                ViewStep::Otherwise => {
                    let Some(ViewNode::If { otherwise: Some(other), .. }) = cur_node else { return None };
                    cur_node = Some(other.as_ref());
                    cur_nodes = match other.as_ref() {
                        ViewNode::Element(el) => &el.children,
                        _ => &[],
                    };
                }
                ViewStep::Case(i) => {
                    let Some(ViewNode::Match { cases, .. }) = cur_node else { return None };
                    let shows = cases.get(i)?.shows.as_ref();
                    cur_node = Some(shows);
                    cur_nodes = match shows {
                        ViewNode::Element(el) => &el.children,
                        _ => &[],
                    };
                }
                ViewStep::UseChild(i) => {
                    let Some(ViewNode::Use(used)) = cur_node else { return None };
                    let child = used.children.get(i)?;
                    cur_node = Some(child);
                    cur_nodes = match child {
                        ViewNode::Element(el) => &el.children,
                        _ => &[],
                    };
                }
                ViewStep::NamedSlot(slot_idx, i) => {
                    let Some(ViewNode::Use(used)) = cur_node else { return None };
                    let child = used.named_slots.get(slot_idx)?.nodes.get(i)?;
                    cur_node = Some(child);
                    cur_nodes = match child {
                        ViewNode::Element(el) => &el.children,
                        _ => &[],
                    };
                }
                ViewStep::Fallback(i) => {
                    let Some(ViewNode::Children { fallback, .. }) = cur_node else { return None };
                    let child = fallback.get(i)?;
                    cur_node = Some(child);
                    cur_nodes = match child {
                        ViewNode::Element(el) => &el.children,
                        _ => &[],
                    };
                }
            }
        }
        cur_node
    }

    fn borrow_element(&self, comp: usize, steps: &[ViewStep]) -> Option<&ElementDecl> {
        match self.borrow_node(comp, steps)? {
            ViewNode::Element(el) => Some(el),
            _ => None,
        }
    }

    fn borrow_use(&self, comp: usize, steps: &[ViewStep]) -> Option<&UseDecl> {
        match self.borrow_node(comp, steps)? {
            ViewNode::Use(used) => Some(used),
            _ => None,
        }
    }

    /// Silent read-only target resolution used to canonicalize prior wrapper
    /// overrides against the outer resolved instance key.
    fn resolve_override_target_silent(&self, target_comp: usize, path: &str) -> Option<ResolvedTarget> {
        if path == words::ROOT {
            return match self.resolve_single_root_path(target_comp, false, Vec::new()) {
                RootTarget::Found(rt) => Some(rt),
                _ => None,
            };
        }
        let segments: Vec<&str> = path.split('.').collect(); // unmetered: bounded path segments checked below
        self.meter.charge(segments.len());
        if segments.is_empty() || self.meter.each(&segments).any(|s| s.is_empty()) {
            return None;
        }
        let mut cur_comp = target_comp;
        let mut hops: Vec<UseHop> = Vec::new();
        let mut seen_comps: Vec<usize> = vec![cur_comp];
        for (idx, &seg) in self.meter.each(segments.iter().enumerate()) {
            let is_last = idx + 1 == segments.len();
            let view = self.components.get(cur_comp)?.view.as_slice();
            let mut matches: Vec<IdMatch> = Vec::new();
            let mut step_buf: Vec<ViewStep> = Vec::new();
            self.collect_id_matches(view, seg, false, false, &mut step_buf, &mut matches);
            if matches.len() != 1 {
                return None;
            }
            let matched = matches.remove(0);
            if matched.in_for {
                return None;
            }
            if matched.is_element {
                return is_last.then_some(ResolvedTarget {
                    hops,
                    comp: cur_comp,
                    steps: matched.steps,
                    parent_is_stack: matched.parent_is_stack,
                });
            }
            let inner = self.borrow_use(cur_comp, &matched.steps)?;
            let next_comp = inner.component.0;
            let use_span = inner.span;
            if self.components.get(next_comp).is_some_and(|c| c.syntax.transferable.is_some()) {
                return None;
            }
            hops.push(UseHop {
                owner_comp: cur_comp,
                use_span,
                use_steps: matched.steps,
                target_comp: next_comp,
            });
            if is_last {
                return match self.resolve_single_root_path(next_comp, matched.parent_is_stack, hops) {
                    RootTarget::Found(rt) => Some(rt),
                    _ => None,
                };
            }
            self.meter.charge(seen_comps.len());
            if seen_comps.contains(&next_comp) { // unmetered: charged above
                return None;
            }
            seen_comps.push(next_comp);
            cur_comp = next_comp;
        }
        None
    }

    /// Resolves `path` (`"root"`, `"badge"`, or `"a.b"`) inside `target_comp`
    /// without cloning subtrees, recording every traversed wrapper `Use` hop.
    #[allow(clippy::too_many_arguments)]
    fn resolve_override_target(
        &mut self,
        file: usize,
        used_name: &str,
        target_comp: usize,
        use_parent_is_stack: bool,
        path: &str,
        path_span: Span,
        inline_root: bool,
    ) -> Option<ResolvedTarget> {
        if path == words::ROOT {
            return match self.resolve_single_root_path(target_comp, use_parent_is_stack, Vec::new()) {
                RootTarget::Found(rt) => Some(rt),
                RootTarget::Transferable(comp_name) => {
                    let message = format!(
                        "`{comp_name}` is `{}`, so `{used_name}` cannot take root overrides through it",
                        words::TRANSFERABLE
                    );
                    self.refuse(file, path_span, ids::TRANSFERABLE_SLOT, message, ids::TRANSFERABLE_SLOT.remedy());
                    None
                }
                RootTarget::Missing => {
                    if !inline_root {
                        let message = format!(
                            "`{used_name}` does not have a single root element for `{} \"{}\"`",
                            words::OVERRIDE,
                            words::ROOT
                        );
                        self.refuse(file, path_span, ids::OVERRIDE_TARGET_MISSING, message, ids::OVERRIDE_TARGET_MISSING.remedy());
                    }
                    None
                }
            };
        }

        let segments: Vec<&str> = path.split('.').collect(); // unmetered: bounded path segments checked below
        self.meter.charge(segments.len());
        if segments.is_empty() || self.meter.each(&segments).any(|s| s.is_empty()) {
            let message = format!("`{path}` is not a valid element `id` path in `{used_name}`");
            self.refuse(file, path_span, ids::OVERRIDE_TARGET_MISSING, message, ids::OVERRIDE_TARGET_MISSING.remedy());
            return None;
        }

        let mut cur_comp = target_comp;
        let mut cur_parent_is_stack = use_parent_is_stack;
        let mut hops: Vec<UseHop> = Vec::new();
        let mut seen_comps: Vec<usize> = vec![cur_comp];
        for (idx, &seg) in self.meter.each(segments.iter().enumerate()) {
            let is_last = idx + 1 == segments.len();
            let Some(view_len) = self.components.get(cur_comp).map(|c| c.view.len()) else {
                return None;
            };
            let top_root_stack = view_len == 1 && cur_parent_is_stack;
            let mut matches: Vec<IdMatch> = Vec::new();
            let mut step_buf: Vec<ViewStep> = Vec::new();
            if let Some(view) = self.components.get(cur_comp).map(|c| c.view.as_slice()) {
                self.collect_id_matches(view, seg, top_root_stack, false, &mut step_buf, &mut matches);
            }
            if matches.is_empty() {
                let comp_name = self.components.get(cur_comp).map_or(used_name, |c| c.syntax.name.text.as_str());
                let message = format!(
                    "`{comp_name}` has no element or component use with `{}=\"{seg}\"` for `{} \"{path}\"`",
                    words::ID,
                    words::OVERRIDE
                );
                self.refuse(file, path_span, ids::OVERRIDE_TARGET_MISSING, message, ids::OVERRIDE_TARGET_MISSING.remedy());
                return None;
            }
            if matches.len() > 1 {
                let message = format!("`{path}` matches multiple elements inside `{used_name}` and is ambiguous");
                self.refuse(file, path_span, ids::OVERRIDE_TARGET_AMBIGUOUS, message, ids::OVERRIDE_TARGET_AMBIGUOUS.remedy());
                return None;
            }
            let matched = matches.remove(0);
            if matched.in_for {
                let message = format!(
                    "`{path}` targets `{seg}` inside a `{}` loop in `{used_name}`, which repeats per row",
                    words::FOR
                );
                self.refuse(file, path_span, ids::OVERRIDE_TARGET_AMBIGUOUS, message, ids::OVERRIDE_TARGET_AMBIGUOUS.remedy());
                return None;
            }
            if matched.is_element {
                if is_last {
                    return Some(ResolvedTarget {
                        hops,
                        comp: cur_comp,
                        steps: matched.steps,
                        parent_is_stack: matched.parent_is_stack,
                    });
                }
                let tag = self
                    .borrow_element(cur_comp, &matched.steps)
                    .map_or("element", |el| el.tag.text.as_str())
                    .to_owned();
                let message = format!(
                    "`{seg}` in `{path}` is a `{tag}` element, not a component use, so `{}` cannot traverse inside it",
                    words::OVERRIDE
                );
                self.refuse(file, path_span, ids::OVERRIDE_TARGET_MISSING, message, ids::OVERRIDE_TARGET_MISSING.remedy());
                return None;
            }
            let Some(inner) = self.borrow_use(cur_comp, &matched.steps) else {
                return None;
            };
            let next_comp = inner.component.0;
            let inner_name = inner.name.text.clone();
            let use_span = inner.span;
            if self.components.get(next_comp).is_some_and(|c| c.syntax.transferable.is_some()) {
                let message = format!(
                    "`{inner_name}` is `{}`, so `{} \"{path}\"` cannot override inside it",
                    words::TRANSFERABLE,
                    words::OVERRIDE
                );
                self.refuse(file, path_span, ids::TRANSFERABLE_SLOT, message, ids::TRANSFERABLE_SLOT.remedy());
                return None;
            }
            hops.push(UseHop {
                owner_comp: cur_comp,
                use_span,
                use_steps: matched.steps,
                target_comp: next_comp,
            });
            if is_last {
                return match self.resolve_single_root_path(next_comp, matched.parent_is_stack, hops) {
                    RootTarget::Found(rt) => Some(rt),
                    RootTarget::Transferable(comp_name) => {
                        let message = format!(
                            "`{comp_name}` is `{}`, so `{} \"{path}\"` cannot override its root",
                            words::TRANSFERABLE,
                            words::OVERRIDE
                        );
                        self.refuse(file, path_span, ids::TRANSFERABLE_SLOT, message, ids::TRANSFERABLE_SLOT.remedy());
                        None
                    }
                    RootTarget::Missing => {
                        let message = format!(
                            "`{inner_name}` (`{seg}`) does not have a single root element for `{} \"{path}\"`",
                            words::OVERRIDE
                        );
                        self.refuse(file, path_span, ids::OVERRIDE_TARGET_MISSING, message, ids::OVERRIDE_TARGET_MISSING.remedy());
                        None
                    }
                };
            }
            self.meter.charge(seen_comps.len());
            if seen_comps.contains(&next_comp) { // unmetered: charged above
                return None;
            }
            seen_comps.push(next_comp);
            cur_comp = next_comp;
            cur_parent_is_stack = matched.parent_is_stack;
        }
        None
    }

    fn resolve_single_root_path(
        &self,
        start_comp: usize,
        outer_parent_is_stack: bool,
        mut hops: Vec<UseHop>,
    ) -> RootTarget {
        let mut cur = start_comp;
        let mut seen: Vec<usize> = Vec::new();
        loop {
            if !self.meter.charge(seen.len().saturating_add(1)) {
                return RootTarget::Missing;
            }
            if seen.contains(&cur) { // unmetered: charged above
                return RootTarget::Missing;
            }
            seen.push(cur);
            let Some(info) = self.components.get(cur) else {
                return RootTarget::Missing;
            };
            if info.syntax.transferable.is_some() {
                return RootTarget::Transferable(info.syntax.name.text.clone());
            }
            if info.view.len() != 1 {
                return RootTarget::Missing;
            }
            match &info.view[0] {
                ViewNode::Element(_) => {
                    return RootTarget::Found(ResolvedTarget {
                        hops,
                        comp: cur,
                        steps: vec![ViewStep::Index(0)],
                        parent_is_stack: outer_parent_is_stack,
                    });
                }
                ViewNode::Use(inner) => {
                    hops.push(UseHop {
                        owner_comp: cur,
                        use_span: inner.span,
                        use_steps: vec![ViewStep::Index(0)],
                        target_comp: inner.component.0,
                    });
                    cur = inner.component.0;
                }
                ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_) | ViewNode::Children { .. } => {
                    return RootTarget::Missing;
                }
            }
        }
    }

    fn collect_id_matches(
        &self,
        nodes: &[ViewNode],
        target_id: &str,
        parent_is_stack: bool,
        in_for: bool,
        steps: &mut Vec<ViewStep>,
        out: &mut Vec<IdMatch>,
    ) {
        for (i, node) in self.meter.each(nodes.iter().enumerate()) {
            steps.push(ViewStep::Index(i));
            self.collect_id_matches_node(node, target_id, parent_is_stack, in_for, steps, out);
            steps.pop();
        }
    }

    fn collect_id_matches_node(
        &self,
        node: &ViewNode,
        target_id: &str,
        parent_is_stack: bool,
        in_for: bool,
        steps: &mut Vec<ViewStep>,
        out: &mut Vec<IdMatch>,
    ) {
        match node {
            ViewNode::Element(el) => {
                if el.id.as_ref().is_some_and(|id| id.text == target_id) {
                    self.meter.charge(steps.len());
                    out.push(IdMatch {
                        is_element: true,
                        steps: steps.clone(),
                        parent_is_stack,
                        in_for,
                    });
                }
                let is_stack = el.tag.text == words::STACK;
                self.collect_id_matches(&el.children, target_id, is_stack, in_for, steps, out);
            }
            ViewNode::Use(used) => {
                if used.id.as_ref().is_some_and(|id| id.text == target_id) {
                    self.meter.charge(steps.len());
                    out.push(IdMatch {
                        is_element: false,
                        steps: steps.clone(),
                        parent_is_stack,
                        in_for,
                    });
                }
                for (i, child) in self.meter.each(used.children.iter().enumerate()) {
                    steps.push(ViewStep::UseChild(i));
                    self.collect_id_matches_node(child, target_id, false, in_for, steps, out);
                    steps.pop();
                }
                for (slot_idx, sf) in self.meter.each(used.named_slots.iter().enumerate()) {
                    for (i, child) in self.meter.each(sf.nodes.iter().enumerate()) {
                        steps.push(ViewStep::NamedSlot(slot_idx, i));
                        self.collect_id_matches_node(child, target_id, false, in_for, steps, out);
                        steps.pop();
                    }
                }
            }
            ViewNode::For(row) => {
                if row.inline {
                    self.collect_id_matches(&row.body, target_id, false, true, steps, out);
                } else {
                    if row.row.id.as_ref().is_some_and(|id| id.text == target_id) {
                        out.push(IdMatch {
                            is_element: false,
                            steps: Vec::new(),
                            parent_is_stack: false,
                            in_for: true,
                        });
                    }
                    self.collect_id_matches(&row.row.children, target_id, false, true, steps, out);
                    for sf in self.meter.each(&row.row.named_slots) {
                        self.collect_id_matches(&sf.nodes, target_id, false, true, steps, out);
                    }
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                steps.push(ViewStep::Then);
                self.collect_id_matches_node(then, target_id, parent_is_stack, in_for, steps, out);
                steps.pop();
                if let Some(other) = otherwise {
                    steps.push(ViewStep::Otherwise);
                    self.collect_id_matches_node(other, target_id, parent_is_stack, in_for, steps, out);
                    steps.pop();
                }
            }
            ViewNode::Match { cases, .. } => {
                for (ci, case) in self.meter.each(cases.iter().enumerate()) {
                    steps.push(ViewStep::Case(ci));
                    self.collect_id_matches_node(&case.shows, target_id, parent_is_stack, in_for, steps, out);
                    steps.pop();
                }
            }
            ViewNode::Children { fallback, .. } => {
                for (i, child) in self.meter.each(fallback.iter().enumerate()) {
                    steps.push(ViewStep::Fallback(i));
                    self.collect_id_matches_node(child, target_id, parent_is_stack, in_for, steps, out);
                    steps.pop();
                }
            }
        }
    }
}

enum RootTarget {
    Found(ResolvedTarget),
    Transferable(String),
    Missing,
}
