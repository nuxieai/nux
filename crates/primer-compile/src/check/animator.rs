//! A component's `animator`, as the checker reads it: its one state
//! machine.
//!
//! **Triggers.** `trigger <name>` lines inside `animator` declare named
//! trigger inputs fired by `fire <name>` in component actions and consumed
//! by `to <state> on=<name>`.
//!
//! **Layers.** Each `layer` has a name no other layer of the animator has
//! (`animator.name_twice`), optional `mix=<number>` and `additive=true|false`,
//! and its lines: an `entry`, `any` lines, and states (`state`, `blend`, `mix`).
//!
//! **States.** `state name animation="…"` (with optional `speed=`, `random=`,
//! `reset=`, `entered=`), `blend name by=<number_expr>` (1D blend state), and
//! `mix name` (direct weighted blend state). A `state` with no `animation=`
//! plays nothing and holds each element as it is; a move from it takes no
//! `exit-time=`, as one beneath `entry` or `any` takes none.
//!
//! **Moves.** `to name` beneath a line names a state of the same layer
//! (`animator.state_unknown`), with optional `when=`, `on=<trigger>`,
//! `duration=`, `exit-time=`, and `weight=<pos int>`.
//!
//! **Scope (`animator.reads_outside`).** Animator expressions (`when=`,
//! `blend by=`, `mix weight=`, `layer mix=`) may read only the component's own
//! props, state, and local derives.

use super::expected::{Condition, Expected, Set};
use super::{Checker, Site};
use crate::checked::{
    AnimatorDecl, AnimatorStateDecl, AnimatorStateKind, Blend1DEntry, BlendDirectEntry, Call, Expr, ExprKind, LayerDecl, LayerMix, Mark, MixWeight, MoveDecl, Press, Read, Ty,
};
use crate::hashed::HashSet;
use crate::refusals::{self as ids, Raised, Seen};
use crate::syntax::{self as syn, Span};
use crate::words;

impl<'a> Checker<'a> {
    /// Each component's `animator`, checked once every view is: its
    /// states' animations are the players of the headings resolved next.
    pub(super) fn animators(&mut self) {
        // unmetered: one look at each component, charged as its members
        // were read; each `animator` found is charged as it is checked
        let written: Vec<(usize, usize, &'a syn::Animator)> =
            self.components.iter().enumerate().filter_map(|(component, info)| info.animator_syntax.map(|syntax| (component, info.file, syntax))).collect();
        if written.is_empty() {
            return;
        }
        for (component, file, syntax) in self.meter.each(written) {
            let animator = self.animator(component, file, syntax);
            if let Some(info) = self.components.get_mut(component) {
                info.animator = animator;
            }
        }
    }

    /// One `animator`: none when anything in it is refused, by the reader
    /// or here.
    fn animator(&mut self, component: usize, file: usize, syntax: &'a syn::Animator) -> Option<AnimatorDecl> {
        let before = self.refusals.len();
        let mut triggers: Vec<syn::Name> = Vec::new();
        let mut trigger_names: Vec<&'a str> = Vec::new();
        for (at, trig) in self.meter.each(syntax.triggers.iter().enumerate()) {
            let earlier = syntax.triggers.get(..at).unwrap_or_default();
            if let Some(first) = self.meter.each(earlier).find(|other| other.text == trig.text) {
                self.named_twice(file, words::TRIGGER, trig, first.span, "`animator`");
                continue;
            }
            triggers.push(trig.clone());
            trigger_names.push(trig.text.as_str());
        }
        let mut layers = Vec::new();
        for (at, layer) in self.meter.each(syntax.layers.iter().enumerate()) {
            let earlier = syntax.layers.get(..at).unwrap_or_default();
            if let Some(first) = self.meter.each(earlier).find(|other| other.name.text == layer.name.text) {
                self.named_twice(file, words::LAYER, &layer.name, first.name.span, "`animator`");
                continue;
            }
            let index = layers.len();
            layers.push(self.layer(component, file, index, layer, &trigger_names, syntax.broken));
        }
        if syntax.broken || self.refusals.len() > before {
            return None;
        }
        Some(AnimatorDecl { span: syntax.span, triggers, layers })
    }

    /// A name written twice where each is named once: a second `what`.
    fn named_twice(&mut self, file: usize, what: &str, name: &syn::Name, first: Span, within: &str) {
        let text = name.text.as_str();
        let message = format!("`{text}` names another `{what}` of this {within}: each has a name of its own");
        self.meter.charge(message.len());
        let also = vec![Seen { file, at: first, note: format!("the first `{text}` is here") }];
        self.raise(Raised { also, ..Raised::new(file, name.span, ids::ANIMATOR_NAME_TWICE, message, ids::ANIMATOR_NAME_TWICE.remedy()) });
    }

    /// Refuses any expression inside an `animator` that reads outside the
    /// component's own props, state, and local derives (`animator.reads_outside`).
    fn check_animator_expr(&mut self, component: usize, file: usize, expr: &Expr) {
        let mut seen_derives: HashSet<usize> = HashSet::new();
        let mut seen_functions: HashSet<usize> = HashSet::new();
        let mut stack: Vec<(Span, &Expr)> = vec![(expr.span, expr)];
        while let Some((report_at, current)) = stack.pop() {
            if !self.meter.charge(1) {
                return;
            }
            match &current.kind {
                ExprKind::Read(read) => match read {
                    Read::Prop(_) | Read::State(_) | Read::Parameter(_) | Read::Value { .. } | Read::Let(_) | Read::Matched(_) => {}
                    Read::Derive(derive_idx) => {
                        if seen_derives.insert(*derive_idx) {
                            let val = self
                                .components
                                .get(component)
                                .and_then(|info| info.derive_values.get(*derive_idx))
                                .and_then(Option::as_ref);
                            // Check if this derive reads outside via an iterative copy-free check.
                            if let Some(d_expr) = val {
                                let outside = self.find_outside_in_expr(component, d_expr, &mut seen_derives, &mut seen_functions);
                                if outside {
                                    let message = format!(
                                        "this `{}` expression reads outside its component's own props, state, and local derives",
                                        words::ANIMATOR
                                    );
                                    self.refuse(file, report_at, ids::ANIMATOR_READS_OUTSIDE, message, ids::ANIMATOR_READS_OUTSIDE.remedy());
                                    return;
                                }
                            }
                        }
                    }
                    Read::Resource(_) | Read::Fact(_) | Read::AppOpen | Read::Mutation(_) | Read::Asked(_) => {
                        let message = format!(
                            "this `{}` expression reads outside its component's own props, state, and local derives",
                            words::ANIMATOR
                        );
                        self.refuse(file, current.span, ids::ANIMATOR_READS_OUTSIDE, message, ids::ANIMATOR_READS_OUTSIDE.remedy());
                        return;
                    }
                },
                ExprKind::Call(call) => match call {
                    Call::Since(_)
                    | Call::Env(_)
                    | Call::HasSlot(_)
                    | Call::Pending(_)
                    | Call::Failed(_)
                    | Call::Failure(_)
                    | Call::ReadPending(_)
                    | Call::ReadFailed(_)
                    | Call::ReadFailure(_)
                    | Call::Current(_)
                    | Call::Router(_) => {
                        let message = format!(
                            "this `{}` expression reads outside its component's own props, state, and local derives",
                            words::ANIMATOR
                        );
                        self.refuse(file, current.span, ids::ANIMATOR_READS_OUTSIDE, message, ids::ANIMATOR_READS_OUTSIDE.remedy());
                        return;
                    }
                    Call::Function { function, .. } => {
                        if seen_functions.insert(function.0)
                            && let Some(body) = self.functions.get(function.0).and_then(|f| f.body.as_ref())
                            && self.find_outside_in_expr(component, body, &mut seen_derives, &mut seen_functions)
                        {
                            let message = format!(
                                "this `{}` expression reads outside its component's own props, state, and local derives",
                                words::ANIMATOR
                            );
                            self.refuse(file, current.span, ids::ANIMATOR_READS_OUTSIDE, message, ids::ANIMATOR_READS_OUTSIDE.remedy());
                            return;
                        }
                        current.each_part(&mut |part| stack.push((part.span, part)));
                    }
                    _ => {
                        current.each_part(&mut |part| stack.push((part.span, part)));
                    }
                },
                _ => {
                    current.each_part(&mut |part| stack.push((part.span, part)));
                }
            }
        }
    }

    fn find_outside_in_expr(
        &self,
        component: usize,
        root_expr: &Expr,
        seen_derives: &mut HashSet<usize>,
        seen_functions: &mut HashSet<usize>,
    ) -> bool {
        let mut stack: Vec<&Expr> = vec![root_expr];
        while let Some(current) = stack.pop() {
            if !self.meter.charge(1) {
                return false;
            }
            match &current.kind {
                ExprKind::Read(read) => match read {
                    Read::Prop(_) | Read::State(_) | Read::Parameter(_) | Read::Value { .. } | Read::Let(_) | Read::Matched(_) => {}
                    Read::Derive(idx) => {
                        if seen_derives.insert(*idx)
                            && let Some(d) = self.components.get(component).and_then(|info| info.derive_values.get(*idx)).and_then(Option::as_ref)
                        {
                            stack.push(d);
                        }
                    }
                    Read::Resource(_) | Read::Fact(_) | Read::AppOpen | Read::Mutation(_) | Read::Asked(_) => return true,
                },
                ExprKind::Call(call) => match call {
                    Call::Since(_)
                    | Call::Env(_)
                    | Call::HasSlot(_)
                    | Call::Pending(_)
                    | Call::Failed(_)
                    | Call::Failure(_)
                    | Call::ReadPending(_)
                    | Call::ReadFailed(_)
                    | Call::ReadFailure(_)
                    | Call::Current(_)
                    | Call::Router(_) => return true,
                    Call::Function { function, .. } => {
                        if seen_functions.insert(function.0)
                            && let Some(body) = self.functions.get(function.0).and_then(|f| f.body.as_ref())
                        {
                            stack.push(body);
                        }
                        current.each_part(&mut |part| stack.push(part));
                    }
                    _ => current.each_part(&mut |part| stack.push(part)),
                },
                _ => current.each_part(&mut |part| stack.push(part)),
            }
        }
        false
    }

    /// One layer, the `index`th of its animator.
    fn layer(&mut self, component: usize, file: usize, index: usize, syntax: &'a syn::Layer, triggers: &[&'a str], broken: bool) -> LayerDecl {
        // Parse layer attributes (`mix=`, `additive=`).
        let mut mix: Option<LayerMix> = None;
        let mut additive = false;
        let mut layer_seen: Vec<&str> = Vec::new();
        for attribute in self.meter.each(&syntax.attributes) {
            let written = attribute.name.text.as_str();
            if layer_seen.contains(&written) { // unmetered: at most two settings
                let message = format!("`{written}` is written twice on this `{}` line", words::LAYER);
                self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                continue;
            }
            layer_seen.push(written);
            match written {
                words::MIX => {
                    let mut cx = self.cx(Site::Component(component));
                    let value = self.value(&mut cx, &attribute.value, &Ty::Number, Expected::declared(Set::State, file, &attribute.name));
                    self.check_animator_expr(component, file, &value);
                    mix = Some(match const_number(&value) {
                        Some(n) => LayerMix::Literal(n),
                        None => LayerMix::Expr(value),
                    });
                }
                words::ADDITIVE => match bool_literal(&attribute.value) {
                    Some(b) => additive = b,
                    None => {
                        let message = format!("`{written}` takes `true` or `false`");
                        self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                },
                _ => {
                    let message = format!("`{written}` is not written on a `{}` line, which takes `{}=` and `{}=`", words::LAYER, words::MIX, words::ADDITIVE);
                    self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                }
            }
        }

        // Its states by name first (`state`, `blend`, `mix`), so a `to` may name one written later.
        let mut names: Vec<&'a str> = Vec::new();
        let state_name = |kind: &'a syn::AnimatorLineKind| match kind {
            syn::AnimatorLineKind::State(n) | syn::AnimatorLineKind::Blend(n) | syn::AnimatorLineKind::Mix(n) => Some(n),
            syn::AnimatorLineKind::Entry | syn::AnimatorLineKind::Any => None,
        };
        for line in self.meter.each(&syntax.lines) {
            let Some(name) = state_name(&line.kind) else { continue };
            let found = self.meter.each(&syntax.lines).find_map(|other| {
                state_name(&other.kind)
                    .filter(|other_n| other_n.text == name.text && other_n.span != name.span && other_n.span.start < name.span.start)
                    .map(|other_n| other_n.span)
            });
            match found {
                Some(first) => self.named_twice(file, words::STATE, name, first, &format!("`{} {}`", words::LAYER, syntax.name.text)),
                None => names.push(name.text.as_str()),
            }
        }

        let (mut entry, mut any, mut states) = (Vec::new(), Vec::new(), Vec::new());
        let (mut entry_random, mut entry_reset) = (None, None);
        let (mut any_random, mut any_reset) = (None, None);
        let mut entered: Option<Span> = None;
        for line in self.meter.each(&syntax.lines) {
            match &line.kind {
                syn::AnimatorLineKind::Entry | syn::AnimatorLineKind::Any => {
                    let is_entry = line.kind == syn::AnimatorLineKind::Entry;
                    let word = if is_entry { words::ENTRY } else { words::ANY };
                    if is_entry {
                        if let Some(first) = entered {
                            let message = format!("this `{}` has an `{}` line already: a layer starts in one place", words::LAYER, words::ENTRY);
                            let also = vec![Seen { file, at: first, note: format!("the first `{}` is here", words::ENTRY) }];
                            self.raise(Raised { also, ..Raised::new(file, line.word, ids::ANIMATOR_NO_ENTRY, message, ids::ANIMATOR_NO_ENTRY.remedy()) });
                            continue;
                        }
                        entered = Some(line.word);
                    }
                    let mut seen: Vec<&str> = Vec::new();
                    for attribute in self.meter.each(&line.attributes) {
                        let name = attribute.name.text.as_str();
                        if seen.contains(&name) { // unmetered: few settings
                            let message = format!("`{name}` is written twice on this line");
                            self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                            continue;
                        }
                        seen.push(name);
                        if name == words::STATE_ACTION {
                            let message = format!(
                                "`{word}` plays nothing and starts nothing, so it runs no action: `{}=` goes on the line of the `{}` that runs it",
                                words::STATE_ACTION,
                                words::STATE
                            );
                            self.refuse(file, attribute.name.span, ids::ANIMATOR_ACTION_PLACE, message, ids::ANIMATOR_ACTION_PLACE.remedy());
                        } else if name == words::RANDOM {
                            match bool_literal(&attribute.value) {
                                Some(b) => {
                                    if is_entry { entry_random = Some(b); } else { any_random = Some(b); }
                                }
                                None => {
                                    let message = format!("`{name}` takes `true` or `false`");
                                    self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                                }
                            }
                        } else if name == words::RESET {
                            match bool_literal(&attribute.value) {
                                Some(b) => {
                                    if is_entry { entry_reset = Some(b); } else { any_reset = Some(b); }
                                }
                                None => {
                                    let message = format!("`{name}` takes `true` or `false`");
                                    self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                                }
                            }
                        } else {
                            let message = format!("`{name}` is not written on an `{word}` line, which takes `{}=`, `{}=`, and `{}` lines beneath it", words::RANDOM, words::RESET, words::MOVE_TO);
                            self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                        }
                    }
                    let mut moves = self.moves(component, file, &names, triggers, &line.moves, broken, Some(Playless::Line(word)));
                    if is_entry {
                        if line.moves.is_empty() {
                            let message = format!("this `{}` moves to no state: the `{}` lines beneath it say the state the layer starts in", words::ENTRY, words::MOVE_TO);
                            self.refuse(file, line.word, ids::ANIMATOR_NO_ENTRY, message, ids::ANIMATOR_NO_ENTRY.remedy());
                        }
                        let mut seen_when = false;
                        for one in self.meter.each(moves.iter_mut()) {
                            if one.when.is_some() {
                                seen_when = true;
                            } else if seen_when && one.on.is_none() {
                                one.when = Some(Expr { span: one.span, ty: Ty::Boolean, kind: ExprKind::Boolean(true) });
                            }
                        }
                        entry.extend(moves);
                    } else {
                        any.extend(moves);
                    }
                }
                syn::AnimatorLineKind::State(name) => {
                    let place = names.iter().position(|one| *one == name.text); // unmetered
                    if let Some(state) = self.state(component, file, index, place, name, line, (&names, triggers, broken)) {
                        states.push(state);
                    }
                }
                syn::AnimatorLineKind::Blend(name) => {
                    let place = names.iter().position(|one| *one == name.text); // unmetered
                    if let Some(state) = self.blend_state(component, file, index, place, name, line, (&names, triggers, broken)) {
                        states.push(state);
                    }
                }
                syn::AnimatorLineKind::Mix(name) => {
                    let place = names.iter().position(|one| *one == name.text); // unmetered
                    if let Some(state) = self.mix_state(component, file, index, place, name, line, (&names, triggers, broken)) {
                        states.push(state);
                    }
                }
            }
        }
        if entered.is_none() && !broken {
            let message = format!("`{} {}` has no `{}` line: its `{}` lines say the state the layer starts in", words::LAYER, syntax.name.text, words::ENTRY, words::MOVE_TO);
            self.refuse(file, syntax.name.span, ids::ANIMATOR_NO_ENTRY, message, ids::ANIMATOR_NO_ENTRY.remedy());
        }
        LayerDecl {
            span: syntax.span,
            name: syntax.name.clone(),
            mix,
            additive,
            entry_random,
            entry_reset,
            any_random,
            any_reset,
            entry,
            any,
            states,
        }
    }

    /// Check an animation attribute on an animator state/blend/mix entry.
    fn animator_animation(&mut self, file: usize, attribute: &'a syn::Attribute, layer: usize, place: usize) -> Option<crate::checked::Animation> {
        let mut played = self.animation(file, attribute, words::STATE, None, false, None)?;
        let block = self.keyframes.get(played.keyframes).and_then(|info| info.checked.as_ref())?;
        if block.headings.is_empty() && !(block.frames.is_empty() && block.has_haptics()) {
            let block = block.name.text.clone();
            let message = format!("`{block}` has no headings, and a state moves the elements of the view its block names: each under its quoted `id`");
            self.meter.charge(message.len());
            self.refuse(file, attribute.value.span, ids::ANIMATOR_FLAT_BLOCK, message, ids::ANIMATOR_FLAT_BLOCK.remedy());
            return None;
        }
        if played.delay > 0.0 {
            let message = "a state's animation starts when the state does, so it is written with no delay".to_string();
            self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
            return None;
        }
        played.state = Some((layer, place));
        Some(played)
    }

    /// One plain `state` line, at `place` among its layer's `names`.
    #[allow(clippy::too_many_arguments)]
    fn state(
        &mut self,
        component: usize,
        file: usize,
        layer: usize,
        place: Option<usize>,
        name: &'a syn::Name,
        line: &'a syn::AnimatorLine,
        (names, triggers, broken): (&[&'a str], &[&'a str], bool),
    ) -> Option<AnimatorStateDecl> {
        let (mut animation, mut entered): (Option<&'a syn::Attribute>, Option<Press>) = (None, None);
        let (mut speed, mut random, mut reset) = (None, None, None);
        let mut seen: Vec<&str> = Vec::new();
        for attribute in self.meter.each(&line.attributes) {
            let written = attribute.name.text.as_str();
            if seen.contains(&written) { // unmetered: a line's few settings
                let message = format!("`{written}` is written twice on this line");
                self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                continue;
            }
            seen.push(written);
            match written {
                words::ANIMATION => animation = Some(attribute),
                words::STATE_ACTION => entered = self.press(component, &attribute.value),
                words::SPEED => match number_literal(&attribute.value) {
                    Some(v) if v.is_finite() => speed = Some(v as f32),
                    _ => {
                        let message = format!("`{written}` takes a number, such as `1.5`");
                        self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                },
                words::RANDOM => match bool_literal(&attribute.value) {
                    Some(b) => random = Some(b),
                    None => {
                        let message = format!("`{written}` takes `true` or `false`");
                        self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                },
                words::RESET => match bool_literal(&attribute.value) {
                    Some(b) => reset = Some(b),
                    None => {
                        let message = format!("`{written}` takes `true` or `false`");
                        self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                },
                words::MOVE_WHEN | words::MOVE_DURATION | words::EXIT_TIME | words::MOVE_ON | words::WEIGHT => {
                    let message = format!("`{written}` goes on a `{}` line beneath the state, which it sets", words::MOVE_TO);
                    self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                }
                _ => {
                    let message = format!("`{written}` is not written on a `{}` line, which takes `{}=`, `{}=`, `{}=`, `{}=`, and `{}=`", words::STATE, words::ANIMATION, words::STATE_ACTION, words::SPEED, words::RANDOM, words::RESET);
                    self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                }
            }
        }
        // A state with no `animation=` plays nothing: it holds each element
        // as it is, so a move from it has no animation to wait through.
        let playless = animation.is_none().then(|| Playless::State(name.text.as_str()));
        let moves = self.moves(component, file, names, triggers, &line.moves, broken, playless);
        let kind = match animation {
            Some(attribute) => AnimatorStateKind::Animation { animation: self.animator_animation(file, attribute, layer, place?)?, speed },
            None => {
                place?;
                AnimatorStateKind::Empty { speed }
            }
        };
        Some(AnimatorStateDecl {
            span: line.span,
            name: name.clone(),
            kind,
            entered,
            random,
            reset,
            moves,
        })
    }

    /// One `blend <name> by=<number_expr>` state.
    #[allow(clippy::too_many_arguments)]
    fn blend_state(
        &mut self,
        component: usize,
        file: usize,
        layer: usize,
        place: Option<usize>,
        name: &'a syn::Name,
        line: &'a syn::AnimatorLine,
        (names, triggers, broken): (&[&'a str], &[&'a str], bool),
    ) -> Option<AnimatorStateDecl> {
        let (mut by_attr, mut entered): (Option<&'a syn::Attribute>, Option<Press>) = (None, None);
        let (mut random, mut reset) = (None, None);
        let mut seen: Vec<&str> = Vec::new();
        for attribute in self.meter.each(&line.attributes) {
            let written = attribute.name.text.as_str();
            if seen.contains(&written) { // unmetered
                let message = format!("`{written}` is written twice on this line");
                self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                continue;
            }
            seen.push(written);
            match written {
                words::BY => by_attr = Some(attribute),
                words::STATE_ACTION => entered = self.press(component, &attribute.value),
                words::RANDOM => match bool_literal(&attribute.value) {
                    Some(b) => random = Some(b),
                    None => {
                        let message = format!("`{written}` takes `true` or `false`");
                        self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                },
                words::RESET => match bool_literal(&attribute.value) {
                    Some(b) => reset = Some(b),
                    None => {
                        let message = format!("`{written}` takes `true` or `false`");
                        self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                },
                _ => {
                    let message = format!("`{written}` is not written on a `{}` line, which takes `{}=`, `{}=`, `{}=`, and `{}=`", words::BLEND, words::BY, words::STATE_ACTION, words::RANDOM, words::RESET);
                    self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                }
            }
        }
        let moves = self.moves(component, file, names, triggers, &line.moves, broken, None);
        let Some(by_attr) = by_attr else {
            let message = format!("`{} {}` needs `{}=<number>` to drive its 1D blend", words::BLEND, name.text, words::BY);
            self.refuse(file, name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
            return None;
        };
        let mut cx = self.cx(Site::Component(component));
        let by = self.value(&mut cx, &by_attr.value, &Ty::Number, Expected::declared(Set::State, file, &by_attr.name));
        self.check_animator_expr(component, file, &by);

        let place = place?;
        let mut entries = Vec::new();
        for entry in self.meter.each(&line.entries) {
            let Some((pos_val, _)) = entry.position else { continue };
            let mut anim_attr = None;
            for attr in self.meter.each(&entry.attributes) {
                if attr.name.text == words::ANIMATION {
                    anim_attr = Some(attr);
                } else {
                    let message = format!("`{}` is not written on a `{}` entry, which takes `{}=`", attr.name.text, words::BLEND, words::ANIMATION);
                    self.refuse(file, attr.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                }
            }
            let Some(attr) = anim_attr else {
                let message = format!("this `{}` entry needs `{}=\"...\"`", words::BLEND, words::ANIMATION);
                self.refuse(file, entry.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                continue;
            };
            if let Some(played) = self.animator_animation(file, attr, layer, place) {
                entries.push(Blend1DEntry { span: entry.span, position: pos_val as f32, animation: played });
            }
        }
        if entries.is_empty() && !broken {
            let message = format!("`{} {}` has no blend entries beneath it", words::BLEND, name.text);
            self.refuse(file, name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
            return None;
        }
        Some(AnimatorStateDecl {
            span: line.span,
            name: name.clone(),
            kind: AnimatorStateKind::Blend1D { by, entries },
            entered,
            random,
            reset,
            moves,
        })
    }

    /// One `mix <name>` direct-blend state.
    #[allow(clippy::too_many_arguments)]
    fn mix_state(
        &mut self,
        component: usize,
        file: usize,
        layer: usize,
        place: Option<usize>,
        name: &'a syn::Name,
        line: &'a syn::AnimatorLine,
        (names, triggers, broken): (&[&'a str], &[&'a str], bool),
    ) -> Option<AnimatorStateDecl> {
        let (mut entered, mut random, mut reset): (Option<Press>, Option<bool>, Option<bool>) = (None, None, None);
        let mut seen: Vec<&str> = Vec::new();
        for attribute in self.meter.each(&line.attributes) {
            let written = attribute.name.text.as_str();
            if seen.contains(&written) { // unmetered
                let message = format!("`{written}` is written twice on this line");
                self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                continue;
            }
            seen.push(written);
            match written {
                words::STATE_ACTION => entered = self.press(component, &attribute.value),
                words::RANDOM => match bool_literal(&attribute.value) {
                    Some(b) => random = Some(b),
                    None => {
                        let message = format!("`{written}` takes `true` or `false`");
                        self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                },
                words::RESET => match bool_literal(&attribute.value) {
                    Some(b) => reset = Some(b),
                    None => {
                        let message = format!("`{written}` takes `true` or `false`");
                        self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                },
                _ => {
                    let message = format!("`{written}` is not written on a `{}` line, which takes `{}=`, `{}=`, and `{}=`", words::MIX, words::STATE_ACTION, words::RANDOM, words::RESET);
                    self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                }
            }
        }
        let moves = self.moves(component, file, names, triggers, &line.moves, broken, None);
        let place = place?;
        let mut entries = Vec::new();
        for entry in self.meter.each(&line.entries) {
            let (mut anim_attr, mut weight_attr) = (None, None);
            for attr in self.meter.each(&entry.attributes) {
                match attr.name.text.as_str() {
                    words::ANIMATION => anim_attr = Some(attr),
                    words::WEIGHT => weight_attr = Some(attr),
                    other => {
                        let message = format!("`{other}` is not written on a `{}` entry, which takes `{}=` and `{}=`", words::MIX, words::ANIMATION, words::WEIGHT);
                        self.refuse(file, attr.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                }
            }
            let Some(attr) = anim_attr else {
                let message = format!("this `{}` entry needs `{}=\"...\"`", words::MIX, words::ANIMATION);
                self.refuse(file, entry.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                continue;
            };
            let Some(w_attr) = weight_attr else {
                let message = format!("this `{}` entry needs `{}=<number>`", words::MIX, words::WEIGHT);
                self.refuse(file, entry.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                continue;
            };
            let mut cx = self.cx(Site::Component(component));
            let w_expr = self.value(&mut cx, &w_attr.value, &Ty::Number, Expected::declared(Set::State, file, &w_attr.name));
            self.check_animator_expr(component, file, &w_expr);
            let weight = match const_number(&w_expr) {
                Some(n) => MixWeight::Literal(n as f32),
                None => MixWeight::Expr(w_expr),
            };
            if let Some(played) = self.animator_animation(file, attr, layer, place) {
                entries.push(BlendDirectEntry { span: entry.span, animation: played, weight });
            }
        }
        if entries.is_empty() && !broken {
            let message = format!("`{} {}` has no mix entries beneath it", words::MIX, name.text);
            self.refuse(file, name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
            return None;
        }
        Some(AnimatorStateDecl {
            span: line.span,
            name: name.clone(),
            kind: AnimatorStateKind::BlendDirect { entries },
            entered,
            random,
            reset,
            moves,
        })
    }

    /// The `to` lines beneath a line of a layer whose states are `names`.
    #[allow(clippy::too_many_arguments)]
    fn moves(
        &mut self,
        component: usize,
        file: usize,
        names: &[&'a str],
        triggers: &[&'a str],
        written: &'a [syn::Move],
        broken: bool,
        playless: Option<Playless<'_>>,
    ) -> Vec<MoveDecl> {
        let mut moves = Vec::new();
        for one in self.meter.each(written) {
            let to = names.iter().position(|name| *name == one.to.text); // unmetered
            let Some(to) = to else {
                if broken {
                    continue;
                }
                let known = if names.is_empty() { format!("this layer has no `{}`", words::STATE) } else { format!("its states are {}", words::either(names)) };
                let message = format!("no `{}` of this layer is named `{}`: {known}", words::STATE, one.to.text);
                self.meter.charge(message.len());
                self.refuse(file, one.to.span, ids::ANIMATOR_STATE_UNKNOWN, message, ids::ANIMATOR_STATE_UNKNOWN.remedy());
                continue;
            };
            let (mut when, mut on, mut duration, mut exit_time, mut weight) = (None, None, 0.0, None, None);
            let mut seen: Vec<&str> = Vec::new();
            for attribute in self.meter.each(&one.attributes) {
                let written = attribute.name.text.as_str();
                if seen.contains(&written) { // unmetered
                    let message = format!("`{written}` is written twice on this line");
                    self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    continue;
                }
                seen.push(written);
                match written {
                    words::MOVE_WHEN => {
                        let mut cx = self.cx(Site::Component(component));
                        let cond = self.condition(&mut cx, &attribute.value, Condition::Move);
                        self.check_animator_expr(component, file, &cond);
                        when = Some(cond);
                    }
                    words::MOVE_ON => match &attribute.value.kind {
                        syn::ExprKind::Name(trig_name) => match triggers.iter().position(|t| *t == trig_name.as_str()) {
                            Some(idx) => on = Some(idx),
                            None => {
                                let message = format!("no `{}` of this `{}` is named `{trig_name}`", words::TRIGGER, words::ANIMATOR);
                                self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                            }
                        },
                        _ => {
                            let message = format!("`{written}` takes the bare name of a `{}` declared in this `{}`", words::TRIGGER, words::ANIMATOR);
                            self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                        }
                    },
                    words::MOVE_DURATION => match time(&attribute.value) {
                        Some(time) => duration = time,
                        None => {
                            let message = format!("`{written}` takes a time, such as `200ms`: how long the two states mix");
                            self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                        }
                    },
                    words::WEIGHT => match number_literal(&attribute.value) {
                        Some(n) if n.is_finite() && n >= 1.0 && n.fract() == 0.0 && n <= f64::from(u32::MAX) => {
                            weight = Some(n as u32);
                        }
                        _ => {
                            let message = format!("`{written}` takes a positive whole number, such as `3`");
                            self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                        }
                    },
                    words::EXIT_TIME if playless.is_some() => {
                        let message = playless.map(|line| line.exit_time(written)).unwrap_or_default();
                        self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                    words::EXIT_TIME => match &attribute.value.kind {
                        syn::ExprKind::Percent(percent) if *percent >= 0.0 => exit_time = Some(Mark::Percent(percent.min(crate::checked::LAST_FRAME))),
                        _ => match time(&attribute.value) {
                            Some(time) => exit_time = Some(Mark::Time(time)),
                            None => {
                                let message = format!("`{written}` takes a percent of the state's animation, such as `100%` for one play, or a time such as `300ms`");
                                self.refuse(file, attribute.value.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                            }
                        },
                    },
                    _ => {
                        let message = format!("`{written}` is not written on a `{}` line, which takes `{}=`, `{}=`, `{}=`, `{}=`, and `{}=`", words::MOVE_TO, words::MOVE_WHEN, words::MOVE_ON, words::MOVE_DURATION, words::EXIT_TIME, words::WEIGHT);
                        self.refuse(file, attribute.name.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                }
            }
            moves.push(MoveDecl { span: one.span, to, when, on, duration, exit_time, weight });
        }
        moves
    }
}

/// The line above a `to` that plays no animation, so the move has none to
/// wait through: `entry` or `any`, or a `state` with no `animation=`.
#[derive(Clone, Copy)]
enum Playless<'n> {
    Line(&'n str),
    State(&'n str),
}

impl Playless<'_> {
    /// Why `exit-time=` (`written`) is refused on a move from this line.
    fn exit_time(self, written: &str) -> String {
        match self {
            Self::Line(word) => format!(
                "`{written}` waits through the animation of the state a move leaves, and `{word}` plays none: it goes on a `{}` line beneath a `{}`",
                words::MOVE_TO,
                words::STATE
            ),
            Self::State(state) => format!(
                "`{written}` waits through the animation of the state a move leaves, and `{} {state}` plays none: it waits once the state plays a block with `{}=`",
                words::STATE,
                words::ANIMATION
            ),
        }
    }
}

fn bool_literal(value: &syn::Expr) -> Option<bool> {
    match value.kind {
        syn::ExprKind::Boolean(b) => Some(b),
        _ => None,
    }
}

fn number_literal(value: &syn::Expr) -> Option<f64> {
    match &value.kind {
        syn::ExprKind::Number(n) => Some(*n),
        syn::ExprKind::Negative(inner) => match inner.kind {
            syn::ExprKind::Number(n) => Some(-n),
            _ => None,
        },
        _ => None,
    }
}

fn const_number(expr: &Expr) -> Option<f64> {
    match &expr.kind {
        ExprKind::Number(n) => Some(*n),
        ExprKind::Negative(inner) => match inner.kind {
            ExprKind::Number(n) => Some(-n),
            _ => None,
        },
        _ => None,
    }
}

/// A time written out, `200ms` or `0.3s`, in milliseconds, 0 or more.
fn time(value: &syn::Expr) -> Option<f64> {
    let ms = match &value.kind {
        syn::ExprKind::Duration { count, unit: syn::Unit::Milliseconds } => f64::from(*count),
        syn::ExprKind::Duration { count, unit: syn::Unit::Seconds } => f64::from(*count) * 1000.0,
        syn::ExprKind::Time { value, unit: syn::Unit::Milliseconds } => *value,
        syn::ExprKind::Time { value, unit: syn::Unit::Seconds } => *value * 1000.0,
        _ => return None,
    };
    Some(ms.min(crate::checked::LAST_FRAME))
}
