//! Instance overrides (`override "<path>"` blocks and inline root look /
//! `press=` attributes on component `use` call sites).
//!
//! Parsing and caller-scope typing run inside [`Checker::use_of`]; target
//! resolution, property/content/animation/control validation, and text-face /
//! symbol-geometry computation run in [`Checker::check_use_overrides`] once
//! every component view, `animator`, and `keyframes` heading has been checked.

use crate::hashed::{HashMap, HashSet};

use super::look::{
    OverrideFontTarget, OverrideRunFontTarget, Within, expand_collapsed_shorthands,
};
use super::view::motion_props_overlap;
use super::Checker;
use crate::checked::{
    AttributeDecl, AttributeFrom, Content, ElementDecl, ExprKind, ImageFit, NamedSlotFill,
    OverrideContent, Picture, Press, StyleLines, Symbol, UseDecl, UseOverride, ViewNode,
};
use crate::refusals::{self as ids, Raised, Seen};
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

struct ResolvedTarget {
    comp: usize,
    steps: Vec<ViewStep>,
    parent_is_stack: bool,
    already_has_press: bool,
}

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
    )
}

fn press_span(press: &Press) -> Span {
    match press {
        Press::Action { span, .. } | Press::Prop { span, .. } => *span,
    }
}

fn span_within(inner: Span, outer: Span) -> bool {
    inner.start >= outer.start && inner.end <= outer.end
}

struct SlotFills<'v> {
    file: usize,
    default: &'v [ViewNode],
    named: &'v [NamedSlotFill],
    parent: Option<&'v SlotFills<'v>>,
}

struct FoundControl {
    file: usize,
    at: Span,
    tag: String,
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
            face: None,
            face_from: Vec::new(),
            run_faces: Vec::new(),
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

    fn validate_use_overrides(&mut self, _owner: usize, file: usize, use_parent_is_stack: bool, used: &mut UseDecl) {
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
        let mut seen_resolved: HashMap<(usize, Span), Span> = HashMap::new();
        let slot_fills = SlotFills {
            file,
            default: &used.children,
            named: &used.named_slots,
            parent: None,
        };
        for ov in self.meter.each(used.overrides.iter_mut()) {
            self.validate_one_override(file, &used_name, target_comp, use_parent_is_stack, &slot_fills, &mut seen_resolved, ov);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn validate_one_override(
        &mut self,
        file: usize,
        used_name: &str,
        target_comp: usize,
        use_parent_is_stack: bool,
        slot_fills: &SlotFills<'_>,
        seen_resolved: &mut HashMap<(usize, Span), Span>,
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
        if let Some(&first_at) = seen_resolved.get(&(resolved.comp, target_span)) {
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
        seen_resolved.insert((resolved.comp, target_span), path_span);

        let target_tag = target_el.tag.text.clone();
        let target_run = target_el.run;
        let target_shows_text = target_el.shows_text() || target_el.paragraph();
        let target_paragraph = target_el.paragraph();
        let target_has_input = target_el.input.is_some();
        let target_has_press = target_el.press.is_some() || resolved.already_has_press;
        let target_has_children = !target_el.children.is_empty();
        let target_static_text = match &target_el.content {
            None => true,
            Some(Content::Fixed(expr)) => matches!(expr.kind, ExprKind::Text(_)),
            Some(Content::Bound(_)) => false,
        };
        let target_dynamic_picture = target_el.picture_choices.is_some() || target_el.runtime_picture.is_some();
        let target_picture_fit = target_el.picture.as_ref().map(|p| p.fit);
        let target_symbol_view = target_el.symbol.as_ref().map(|s| s.view);
        let animated_props = self.animated_properties_of_element(target_el);
        let nested_controls: Vec<FoundControl> = if ov.press.is_some() {
            let mut found = Vec::new();
            let mut visited = vec![resolved.comp];
            let target_file = self.components.get(resolved.comp).map_or(file, |c| c.file);
            let target_slots = (resolved.comp == target_comp).then_some(slot_fills);
            for child in self.meter.each(&target_el.children) {
                self.controls_under_target(target_file, child, target_slots, &mut visited, &mut found);
            }
            found
        } else {
            Vec::new()
        };
        let needs_font_target = target_shows_text
            && self.meter.each(&ov.attributes).any(|a| {
                matches!(
                    a.name.text.as_str(),
                    words::FONT | words::FONT_FAMILY | words::FONT_STYLE | words::FONT_WEIGHT
                )
            });
        let font_target = needs_font_target.then(|| self.extract_font_target(target_el));
        let needs_symbol_sizing = target_tag == words::SYMBOL
            && (matches!(ov.content, Some(OverrideContent::Symbol { .. }))
                || self.meter.each(&ov.attributes).any(|a| is_symbol_sizing_prop(&a.name.text)));
        let symbol_base_attrs = if needs_symbol_sizing {
            let mut base = target_el.attributes.clone();
            expand_collapsed_shorthands(self.meter, &mut base);
            Some(base)
        } else {
            None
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

        // 5. Expand `font` shorthand and recompute `FaceDecl` / paragraph run faces.
        if let Some(ft) = &font_target {
            let (face, face_from, run_faces) = self.override_face_and_text_style(file, ft, &mut ov.attributes);
            ov.face = face;
            ov.face_from = face_from;
            ov.run_faces = run_faces;
        }
        let _ = target_paragraph;

        // 6. Recalculate symbol geometry against merged `(target + override)`
        //    attributes whenever replacing a symbol or overriding its sizing/padding/border.
        if let Some(mut merged) = symbol_base_attrs {
            let view = match &ov.content {
                Some(OverrideContent::Symbol { symbol, .. }) => Some(symbol.view),
                _ => target_symbol_view,
            };
            if let Some(view) = view {
                for attr in self.meter.each(&ov.attributes) {
                    merged.retain(|existing| existing.name.text != attr.name.text); // unmetered: bounded attribute list
                    merged.push(attr.clone());
                }
                if let Some(fitted) = self.symbol_sized_override(file, view, &merged) {
                    ov.symbol_box = Some((fitted.size, fitted.least, fitted.written));
                    if let Some(OverrideContent::Symbol { symbol, .. }) = &mut ov.content {
                        symbol.size = fitted.size;
                        symbol.least = fitted.least;
                        symbol.written = fitted.written;
                    }
                }
            }
        }

        // 7. Refuse overriding any property driven by `keyframes` or `animator` on the target element.
        //    (`ov.attributes` contains ONLY caller-authored attributes, never inherited receiver attrs.)
        if !animated_props.is_empty() {
            for attr in self.meter.each(ov.attributes.iter().chain(ov.face_from.iter())) {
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
    }

    fn extract_font_target(&self, el: &ElementDecl) -> OverrideFontTarget {
        let family = self.meter.each(&el.face_from).find(|a| a.name.text == words::FONT_FAMILY).cloned();
        let style = self.meter.each(&el.face_from).find(|a| a.name.text == words::FONT_STYLE).cloned();
        let weight = self.meter.each(&el.attributes).find(|a| a.name.text == words::FONT_WEIGHT).cloned();
        let mut runs = Vec::new();
        if el.paragraph() {
            self.collect_run_font_targets(&el.children, &mut runs);
        }
        OverrideFontTarget {
            span: el.span,
            run: el.run,
            paragraph: el.paragraph(),
            disabled: el.disabled.clone(),
            family,
            style,
            weight,
            runs,
        }
    }

    fn collect_run_font_targets(&self, nodes: &[ViewNode], out: &mut Vec<OverrideRunFontTarget>) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(run_el) if run_el.run => {
                    let family = self.meter.each(&run_el.face_from).find(|a| a.name.text == words::FONT_FAMILY).cloned();
                    let style = self.meter.each(&run_el.face_from).find(|a| a.name.text == words::FONT_STYLE).cloned();
                    let weight = self.meter.each(&run_el.attributes).find(|a| a.name.text == words::FONT_WEIGHT).cloned();
                    out.push(OverrideRunFontTarget {
                        span: run_el.span,
                        disabled: run_el.disabled.clone(),
                        owns_family: family.as_ref().is_some_and(|a| span_within(a.span, run_el.span)),
                        owns_style: style.as_ref().is_some_and(|a| span_within(a.span, run_el.span)),
                        owns_weight: weight.as_ref().is_some_and(|a| span_within(a.span, run_el.span)),
                        family,
                        style,
                        weight,
                    });
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.collect_run_font_targets(core::slice::from_ref(then.as_ref()), out);
                    if let Some(other) = otherwise {
                        self.collect_run_font_targets(core::slice::from_ref(other.as_ref()), out);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.collect_run_font_targets(core::slice::from_ref(case.shows.as_ref()), out);
                    }
                }
                _ => {}
            }
        }
    }

    fn controls_under_target(
        &self,
        file: usize,
        node: &ViewNode,
        slots: Option<&SlotFills<'_>>,
        visited: &mut Vec<usize>,
        out: &mut Vec<FoundControl>,
    ) {
        if !self.meter.charge(1) {
            return;
        }
        match node {
            ViewNode::Element(el) if el.is_nested_control() => {
                out.push(FoundControl { file, at: el.tag.span, tag: el.tag.text.clone() });
            }
            ViewNode::Element(el) if el.read_as_button() || el.press.is_some() => {}
            ViewNode::Element(el) => {
                for child in self.meter.each(&el.children) {
                    self.controls_under_target(file, child, slots, visited, out);
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                self.controls_under_target(file, then, slots, visited, out);
                if let Some(other) = otherwise {
                    self.controls_under_target(file, other, slots, visited, out);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in self.meter.each(cases) {
                    self.controls_under_target(file, &case.shows, slots, visited, out);
                }
            }
            ViewNode::For(row) if row.inline => {
                for child in self.meter.each(&row.body) {
                    self.controls_under_target(file, child, slots, visited, out);
                }
            }
            ViewNode::Use(one) | ViewNode::For(crate::checked::ForDecl { row: one, .. }) => {
                let comp = one.component.0;
                let max_depth = primer_plan::PlanLimits::for_budget(self.budget).max_view_depth as usize;
                self.meter.charge(visited.len());
                if visited.len() >= max_depth || visited.contains(&comp) { // unmetered: charged above
                    return;
                }
                let inner_slots = SlotFills {
                    file,
                    default: &one.children,
                    named: &one.named_slots,
                    parent: slots,
                };
                if let Some(info) = self.components.get(comp) {
                    visited.push(comp);
                    for child in self.meter.each(&info.view) {
                        self.controls_under_target(info.file, child, Some(&inner_slots), visited, out);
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
                        for child in self.meter.each(nodes) {
                            self.controls_under_target(sf.file, child, sf.parent, visited, out);
                        }
                        return;
                    }
                }
                for child in self.meter.each(fallback) {
                    self.controls_under_target(file, child, slots, visited, out);
                }
            }
        }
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

    /// Checks whether any override on `inner` (with `press.is_some()`) targets
    /// the remaining path `rem_path` OR aliases the resolved root element id.
    fn use_overrides_bind_press(&self, inner: &UseDecl, rem_path: &str, root_el_id: Option<&str>) -> bool {
        self.meter.each(&inner.overrides).any(|ov| {
            ov.press.is_some()
                && (ov.target.text == rem_path
                    || (rem_path == words::ROOT && root_el_id.is_some_and(|id| ov.target.text == id))
                    || (ov.target.text == words::ROOT && root_el_id.is_some_and(|id| rem_path == id)))
        })
    }

    /// Resolves `path` (`"root"`, `"badge"`, or `"a.b"`) inside `target_comp`
    /// without cloning subtrees, returning `(comp, steps, parent_is_stack, already_has_press)`.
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
            return match self.resolve_single_root_path(target_comp, use_parent_is_stack, false) {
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
        let mut already_has_press = false;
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
                        comp: cur_comp,
                        steps: matched.steps,
                        parent_is_stack: matched.parent_is_stack,
                        already_has_press,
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
            let rem_path = if is_last {
                words::ROOT.to_owned()
            } else {
                segments[idx + 1..].join(".")
            };
            let next_root_id = self
                .components
                .get(next_comp)
                .filter(|c| c.view.len() == 1)
                .and_then(|c| match &c.view[0] {
                    ViewNode::Element(el) => el.id.as_ref().map(|t| t.text.as_str()),
                    _ => None,
                });
            if self.use_overrides_bind_press(inner, &rem_path, next_root_id) {
                already_has_press = true;
            }
            if self.components.get(next_comp).is_some_and(|c| c.syntax.transferable.is_some()) {
                let message = format!(
                    "`{inner_name}` is `{}`, so `{} \"{path}\"` cannot override inside it",
                    words::TRANSFERABLE,
                    words::OVERRIDE
                );
                self.refuse(file, path_span, ids::TRANSFERABLE_SLOT, message, ids::TRANSFERABLE_SLOT.remedy());
                return None;
            }
            if is_last {
                return match self.resolve_single_root_path(next_comp, matched.parent_is_stack, already_has_press) {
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
        mut already_has_press: bool,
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
                        comp: cur,
                        steps: vec![ViewStep::Index(0)],
                        parent_is_stack: outer_parent_is_stack,
                        already_has_press,
                    });
                }
                ViewNode::Use(inner) => {
                    let next_root_id = self
                        .components
                        .get(inner.component.0)
                        .filter(|c| c.view.len() == 1)
                        .and_then(|c| match &c.view[0] {
                            ViewNode::Element(el) => el.id.as_ref().map(|t| t.text.as_str()),
                            _ => None,
                        });
                    if self.use_overrides_bind_press(inner, words::ROOT, next_root_id) {
                        already_has_press = true;
                    }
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
