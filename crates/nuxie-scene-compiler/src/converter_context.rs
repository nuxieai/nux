//! Resolve binding-local converter configuration before native catalog mounting.
//! Definitions remain reusable; only their compiled identities specialize by
//! consuming artboard model. Runtime instances still own their mutable state.
use std::collections::{BTreeMap, BTreeSet};

use crate::animation_lowering::{
    SceneConverterValuePath, SceneDataConverter, SceneDataConverterKind, SceneViewModel,
};
use crate::document_lowering::{DocumentLowering, SceneLoweringDiagnostic};
use crate::SceneViewStyleBinding;

fn local_definitions(converters: &[SceneDataConverter]) -> BTreeSet<String> {
    let mut local: BTreeSet<_> = converters
        .iter()
        .filter(|converter| match &converter.kind {
            SceneDataConverterKind::Math {
                value_path,
                parameter_bindings,
                ..
            } => value_path.as_ref().is_some_and(|path| path.uses_binding_context())
                || parameter_bindings.iter().any(|(_, path)| path.uses_binding_context()),
            SceneDataConverterKind::Scripted { input_bindings, .. }
            | SceneDataConverterKind::Rounder { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::ToString { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::StringPad { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::Interpolate { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::SystemDegsToRads { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::SystemNormalizer { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::Formula { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::StringTrim { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::RangeMap { parameter_bindings: input_bindings, .. } => input_bindings
                .iter()
                .any(|(_, path)| path.uses_binding_context()),
            _ => false,
        })
        .map(|converter| converter.node_id.clone())
        .collect();
    loop {
        let previous = local.len();
        for converter in converters {
            if let SceneDataConverterKind::Group { items } = &converter.kind {
                if items.iter().any(|id| local.contains(id)) {
                    local.insert(converter.node_id.clone());
                }
            }
        }
        if local.len() == previous {
            return local;
        }
    }
}

fn resolve_path(path: &mut SceneConverterValuePath, model: &SceneViewModel) -> Result<(), String> {
    if !path.uses_binding_context() {
        return Ok(());
    }
    if let SceneConverterValuePath::Path {
        view_model_name: Some(name),
        ..
    } = path
    {
        if name != &model.name {
            return Err("relative converter path cannot select a different ViewModel".into());
        }
    }
    *path = SceneConverterValuePath::Scoped {
        view_model_node_id: model.node_id.clone(),
        path: Box::new(path.clone()),
    };
    Ok(())
}

struct Specializer<'a> {
    originals: &'a [SceneDataConverter],
    local: BTreeSet<String>,
    compiled: BTreeMap<(String, String), SceneDataConverter>,
    visiting: BTreeSet<(String, String)>,
}

impl Specializer<'_> {
    fn resolve(&mut self, id: &str, model: Option<&SceneViewModel>) -> Result<String, String> {
        if !self.local.contains(id) {
            return Ok(id.to_string());
        }
        let model =
            model.ok_or_else(|| format!("converter '{id}' requires a binding-local ViewModel"))?;
        let key = (id.to_string(), model.node_id.clone());
        if let Some(compiled) = self.compiled.get(&key) {
            return Ok(compiled.node_id.clone());
        }
        if !self.visiting.insert(key.clone()) {
            return Err(format!("converter group cycle at '{id}'"));
        }
        let mut converter = self
            .originals
            .iter()
            .find(|converter| converter.node_id == id)
            .ok_or_else(|| format!("missing converter '{id}'"))?
            .clone();
        converter.node_id = format!("__binding_converter:{}:{id}:{}", id.len(), model.node_id);
        if self
            .originals
            .iter()
            .any(|original| original.node_id == converter.node_id)
        {
            return Err(format!("converter identity collision for '{id}'"));
        }
        match &mut converter.kind {
            SceneDataConverterKind::Math {
                value_path,
                parameter_bindings,
                ..
            } => {
                if let Some(path) = value_path { resolve_path(path, model)?; }
                for (_, path) in parameter_bindings { resolve_path(path, model)?; }
            },
            SceneDataConverterKind::Scripted { input_bindings, .. }
            | SceneDataConverterKind::Rounder { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::ToString { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::StringPad { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::Interpolate { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::SystemDegsToRads { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::SystemNormalizer { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::Formula { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::StringTrim { parameter_bindings: input_bindings, .. }
            | SceneDataConverterKind::RangeMap { parameter_bindings: input_bindings, .. } => {
                for (_, path) in input_bindings {
                    resolve_path(path, model)?;
                }
            }
            SceneDataConverterKind::Group { items } => {
                for item in items {
                    *item = self.resolve(item, Some(model))?;
                }
            }
            _ => {}
        }
        self.visiting.remove(&key);
        let resolved = converter.node_id.clone();
        self.compiled.insert(key, converter);
        Ok(resolved)
    }

    fn chain(&mut self, ids: &mut [String], model: Option<&SceneViewModel>) -> Result<(), String> {
        for id in ids {
            *id = self.resolve(id, model)?;
        }
        Ok(())
    }
}

pub(crate) fn resolve_converter_contexts(lowering: &mut DocumentLowering) {
    let originals = lowering.converters.clone();
    // Leave malformed catalogs intact for native admission; specialization
    // must not deduplicate conflicting authored definitions into valid output.
    let unique: BTreeSet<_> = originals
        .iter()
        .map(|converter| &converter.node_id)
        .collect();
    if unique.len() != originals.len() {
        return;
    }
    let mut specializer = Specializer {
        local: local_definitions(&originals),
        originals: &originals,
        compiled: BTreeMap::new(),
        visiting: BTreeSet::new(),
    };
    if specializer.local.is_empty() {
        return;
    }
    let mut contexts: BTreeMap<_, _> = lowering
        .artboards
        .iter()
        .filter_map(|artboard| {
            artboard
                .view_model_defaults
                .as_ref()
                .map(|defaults| (artboard.id.clone(), defaults.view_model_node_id.clone()))
        })
        .collect();
    for list in &lowering.list_projections {
        contexts.insert(
            list.item_artboard_id.clone(),
            list.item_view_model_id.clone(),
        );
    }
    let result = (|| -> Result<(), String> {
        for view in &mut lowering.scene_views {
            let model = contexts.get(&view.artboard_id).and_then(|id| {
                lowering
                    .view_models
                    .iter()
                    .find(|model| &model.node_id == id)
            });
            for run in &mut view.text_runs {
                if let Some(binding) = &mut run.binding {
                    specializer.chain(&mut binding.converter_ids, model)?;
                    if let Some(id) = &mut binding.converter_id {
                        *id = specializer.resolve(id, model)?;
                    }
                }
            }
            for binding in [
                &mut view.visibility_binding,
                &mut view.layout_visibility_binding,
            ]
            .into_iter()
            .flatten()
            {
                specializer.chain(&mut binding.converter_ids, model)?;
            }
            if let Some(binding) = &mut view.opacity_binding {
                specializer.chain(&mut binding.converter_ids, model)?;
            }
            for binding in &mut view.transform_bindings {
                specializer.chain(&mut binding.binding.converter_ids, model)?;
            }
            if let Some(binding) = &mut view.list_empty_binding {
                specializer.chain(&mut binding.converter_ids, model)?;
            }
            for binding in &mut view.style_bindings {
                let source = match binding {
                    SceneViewStyleBinding::Number(binding) => &mut binding.source,
                    SceneViewStyleBinding::DirectNumber(binding) => &mut binding.source,
                    SceneViewStyleBinding::Color(binding) => &mut binding.source,
                };
                specializer.chain(&mut source.converter_ids, model)?;
            }
        }
        for list in &mut lowering.list_projections {
            let model = contexts.get(&list.artboard_id).and_then(|id| {
                lowering
                    .view_models
                    .iter()
                    .find(|model| &model.node_id == id)
            });
            specializer.chain(&mut list.converter_ids, model)?;
            if let Some(binding) = &mut list.visibility_binding {
                specializer.chain(&mut binding.converter_ids, model)?;
            }
        }
        Ok(())
    })();
    if let Err(message) = result {
        lowering.diagnostics.push(SceneLoweringDiagnostic {
            code: "converter.binding_context".into(),
            severity: "error".into(),
            message,
            ..Default::default()
        });
        return;
    }
    // Keep original definitions for configuration admission and durable edit
    // ownership. Native mounting materializes only resolved specializations.
    lowering.converter_sources.extend(
        specializer
            .compiled
            .iter()
            .map(|((source, _), converter)| (converter.node_id.clone(), source.clone())),
    );
    lowering
        .converters
        .extend(specializer.compiled.into_values());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation_lowering::SceneConverterMathOperation;

    fn parameterized() -> Vec<SceneDataConverter> {
        vec![
            SceneDataConverter {
                node_id: "add".into(),
                output_type: None,
                kind: SceneDataConverterKind::Math {
                    parameter_bindings: Vec::new(),
                    op: SceneConverterMathOperation::Add,
                    value: None,
                    value_path: Some(SceneConverterValuePath::Ids {
                        path_ids: vec![7.0],
                        is_relative: Some(true),
                        name_based: None,
                    }),
                },
            },
            SceneDataConverter {
                node_id: "group".into(),
                output_type: None,
                kind: SceneDataConverterKind::Group {
                    items: vec!["add".into()],
                },
            },
        ]
    }

    #[test]
    fn reusable_groups_resolve_parameters_against_each_consuming_model() {
        let originals = parameterized();
        let mut resolver = Specializer {
            local: local_definitions(&originals),
            originals: &originals,
            compiled: BTreeMap::new(),
            visiting: BTreeSet::new(),
        };
        let first = SceneViewModel {
            node_id: "one".into(),
            name: "One".into(),
            view_model_path_id: 101,
            ..Default::default()
        };
        let second = SceneViewModel {
            node_id: "two".into(),
            name: "Two".into(),
            view_model_path_id: 202,
            ..Default::default()
        };
        let first_group = resolver.resolve("group", Some(&first)).unwrap();
        let second_group = resolver.resolve("group", Some(&second)).unwrap();
        assert_ne!(first_group, second_group);
        assert_eq!(
            first_group,
            resolver.resolve("group", Some(&first)).unwrap()
        );
        assert_eq!(resolver.compiled.len(), 4);
        for model in ["one", "two"] {
            let converter = &resolver.compiled[&("add".into(), model.into())];
            let SceneDataConverterKind::Math {
                value_path:
                    Some(SceneConverterValuePath::Scoped {
                        view_model_node_id,
                        path,
                    }),
                ..
            } = &converter.kind
            else {
                panic!("math path missing")
            };
            assert_eq!(view_model_node_id, model);
            assert_eq!(
                **path,
                SceneConverterValuePath::Ids {
                    path_ids: vec![7.0],
                    is_relative: Some(true),
                    name_based: None,
                }
            );
        }
        assert_eq!(
            originals,
            parameterized(),
            "authored definitions remain unchanged"
        );
    }

    #[test]
    fn relative_parameters_require_context_and_reject_group_cycles() {
        let mut originals = parameterized();
        originals.push(SceneDataConverter {
            node_id: "cycle".into(),
            output_type: None,
            kind: SceneDataConverterKind::Group {
                items: vec!["add".into(), "cycle".into()],
            },
        });
        let mut resolver = Specializer {
            local: local_definitions(&originals),
            originals: &originals,
            compiled: BTreeMap::new(),
            visiting: BTreeSet::new(),
        };
        assert!(resolver
            .resolve("group", None)
            .unwrap_err()
            .contains("binding-local"));
        assert!(resolver
            .resolve("cycle", Some(&SceneViewModel::default()))
            .unwrap_err()
            .contains("cycle"));
    }
}
