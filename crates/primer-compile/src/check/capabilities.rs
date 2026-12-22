//! Checker phase for metadata-driven `@capability` annotations, static
//! capability derivation across production extern calls and library resource
//! reads, and `[capabilities].required` compile-time enforcement.

use std::collections::BTreeSet;

use crate::hashed::{HashMap, HashSet};

use crate::capabilities::{
    CapabilityAnnotation, CapabilitySegment, MAX_IMPORTED_LIBRARIES, MAX_REQUIRED_CAPABILITIES,
    is_valid_capability_id, is_valid_capability_segment, parse_capability_annotations,
};
use crate::checked::{self as out, CanvasInputValue, ExprKind, FieldDecl, Step, To, Ty, ViewNode};
use crate::refusals as ids;
use crate::syntax::{Side, Span};

use super::scope::{Cx, Site};
use super::{CapabilityOwner, Checker};

struct CapabilityUse {
    capability_id: String,
    file: usize,
    span: Span,
    lib_path: String,
    decl_name: String,
}

impl<'a> Checker<'a> {
    /// Returns the declaration owner of an expression checked in `cx`.
    pub(super) fn capability_owner(&self, cx: &Cx<'a>) -> CapabilityOwner {
        match cx.site() {
            Site::Component(comp) => match self.current_derive {
                Some((derive_comp, derive_idx)) if derive_comp == comp => {
                    CapabilityOwner::ComponentDerive(derive_comp, derive_idx)
                }
                _ => CapabilityOwner::Component(comp),
            },
            Site::Steps(body) => CapabilityOwner::Steps(body),
            Site::Operation(op) => CapabilityOwner::Operation(op),
            Site::File(file) => match self.current_fact {
                Some(fact) => CapabilityOwner::Fact(fact),
                None => CapabilityOwner::File(file),
            },
            Site::Function(_) => CapabilityOwner::File(cx.file()),
        }
    }

    /// Parses and validates `@capability` comments on all library `resource`,
    /// `source`, and `send` declarations once their parameter types are resolved.
    pub(super) fn check_capability_annotations(&mut self) {
        let resource_count = self.resources.len();
        for idx in self.meter.each(0..resource_count) {
            let (file, is_lib, comments) = match self.resources.get(idx) {
                Some(info) => (
                    info.file,
                    self.files.get(info.file).is_some_and(|f| f.is_library()),
                    &info.syntax.comments,
                ),
                None => continue,
            };
            if !is_lib {
                continue;
            }
            match parse_capability_annotations(comments) {
                Ok(Some(ann)) => {
                    if ann.has_params() {
                        let message = format!(
                            "`@capability {}` on a `resource` cannot use `<param>` placeholders",
                            ann.pattern
                        );
                        self.refuse(
                            file,
                            ann.span,
                            ids::CAPABILITY_INVALID_ANNOTATION,
                            message,
                            ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                        );
                    } else if let Some(info) = self.resources.get_mut(idx) {
                        info.capability = Some(ann);
                    }
                }
                Ok(None) => {}
                Err((span, message)) => {
                    self.refuse(
                        file,
                        span,
                        ids::CAPABILITY_INVALID_ANNOTATION,
                        message,
                        ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                    );
                }
            }
        }

        let extern_count = self.externs.len();
        for idx in self.meter.each(0..extern_count) {
            let (file, is_lib, comments) = match self.externs.get(idx) {
                Some(info) => (
                    info.file,
                    self.files.get(info.file).is_some_and(|f| f.is_library()),
                    &info.syntax.comments,
                ),
                None => continue,
            };
            if !is_lib {
                continue;
            }
            match parse_capability_annotations(comments) {
                Ok(Some(ann)) => {
                    let param_error = self.externs.get(idx).and_then(|info| {
                        self.validate_annotation_params(&ann, &info.signature.parameters)
                    });
                    if let Some(message) = param_error {
                        self.refuse(
                            file,
                            ann.span,
                            ids::CAPABILITY_INVALID_ANNOTATION,
                            message,
                            ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                        );
                    } else if let Some(info) = self.externs.get_mut(idx) {
                        info.capability = Some(ann);
                    }
                }
                Ok(None) => {}
                Err((span, message)) => {
                    self.refuse(
                        file,
                        span,
                        ids::CAPABILITY_INVALID_ANNOTATION,
                        message,
                        ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                    );
                }
            }
        }

        let send_count = self.sends.len();
        for idx in self.meter.each(0..send_count) {
            let (file, is_lib, comments) = match self.sends.get(idx) {
                Some(info) => (
                    info.file,
                    self.files.get(info.file).is_some_and(|f| f.is_library()),
                    &info.syntax.comments,
                ),
                None => continue,
            };
            if !is_lib {
                continue;
            }
            match parse_capability_annotations(comments) {
                Ok(Some(ann)) => {
                    let param_error = self.sends.get(idx).and_then(|info| {
                        self.validate_annotation_params(&ann, &info.signature.parameters)
                    });
                    if let Some(message) = param_error {
                        self.refuse(
                            file,
                            ann.span,
                            ids::CAPABILITY_INVALID_ANNOTATION,
                            message,
                            ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                        );
                    } else if let Some(info) = self.sends.get_mut(idx) {
                        info.capability = Some(ann);
                    }
                }
                Ok(None) => {}
                Err((span, message)) => {
                    self.refuse(
                        file,
                        span,
                        ids::CAPABILITY_INVALID_ANNOTATION,
                        message,
                        ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                    );
                }
            }
        }

        let tag_count = self.tags.len();
        for idx in self.meter.each(0..tag_count) {
            let (file, is_lib, comments) = match self.tags.get(idx) {
                Some(info) => (
                    info.file,
                    self.files.get(info.file).is_some_and(|f| f.is_library()),
                    &info.syntax.comments,
                ),
                None => continue,
            };
            if !is_lib {
                continue;
            }
            match parse_capability_annotations(comments) {
                Ok(Some(ann)) => {
                    if ann.has_params() {
                        let message = format!(
                            "`@capability {}` on a `tag` cannot use `<param>` placeholders",
                            ann.pattern
                        );
                        self.refuse(
                            file,
                            ann.span,
                            ids::CAPABILITY_INVALID_ANNOTATION,
                            message,
                            ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                        );
                    } else if let Some(info) = self.tags.get_mut(idx) {
                        info.capability = Some(ann);
                    }
                }
                Ok(None) => {}
                Err((span, message)) => {
                    self.refuse(
                        file,
                        span,
                        ids::CAPABILITY_INVALID_ANNOTATION,
                        message,
                        ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                    );
                }
            }
        }
    }

    /// Walks declaration-level production reachability from `self.root` across
    /// components, top-level `derive` (`fact`) declarations, `send`/`source`
    /// step bodies, `resource` reads, and host `tag` uses to derive
    /// [`Self::required_capabilities`] and enforce
    /// `used_capabilities ⊆ declared_capabilities` whenever capability
    /// enforcement is active.
    pub(super) fn check_capabilities(&mut self) {
        // 1. Reachable components via metered BFS from `self.root` across
        //    `route_components` and view trees (`Use`, `For`, `Element`, `If`,
        //    `Match`, and `Canvas` component inputs).
        let component_count = self.components.len();
        self.meter.charge(component_count);
        let mut reachable_components = vec![false; component_count];
        let mut comp_queue: Vec<usize> = Vec::new();
        if self.components.get(self.root).is_some_and(|c| c.recording.is_none()) {
            if let Some(slot) = reachable_components.get_mut(self.root) {
                *slot = true;
            }
            comp_queue.push(self.root);
        }
        while let Some(comp_idx) = comp_queue.pop() {
            if !self.meter.charge(1) {
                break;
            }
            let Some(comp) = self.components.get(comp_idx) else { continue };
            for route_comp in self.meter.each(&comp.route_components) {
                if let Some(target) = *route_comp
                    && self.components.get(target).is_some_and(|c| c.recording.is_none())
                    && let Some(slot) = reachable_components.get_mut(target)
                    && !*slot
                {
                    *slot = true;
                    comp_queue.push(target);
                }
            }
            let mut view_stack: Vec<&[ViewNode]> = vec![&comp.view];
            while let Some(nodes) = view_stack.pop() {
                if !self.meter.charge(1) {
                    break;
                }
                for node in self.meter.each(nodes) {
                    match node {
                        ViewNode::Use(used) => {
                            let target = used.component.0;
                            if self.components.get(target).is_some_and(|c| c.recording.is_none())
                                && let Some(slot) = reachable_components.get_mut(target)
                                && !*slot
                            {
                                *slot = true;
                                comp_queue.push(target);
                            }
                            if !used.children.is_empty() {
                                view_stack.push(&used.children);
                            }
                        }
                        ViewNode::For(rows) => {
                            if rows.inline {
                                if !rows.body.is_empty() {
                                    view_stack.push(&rows.body);
                                }
                            } else {
                                let target = rows.row.component.0;
                                if self.components.get(target).is_some_and(|c| c.recording.is_none())
                                    && let Some(slot) = reachable_components.get_mut(target)
                                    && !*slot
                                {
                                    *slot = true;
                                    comp_queue.push(target);
                                }
                                if !rows.row.children.is_empty() {
                                    view_stack.push(&rows.row.children);
                                }
                            }
                        }
                        ViewNode::Element(el) => {
                            if !el.children.is_empty() {
                                view_stack.push(&el.children);
                            }
                            if let Some(canvas) = &el.canvas {
                                for input in self.meter.each(&canvas.inputs) {
                                    if let CanvasInputValue::Component(comp_id) = input.value {
                                        let target = comp_id.0;
                                        if self
                                            .components
                                            .get(target)
                                            .is_some_and(|c| c.recording.is_none())
                                            && let Some(slot) = reachable_components.get_mut(target)
                                            && !*slot
                                        {
                                            *slot = true;
                                            comp_queue.push(target);
                                        }
                                    }
                                }
                            }
                        }
                        ViewNode::If { then, otherwise, .. } => {
                            if let Some(other) = otherwise {
                                view_stack.push(std::slice::from_ref(other.as_ref()));
                            }
                            view_stack.push(std::slice::from_ref(then.as_ref()));
                        }
                        ViewNode::Match { cases, .. } => {
                            for case in self.meter.each(cases) {
                                view_stack.push(std::slice::from_ref(case.shows.as_ref()));
                            }
                        }
                        ViewNode::Children { .. } => {}
                    }
                }
            }
        }

        // 2. Reachable `send server` / `source server` step bodies from
        //    reachable components (and transitively through step calls).
        let body_count = self.bodies.len();
        self.meter.charge(body_count);
        let mut reachable_bodies = vec![false; body_count];
        let mut extern_to_body: HashMap<usize, usize> = HashMap::new();
        let mut send_to_body: HashMap<usize, usize> = HashMap::new();
        for body_idx in self.meter.each(0..body_count) {
            let Some(checked) = self.bodies.get(body_idx).and_then(|b| b.checked.as_ref()) else {
                continue;
            };
            match checked.of {
                out::StepsOf::Extern(ext) => {
                    extern_to_body.insert(ext.0, body_idx);
                }
                out::StepsOf::Send(send) => {
                    send_to_body.insert(send.0, body_idx);
                }
            }
        }
        let mut body_queue: Vec<usize> = Vec::new();
        for comp_idx in self.meter.each(0..component_count) {
            if !reachable_components.get(comp_idx).copied().unwrap_or(false) {
                continue;
            }
            let Some(comp) = self.components.get(comp_idx) else { continue };
            for read in self.meter.each(&comp.reads) {
                if let Some(&body_idx) = extern_to_body.get(&read.source.0)
                    && let Some(slot) = reachable_bodies.get_mut(body_idx)
                    && !*slot
                {
                    *slot = true;
                    body_queue.push(body_idx);
                }
            }
            for action in self.meter.each(&comp.actions) {
                self.enqueue_step_bodies(
                    &action.steps,
                    &extern_to_body,
                    &send_to_body,
                    &mut reachable_bodies,
                    &mut body_queue,
                );
            }
        }
        while let Some(body_idx) = body_queue.pop() {
            if !self.meter.charge(1) {
                break;
            }
            let Some(checked) = self.bodies.get(body_idx).and_then(|b| b.checked.as_ref()) else {
                continue;
            };
            self.enqueue_step_bodies(
                &checked.steps,
                &extern_to_body,
                &send_to_body,
                &mut reachable_bodies,
                &mut body_queue,
            );
        }

        // 3. Reachable non-root component `derive` declarations via metered BFS
        //    from reachable components (non-root derives are emitted only where read).
        let mut reachable_derives: HashSet<(usize, usize)> = HashSet::new();
        let mut derive_edges: HashMap<(usize, usize), Vec<(usize, usize)>> = HashMap::new();
        let mut derive_queue: Vec<(usize, usize)> = Vec::new();
        for &(owner, comp_idx, derive_idx) in self.meter.each(&self.derive_reads) {
            match owner {
                CapabilityOwner::Component(owner_comp) => {
                    if reachable_components.get(owner_comp).copied().unwrap_or(false)
                        && reachable_derives.insert((comp_idx, derive_idx))
                    {
                        derive_queue.push((comp_idx, derive_idx));
                    }
                }
                CapabilityOwner::ComponentDerive(outer_comp, outer_derive) => {
                    derive_edges
                        .entry((outer_comp, outer_derive))
                        .or_default()
                        .push((comp_idx, derive_idx));
                }
                CapabilityOwner::Fact(_)
                | CapabilityOwner::Steps(_)
                | CapabilityOwner::Operation(_)
                | CapabilityOwner::File(_) => {}
            }
        }
        while let Some(key) = derive_queue.pop() {
            if !self.meter.charge(1) {
                break;
            }
            let Some(adj) = derive_edges.get(&key) else { continue };
            for &target in self.meter.each(adj) {
                if reachable_derives.insert(target) {
                    derive_queue.push(target);
                }
            }
        }

        // 4. Reachable top-level `derive` (`fact`) declarations via metered BFS
        //    from reachable components, reachable non-root derives, reachable
        //    bodies, and local source files.
        let fact_count = self.facts.len();
        self.meter.charge(fact_count);
        let mut reachable_facts = vec![false; fact_count];
        self.meter.charge(fact_count);
        let mut fact_edges: Vec<Vec<usize>> = vec![Vec::new(); fact_count];
        let mut fact_queue: Vec<usize> = Vec::new();
        for &(owner, fact_idx) in self.meter.each(&self.fact_reads) {
            match owner {
                CapabilityOwner::Component(comp_idx) => {
                    if reachable_components.get(comp_idx).copied().unwrap_or(false)
                        && let Some(slot) = reachable_facts.get_mut(fact_idx)
                        && !*slot
                    {
                        *slot = true;
                        fact_queue.push(fact_idx);
                    }
                }
                CapabilityOwner::ComponentDerive(comp_idx, derive_idx) => {
                    if reachable_derives.contains(&(comp_idx, derive_idx))
                        && let Some(slot) = reachable_facts.get_mut(fact_idx)
                        && !*slot
                    {
                        *slot = true;
                        fact_queue.push(fact_idx);
                    }
                }
                CapabilityOwner::Steps(body_idx) => {
                    if reachable_bodies.get(body_idx).copied().unwrap_or(false)
                        && let Some(slot) = reachable_facts.get_mut(fact_idx)
                        && !*slot
                    {
                        *slot = true;
                        fact_queue.push(fact_idx);
                    }
                }
                CapabilityOwner::Operation(_) => {
                    if let Some(slot) = reachable_facts.get_mut(fact_idx)
                        && !*slot
                    {
                        *slot = true;
                        fact_queue.push(fact_idx);
                    }
                }
                CapabilityOwner::File(file_idx) => {
                    if self.files.get(file_idx).is_some_and(|f| !f.is_library() && !f.test_file)
                        && let Some(slot) = reachable_facts.get_mut(fact_idx)
                        && !*slot
                    {
                        *slot = true;
                        fact_queue.push(fact_idx);
                    }
                }
                CapabilityOwner::Fact(outer_fact) => {
                    if let Some(adj) = fact_edges.get_mut(outer_fact) {
                        adj.push(fact_idx);
                    }
                }
            }
        }
        while let Some(fact_idx) = fact_queue.pop() {
            if !self.meter.charge(1) {
                break;
            }
            let Some(adj) = fact_edges.get(fact_idx) else { continue };
            for &target in self.meter.each(adj) {
                if let Some(slot) = reachable_facts.get_mut(target)
                    && !*slot
                {
                    *slot = true;
                    fact_queue.push(target);
                }
            }
        }

        let mut uses: Vec<CapabilityUse> = Vec::new();
        let mut dynamic_refusals: Vec<(usize, Span, String)> = Vec::new();
        let op_count = self.operations.len();
        self.meter.charge(op_count);
        let mut op_caps: Vec<BTreeSet<String>> = vec![BTreeSet::new(); op_count];

        // 5. Production reads of library `resource` declarations from reachable owners.
        for &(owner, use_file, use_span, res_idx) in self.meter.each(&self.resource_reads) {
            let reachable = match owner {
                CapabilityOwner::Component(comp_idx) => {
                    reachable_components.get(comp_idx).copied().unwrap_or(false)
                }
                CapabilityOwner::ComponentDerive(comp_idx, derive_idx) => {
                    reachable_derives.contains(&(comp_idx, derive_idx))
                }
                CapabilityOwner::Fact(fact_idx) => {
                    reachable_facts.get(fact_idx).copied().unwrap_or(false)
                }
                CapabilityOwner::Steps(body_idx) => {
                    reachable_bodies.get(body_idx).copied().unwrap_or(false)
                }
                CapabilityOwner::Operation(_) => true,
                CapabilityOwner::File(file_idx) => {
                    self.files.get(file_idx).is_some_and(|f| !f.is_library() && !f.test_file)
                }
            };
            if !reachable {
                continue;
            }
            let Some(res) = self.resources.get(res_idx) else { continue };
            let Some(lib_file) = self.files.get(res.file) else { continue };
            if !lib_file.is_library() {
                continue;
            }
            if let Some(ann) = &res.capability
                && let Some(cap_id) = ann.static_id()
            {
                if let CapabilityOwner::Operation(op_idx) = owner
                    && let Some(bucket) = op_caps.get_mut(op_idx)
                {
                    bucket.insert(cap_id.to_owned());
                }
                uses.push(CapabilityUse {
                    capability_id: cap_id.to_owned(),
                    file: use_file,
                    span: use_span,
                    lib_path: lib_file.path.to_owned(),
                    decl_name: res.syntax.name.text.clone(),
                });
            }
        }

        // 5. Reachable component `resource = source(...)` reads, action steps, and host tags.
        for comp_idx in self.meter.each(0..component_count) {
            if !reachable_components.get(comp_idx).copied().unwrap_or(false) {
                continue;
            }
            let Some(comp) = self.components.get(comp_idx) else { continue };
            let comp_file = comp.file;
            for read in self.meter.each(&comp.reads) {
                self.collect_extern_use(
                    comp_file,
                    read.span,
                    read.source.0,
                    &read.arguments,
                    &mut uses,
                    &mut dynamic_refusals,
                );
            }
            for action in self.meter.each(&comp.actions) {
                self.collect_steps_uses(
                    comp_file,
                    &action.steps,
                    &mut uses,
                    &mut dynamic_refusals,
                );
            }
            for &(declared, tag_span) in self.meter.each(&comp.library_widget_uses) {
                let Some(tag_info) = self.tags.get(declared) else { continue };
                let Some(lib_file) = self.files.get(tag_info.file) else { continue };
                if !lib_file.is_library() {
                    continue;
                }
                self.used_library_widgets.insert(tag_info.syntax.name.text.clone());
                if let Some(ann) = &tag_info.capability
                    && let Some(cap_id) = ann.static_id()
                {
                    uses.push(CapabilityUse {
                        capability_id: cap_id.to_owned(),
                        file: comp_file,
                        span: tag_span,
                        lib_path: lib_file.path.to_owned(),
                        decl_name: tag_info.syntax.name.text.clone(),
                    });
                }
            }
            for tag_pos in self.meter.each(0..comp.host_tags.len()) {
                let (Some(host_tag), Some(meta)) =
                    (comp.host_tags.get(tag_pos), comp.host_tag_meta.get(tag_pos))
                else {
                    continue;
                };
                let Some(tag_info) = self.tags.get(meta.declared) else { continue };
                let Some(lib_file) = self.files.get(tag_info.file) else { continue };
                if !lib_file.is_library() {
                    continue;
                }
                if let Some(ann) = &tag_info.capability
                    && let Some(cap_id) = ann.static_id()
                {
                    uses.push(CapabilityUse {
                        capability_id: cap_id.to_owned(),
                        file: comp_file,
                        span: host_tag.span,
                        lib_path: lib_file.path.to_owned(),
                        decl_name: host_tag.tag.text.clone(),
                    });
                }
            }
        }

        // 6. Reachable `send server` / `source server` bodies.
        for body_idx in self.meter.each(0..body_count) {
            if !reachable_bodies.get(body_idx).copied().unwrap_or(false) {
                continue;
            }
            let Some(body) = self.bodies.get(body_idx) else { continue };
            let Some(checked) = body.checked.as_ref() else { continue };
            self.collect_steps_uses(
                body.file,
                &checked.steps,
                &mut uses,
                &mut dynamic_refusals,
            );
        }

        // 7. Exported operations: derive per-operation required capabilities and
        //    feed them into the program-level capability inventory.
        for op_idx in self.meter.each(0..op_count) {
            let Some(op) = self.operations.get(op_idx) else { continue };
            let op_file = op.file;
            let mut op_uses: Vec<CapabilityUse> = Vec::new();
            for (call_span, ext_idx, arguments) in self.meter.each(&op.extern_calls) {
                self.collect_extern_use(
                    op_file,
                    *call_span,
                    *ext_idx,
                    arguments,
                    &mut op_uses,
                    &mut dynamic_refusals,
                );
            }
            if let Some(bucket) = op_caps.get_mut(op_idx) {
                for u in self.meter.each(&op_uses) {
                    bucket.insert(u.capability_id.clone());
                }
            }
            for u in self.meter.each(op_uses) {
                uses.push(u);
            }
        }
        for op_idx in self.meter.each(0..op_count) {
            let caps_vec: Vec<String> = match op_caps.get(op_idx) {
                Some(set) => self.meter.each(set).cloned().collect(),
                None => Vec::new(),
            };
            if caps_vec.len() > primer_plan::MAX_OPERATION_CAPABILITIES
                && let Some(op) = self.operations.get(op_idx)
            {
                let message = format!(
                    "operation `{}` requires {} distinct capabilities, exceeding the maximum of {}",
                    op.syntax.name.text,
                    caps_vec.len(),
                    primer_plan::MAX_OPERATION_CAPABILITIES
                );
                self.refuse(
                    op.file,
                    op.syntax.name.span,
                    ids::OPERATION_DECLARATION,
                    message,
                    ids::OPERATION_DECLARATION.remedy(),
                );
            }
            if let Some(op) = self.operations.get_mut(op_idx)
                && let Some(desc) = op.descriptor.as_mut()
            {
                desc.required_capabilities = caps_vec;
            }
        }

        for (file, span, message) in self.meter.each(dynamic_refusals) {
            self.refuse(
                file,
                span,
                ids::CAPABILITY_DYNAMIC_ARGUMENT,
                message,
                ids::CAPABILITY_DYNAMIC_ARGUMENT.remedy(),
            );
        }

        let mut imported_libraries: usize = 0;
        for info in self.meter.each(&self.files) {
            if info.is_library() && info.path != super::BUILT_IN_PATH {
                imported_libraries = imported_libraries.saturating_add(1);
            }
        }
        if imported_libraries > MAX_IMPORTED_LIBRARIES {
            let (file, span) = self
                .components
                .get(self.root)
                .map(|c| (c.file, c.syntax.name.span))
                .unwrap_or((0, Span::default()));
            let message = format!(
                "program imports {imported_libraries} libraries, exceeding the maximum of {MAX_IMPORTED_LIBRARIES}"
            );
            self.refuse(file, span, ids::LIMIT_PLAN, message, ids::LIMIT_PLAN.remedy());
        }

        let mut derived: BTreeSet<String> = BTreeSet::new();
        for cap_use in self.meter.each(&uses) {
            derived.insert(cap_use.capability_id.clone());
        }
        if derived.len() > MAX_REQUIRED_CAPABILITIES {
            let (file, span) = self
                .components
                .get(self.root)
                .map(|c| (c.file, c.syntax.name.span))
                .unwrap_or((0, Span::default()));
            let message = format!(
                "program requires {} distinct capabilities, exceeding the maximum of {MAX_REQUIRED_CAPABILITIES}",
                derived.len()
            );
            self.refuse(file, span, ids::LIMIT_PLAN, message, ids::LIMIT_PLAN.remedy());
        }
        self.required_capabilities = self.meter.each(derived).collect();

        if self.declared_capabilities.is_some() || self.catalog.require_declared_capabilities {
            let declared: HashSet<&str> = self
                .meter
                .each(self.declared_capabilities.unwrap_or(&[]))
                .copied()
                .collect();
            for cap_use in self.meter.each(&uses) {
                if !declared.contains(cap_use.capability_id.as_str()) {
                    let message = format!(
                        "`{}` from `{}` requires capability `{}`, which is not listed in `[capabilities].required` in `nux.toml`",
                        cap_use.decl_name, cap_use.lib_path, cap_use.capability_id
                    );
                    self.refuse(
                        cap_use.file,
                        cap_use.span,
                        ids::CAPABILITY_UNDECLARED,
                        message,
                        ids::CAPABILITY_UNDECLARED.remedy(),
                    );
                }
            }
        }
    }

    fn enqueue_step_bodies(
        &self,
        steps: &[Step],
        extern_to_body: &HashMap<usize, usize>,
        send_to_body: &HashMap<usize, usize>,
        reachable_bodies: &mut [bool],
        body_queue: &mut Vec<usize>,
    ) {
        let mut stack: Vec<&[Step]> = vec![steps];
        while let Some(slice) = stack.pop() {
            if !self.meter.charge(1) {
                return;
            }
            for step in self.meter.each(slice) {
                match step {
                    Step::SendInto { ext, .. } => {
                        if let Some(&body_idx) = extern_to_body.get(&ext.0)
                            && let Some(slot) = reachable_bodies.get_mut(body_idx)
                            && !*slot
                        {
                            *slot = true;
                            body_queue.push(body_idx);
                        }
                    }
                    Step::Send { send, .. } => {
                        if let Some(&body_idx) = send_to_body.get(&send.0)
                            && let Some(slot) = reachable_bodies.get_mut(body_idx)
                            && !*slot
                        {
                            *slot = true;
                            body_queue.push(body_idx);
                        }
                    }
                    Step::If { then, otherwise, .. } => {
                        if let Some(other) = otherwise {
                            stack.push(other);
                        }
                        stack.push(then);
                    }
                    Step::Match { cases, .. } => {
                        for case in self.meter.each(cases) {
                            stack.push(&case.steps);
                        }
                    }
                    Step::Assign { .. }
                    | Step::Request { .. }
                    | Step::Clear { .. }
                    | Step::Let { .. }
                    | Step::Action { .. }
                    | Step::Prop { .. }
                    | Step::Refresh { .. }
                    | Step::Fire { .. }
                    | Step::Haptic { .. } => {}
                }
            }
        }
    }

    fn collect_steps_uses(
        &self,
        file: usize,
        steps: &[Step],
        uses: &mut Vec<CapabilityUse>,
        dynamic_refusals: &mut Vec<(usize, Span, String)>,
    ) {
        let mut stack: Vec<&[Step]> = vec![steps];
        while let Some(slice) = stack.pop() {
            if !self.meter.charge(1) {
                return;
            }
            for step in self.meter.each(slice) {
                match step {
                    Step::SendInto { span, ext, arguments, .. } => {
                        self.collect_extern_use(
                            file,
                            *span,
                            ext.0,
                            arguments,
                            uses,
                            dynamic_refusals,
                        );
                    }
                    Step::Send { span, send, arguments } => {
                        self.collect_send_use(
                            file,
                            *span,
                            send.0,
                            arguments,
                            uses,
                            dynamic_refusals,
                        );
                    }
                    Step::If { then, otherwise, .. } => {
                        if let Some(other) = otherwise {
                            stack.push(other);
                        }
                        stack.push(then);
                    }
                    Step::Match { cases, .. } => {
                        for case in self.meter.each(cases) {
                            stack.push(&case.steps);
                        }
                    }
                    Step::Assign { .. }
                    | Step::Request { .. }
                    | Step::Clear { .. }
                    | Step::Let { .. }
                    | Step::Action { .. }
                    | Step::Prop { .. }
                    | Step::Refresh { .. }
                    | Step::Fire { .. }
                    | Step::Haptic { .. } => {}
                }
            }
        }
    }

    fn collect_extern_use(
        &self,
        use_file: usize,
        use_span: Span,
        ext_idx: usize,
        arguments: &[out::Argument],
        uses: &mut Vec<CapabilityUse>,
        dynamic_refusals: &mut Vec<(usize, Span, String)>,
    ) {
        let Some(ext) = self.externs.get(ext_idx) else { return };
        let Some(lib_file) = self.files.get(ext.file) else { return };
        if !lib_file.is_library() {
            return;
        }
        if ext.place == Side::Client
            && let Some(builtin) =
                primer_plan::RequiredCapability::from_extern(lib_file.path, &ext.syntax.name.text)
        {
            uses.push(CapabilityUse {
                capability_id: builtin.id().to_owned(),
                file: use_file,
                span: use_span,
                lib_path: lib_file.path.to_owned(),
                decl_name: ext.syntax.name.text.clone(),
            });
        }
        if let Some(ann) = &ext.capability {
            self.resolve_annotation_at_call(
                use_file,
                use_span,
                lib_file.path,
                &ext.syntax.name.text,
                ann,
                &ext.signature.parameters,
                arguments,
                uses,
                dynamic_refusals,
            );
        }
    }

    fn collect_send_use(
        &self,
        use_file: usize,
        use_span: Span,
        send_idx: usize,
        arguments: &[out::Argument],
        uses: &mut Vec<CapabilityUse>,
        dynamic_refusals: &mut Vec<(usize, Span, String)>,
    ) {
        let Some(send) = self.sends.get(send_idx) else { return };
        let Some(lib_file) = self.files.get(send.file) else { return };
        if !lib_file.is_library() {
            return;
        }
        if send.place == Side::Client
            && let Some(builtin) =
                primer_plan::RequiredCapability::from_extern(lib_file.path, &send.syntax.name.text)
        {
            uses.push(CapabilityUse {
                capability_id: builtin.id().to_owned(),
                file: use_file,
                span: use_span,
                lib_path: lib_file.path.to_owned(),
                decl_name: send.syntax.name.text.clone(),
            });
        }
        if let Some(ann) = &send.capability {
            self.resolve_annotation_at_call(
                use_file,
                use_span,
                lib_file.path,
                &send.syntax.name.text,
                ann,
                &send.signature.parameters,
                arguments,
                uses,
                dynamic_refusals,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_annotation_at_call(
        &self,
        use_file: usize,
        use_span: Span,
        lib_path: &str,
        decl_name: &str,
        ann: &CapabilityAnnotation,
        parameters: &[FieldDecl],
        arguments: &[out::Argument],
        uses: &mut Vec<CapabilityUse>,
        dynamic_refusals: &mut Vec<(usize, Span, String)>,
    ) {
        if let Some(cap_id) = ann.static_id() {
            uses.push(CapabilityUse {
                capability_id: cap_id.to_owned(),
                file: use_file,
                span: use_span,
                lib_path: lib_path.to_owned(),
                decl_name: decl_name.to_owned(),
            });
            return;
        }
        let mut resolved = String::new();
        for segment in self.meter.each(&ann.segments) {
            match segment {
                CapabilitySegment::Literal(lit) => resolved.push_str(lit),
                CapabilitySegment::Param(param_name) => {
                    let param_pos = self
                        .meter
                        .each(parameters.iter().enumerate())
                        .find(|(_, field)| field.name.text == *param_name)
                        .map(|(idx, _)| idx);
                    let Some(param_pos) = param_pos else {
                        return;
                    };
                    let arg = self
                        .meter
                        .each(arguments)
                        .find(|arg| arg.to == To::Parameter(param_pos));
                    let Some(arg) = arg else {
                        dynamic_refusals.push((
                            use_file,
                            use_span,
                            format!(
                                "`{decl_name}` requires static string literal `{param_name}` to derive capability `{}`",
                                ann.pattern
                            ),
                        ));
                        return;
                    };
                    match &arg.value.kind {
                        ExprKind::Text(val) if is_valid_capability_segment(val) => {
                            resolved.push_str(val);
                        }
                        ExprKind::Text(val) => {
                            dynamic_refusals.push((
                                use_file,
                                arg.value.span,
                                format!(
                                    "`{val}` is not a valid capability segment for `{param_name}` in `{}` (expected lowercase letters, digits, `_`, or `-`)",
                                    ann.pattern
                                ),
                            ));
                            return;
                        }
                        _ => {
                            dynamic_refusals.push((
                                use_file,
                                arg.value.span,
                                format!(
                                    "argument `{param_name}` of `{decl_name}` must be a plain quoted string literal so capability `{}` can be derived statically",
                                    ann.pattern
                                ),
                            ));
                            return;
                        }
                    }
                }
            }
        }
        if is_valid_capability_id(&resolved) {
            uses.push(CapabilityUse {
                capability_id: resolved,
                file: use_file,
                span: use_span,
                lib_path: lib_path.to_owned(),
                decl_name: decl_name.to_owned(),
            });
        } else {
            dynamic_refusals.push((
                use_file,
                use_span,
                format!(
                    "resolved capability `{resolved}` from `{}` exceeds limits or is not a valid capability identifier",
                    ann.pattern
                ),
            ));
        }
    }
    fn validate_annotation_params(
        &self,
        ann: &CapabilityAnnotation,
        parameters: &[FieldDecl],
    ) -> Option<String> {
        for segment in self.meter.each(&ann.segments) {
            let CapabilitySegment::Param(param_name) = segment else {
                continue;
            };
            let Some(field) = self
                .meter
                .each(parameters)
                .find(|field| field.name.text == *param_name)
            else {
                return Some(format!(
                    "`@capability {}` references unknown parameter `<{param_name}>`",
                    ann.pattern
                ));
            };
            if field.ty != Ty::Text {
                return Some(format!(
                    "`@capability {}` parameter `<{param_name}>` must have type `string`",
                    ann.pattern
                ));
            }
        }
        None
    }
}
