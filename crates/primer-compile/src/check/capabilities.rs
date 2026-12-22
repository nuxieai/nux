//! Checker phase for metadata-driven `@capability` annotations, static
//! capability derivation across production extern calls and library resource
//! reads, and `[capabilities].required` compile-time enforcement.

use std::collections::BTreeSet;

use crate::hashed::{HashMap, HashSet};

use crate::capabilities::{
    CapabilityAnnotation, CapabilitySegment, is_valid_capability_id, is_valid_capability_segment,
    parse_capability_annotations,
};
use crate::checked::{self as out, ExprKind, FieldDecl, Step, To, Ty};
use crate::refusals as ids;
use crate::syntax::{Side, Span};

use super::Checker;

struct CapabilityUse {
    capability_id: String,
    file: usize,
    span: Span,
    lib_path: String,
    decl_name: String,
}

impl<'a> Checker<'a> {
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

    /// Walks all production library resource reads, `source` reads, `send`
    /// calls, and host `tag` uses (including external library components
    /// transitively imported by production files) to derive
    /// [`Self::required_capabilities`] and enforce
    /// `used_capabilities ⊆ declared_capabilities` whenever capability
    /// enforcement is active.
    pub(super) fn check_capabilities(&mut self, paths: &HashMap<String, usize>) {
        // Compute production-reachable files (non-library, non-test source files
        // plus any external library files they transitively import). This
        // ensures wrapper components in external libraries cannot bypass
        // capability derivation while test-only imports stay excluded.
        let mut production_files = vec![false; self.files.len()]; // unmetered: one bool per loaded file
        let mut queue: Vec<usize> = Vec::new();
        for idx in self.meter.each(0..self.files.len()) {
            if self.files.get(idx).is_some_and(|f| !f.is_library() && !f.test_file) {
                if let Some(slot) = production_files.get_mut(idx) {
                    *slot = true;
                }
                queue.push(idx);
            }
        }
        while let Some(file_idx) = queue.pop() {
            if !self.meter.charge(1) {
                break;
            }
            let Some(syntax) = self.files.get(file_idx).map(|f| f.syntax) else { continue };
            for used in self.meter.each(&syntax.uses) {
                let Some(&target) = paths.get(&used.from.text) else { continue };
                if self.files.get(target).is_some_and(|f| f.shipped || f.test_file) {
                    continue;
                }
                if let Some(slot) = production_files.get_mut(target)
                    && !*slot
                {
                    *slot = true;
                    queue.push(target);
                }
            }
        }
        let is_production = |file_idx: usize| production_files.get(file_idx).copied().unwrap_or(false);

        let mut uses: Vec<CapabilityUse> = Vec::new();
        let mut dynamic_refusals: Vec<(usize, Span, String)> = Vec::new();

        // 1. Production reads of library `resource` declarations.
        for &(use_file, use_span, component_opt, res_idx) in self.meter.each(&self.resource_reads) {
            if !is_production(use_file) {
                continue;
            }
            if let Some(comp_idx) = component_opt
                && self.components.get(comp_idx).is_some_and(|c| c.recording.is_some())
            {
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
                uses.push(CapabilityUse {
                    capability_id: cap_id.to_owned(),
                    file: use_file,
                    span: use_span,
                    lib_path: lib_file.path.to_owned(),
                    decl_name: res.syntax.name.text.clone(),
                });
            }
        }

        // 2. Root `resource = source(...)` reads, component action steps, and host tags.
        let component_count = self.components.len();
        for comp_idx in self.meter.each(0..component_count) {
            let Some(comp) = self.components.get(comp_idx) else { continue };
            if comp.recording.is_some() {
                continue;
            }
            let comp_file = comp.file;
            if !is_production(comp_file) {
                continue;
            }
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

        // 3. `send server` bodies.
        for body in self.meter.each(&self.bodies) {
            let Some(checked) = body.checked.as_ref() else { continue };
            let body_file = match checked.of {
                out::StepsOf::Extern(ext) => self.externs.get(ext.0).map(|e| e.file),
                out::StepsOf::Send(send) => self.sends.get(send.0).map(|s| s.file),
            };
            let Some(body_file) = body_file else { continue };
            if !is_production(body_file) {
                continue;
            }
            self.collect_steps_uses(
                body_file,
                &checked.steps,
                &mut uses,
                &mut dynamic_refusals,
            );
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

        let mut derived: BTreeSet<String> = BTreeSet::new();
        for cap_use in self.meter.each(&uses) {
            derived.insert(cap_use.capability_id.clone());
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
