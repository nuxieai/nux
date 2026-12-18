use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Compiler-derived description of the authored vertex position path needed
/// by the editor's execution-backed 3D snapshot evidence. ProductHost consumes
/// this plain metadata and never parses shader source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GpuCanvasSpatialAnalysis {
    pub vertex_locations: Vec<u32>,
    pub transforms: Vec<GpuCanvasTransformBinding>,
    pub analysis_diagnostic: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GpuCanvasTransformBinding {
    pub group: u32,
    pub binding: u32,
    pub byte_offset: u32,
}

pub fn analyze_gpu_canvas_spatial(source: &str) -> GpuCanvasSpatialAnalysis {
    let Ok(module) = naga::front::wgsl::parse_str(source) else {
        return GpuCanvasSpatialAnalysis {
            analysis_diagnostic: Some("spatial.shader_invalid".into()),
            ..Default::default()
        };
    };
    let Some(vertex_entry_index) = module
        .entry_points
        .iter()
        .position(|entry| entry.name == "vs_main" && entry.stage == naga::ShaderStage::Vertex)
    else {
        return GpuCanvasSpatialAnalysis::default();
    };
    let entry = &module.entry_points[vertex_entry_index];
    let (roots, analysis_diagnostic) = vertex_position_roots(&module, &entry.function);
    if analysis_diagnostic.is_some() {
        return GpuCanvasSpatialAnalysis {
            analysis_diagnostic,
            ..Default::default()
        };
    }
    let mut vertex_locations = BTreeSet::new();
    let mut transforms = Vec::new();
    for root in roots {
        let dependency = match direct_position_dependency(root, &module, &entry.function) {
            Ok(dependency) => dependency,
            Err(diagnostic) => {
                return GpuCanvasSpatialAnalysis {
                    analysis_diagnostic: Some(diagnostic.into()),
                    ..Default::default()
                };
            }
        };
        vertex_locations.insert(dependency.0);
        transforms.push(dependency.1);
    }
    transforms.sort();
    transforms.dedup();
    GpuCanvasSpatialAnalysis {
        vertex_locations: vertex_locations.into_iter().collect(),
        transforms,
        analysis_diagnostic: None,
    }
}

fn direct_position_dependency(
    root: naga::Handle<naga::Expression>,
    module: &naga::Module,
    function: &naga::Function,
) -> Result<(u32, GpuCanvasTransformBinding), &'static str> {
    let root = resolve_initialized_local_alias(root, function);
    if matches!(function.expressions[root], naga::Expression::CallResult(_)) {
        return Err("spatial.position_helper_unsupported");
    }
    let naga::Expression::Binary {
        op: naga::BinaryOperator::Multiply,
        left,
        right,
    } = function.expressions[root]
    else {
        return Err("spatial.position_shape_unsupported");
    };
    let left = resolve_initialized_local_alias(left, function);
    let naga::Expression::Load { pointer } = function.expressions[left] else {
        return Err("spatial.position_shape_unsupported");
    };
    let transform = uniform_matrix_pointer(pointer, module, function)
        .ok_or("spatial.position_shape_unsupported")?;

    let right = resolve_initialized_local_alias(right, function);
    let naga::Expression::Compose { ref components, .. } = function.expressions[right] else {
        return Err("spatial.position_shape_unsupported");
    };
    let [position, homogeneous] = components.as_slice() else {
        return Err("spatial.position_shape_unsupported");
    };
    if !expression_is_one_literal(*homogeneous, function) {
        return Err("spatial.position_shape_unsupported");
    }
    let location = direct_float32x3_input_location(*position, module, function)
        .ok_or("spatial.position_shape_unsupported")?;
    Ok((location, transform))
}

fn resolve_initialized_local_alias(
    mut handle: naga::Handle<naga::Expression>,
    function: &naga::Function,
) -> naga::Handle<naga::Expression> {
    let mut visited = BTreeSet::new();
    while visited.insert(handle.index()) {
        let naga::Expression::Load { pointer } = function.expressions[handle] else {
            break;
        };
        let naga::Expression::LocalVariable(local) = function.expressions[pointer] else {
            break;
        };
        let Some(initial) = function.local_variables[local].init else {
            break;
        };
        handle = initial;
    }
    handle
}

fn direct_float32x3_input_location(
    handle: naga::Handle<naga::Expression>,
    module: &naga::Module,
    function: &naga::Function,
) -> Option<u32> {
    let handle = resolve_initialized_local_alias(handle, function);
    match function.expressions[handle] {
        naga::Expression::FunctionArgument(index) => {
            let argument = function.arguments.get(index as usize)?;
            let naga::Binding::Location { location, .. } = argument.binding.as_ref()? else {
                return None;
            };
            type_is_float32x3(argument.ty, module).then_some(*location)
        }
        naga::Expression::AccessIndex { base, index } => {
            let naga::Expression::FunctionArgument(argument_index) = function.expressions[base]
            else {
                return None;
            };
            let argument = function.arguments.get(argument_index as usize)?;
            let naga::TypeInner::Struct { members, .. } = &module.types[argument.ty].inner else {
                return None;
            };
            let member = members.get(index as usize)?;
            let naga::Binding::Location { location, .. } = member.binding.as_ref()? else {
                return None;
            };
            type_is_float32x3(member.ty, module).then_some(*location)
        }
        _ => None,
    }
}

fn type_is_float32x3(ty: naga::Handle<naga::Type>, module: &naga::Module) -> bool {
    matches!(
        module.types[ty].inner,
        naga::TypeInner::Vector {
            size: naga::VectorSize::Tri,
            scalar: naga::Scalar {
                kind: naga::ScalarKind::Float,
                width: 4,
            },
        }
    )
}

fn expression_is_one_literal(
    handle: naga::Handle<naga::Expression>,
    function: &naga::Function,
) -> bool {
    matches!(
        function.expressions[handle],
        naga::Expression::Literal(
            naga::Literal::F32(1.0)
                | naga::Literal::F64(1.0)
                | naga::Literal::I32(1)
                | naga::Literal::U32(1)
                | naga::Literal::AbstractInt(1)
                | naga::Literal::AbstractFloat(1.0)
        )
    )
}

fn vertex_position_roots(
    module: &naga::Module,
    function: &naga::Function,
) -> (Vec<naga::Handle<naga::Expression>>, Option<String>) {
    let Some(result) = function.result.as_ref() else {
        return (Vec::new(), None);
    };
    let position_member = match result.binding.as_ref() {
        Some(naga::Binding::BuiltIn(naga::BuiltIn::Position { .. })) => None,
        _ => match &module.types[result.ty].inner {
            naga::TypeInner::Struct { members, .. } => members.iter().position(|member| {
                matches!(
                    member.binding,
                    Some(naga::Binding::BuiltIn(naga::BuiltIn::Position { .. }))
                )
            }),
            _ => return (Vec::new(), None),
        },
    };
    let mut roots = Vec::new();
    let mut stored_members = BTreeMap::new();
    let mut conditionally_written = BTreeSet::new();
    let mut analysis_diagnostic = None;
    collect_position_returns(
        &function.body,
        function,
        position_member,
        &mut stored_members,
        &mut conditionally_written,
        &mut analysis_diagnostic,
        &mut roots,
    );
    (roots, analysis_diagnostic)
}

fn collect_position_returns(
    block: &naga::Block,
    function: &naga::Function,
    position_member: Option<usize>,
    stored_members: &mut BTreeMap<(usize, u32), naga::Handle<naga::Expression>>,
    conditionally_written: &mut BTreeSet<(usize, u32)>,
    analysis_diagnostic: &mut Option<String>,
    roots: &mut Vec<naga::Handle<naga::Expression>>,
) {
    for statement in block {
        match statement {
            naga::Statement::Store { pointer, value } => {
                if let Some(key) = local_member_pointer(*pointer, function) {
                    stored_members.insert(key, *value);
                }
            }
            naga::Statement::Return { value: Some(value) } => {
                if position_return_key(*value, function, position_member)
                    .is_some_and(|key| conditionally_written.contains(&key))
                {
                    *analysis_diagnostic = Some("spatial.position_control_flow_unsupported".into());
                    continue;
                }
                if let Some(root) =
                    position_return_root(*value, function, position_member, stored_members)
                {
                    roots.push(root);
                }
            }
            naga::Statement::Block(nested) => collect_position_returns(
                nested,
                function,
                position_member,
                stored_members,
                conditionally_written,
                analysis_diagnostic,
                roots,
            ),
            naga::Statement::If { accept, reject, .. } => {
                collect_local_write_keys(accept, function, conditionally_written);
                collect_local_write_keys(reject, function, conditionally_written);
                let mut accepted = stored_members.clone();
                collect_position_returns(
                    accept,
                    function,
                    position_member,
                    &mut accepted,
                    conditionally_written,
                    analysis_diagnostic,
                    roots,
                );
                let mut rejected = stored_members.clone();
                collect_position_returns(
                    reject,
                    function,
                    position_member,
                    &mut rejected,
                    conditionally_written,
                    analysis_diagnostic,
                    roots,
                );
            }
            naga::Statement::Switch { cases, .. } => {
                for case in cases {
                    collect_local_write_keys(&case.body, function, conditionally_written);
                    let mut case_members = stored_members.clone();
                    collect_position_returns(
                        &case.body,
                        function,
                        position_member,
                        &mut case_members,
                        conditionally_written,
                        analysis_diagnostic,
                        roots,
                    );
                }
            }
            naga::Statement::Loop {
                body, continuing, ..
            } => {
                collect_local_write_keys(body, function, conditionally_written);
                collect_local_write_keys(continuing, function, conditionally_written);
                let mut loop_members = stored_members.clone();
                collect_position_returns(
                    body,
                    function,
                    position_member,
                    &mut loop_members,
                    conditionally_written,
                    analysis_diagnostic,
                    roots,
                );
                collect_position_returns(
                    continuing,
                    function,
                    position_member,
                    &mut loop_members,
                    conditionally_written,
                    analysis_diagnostic,
                    roots,
                );
            }
            _ => {}
        }
    }
}

fn collect_local_write_keys(
    block: &naga::Block,
    function: &naga::Function,
    keys: &mut BTreeSet<(usize, u32)>,
) {
    for statement in block {
        match statement {
            naga::Statement::Store { pointer, .. } => {
                if let Some(key) = local_member_pointer(*pointer, function) {
                    keys.insert(key);
                }
            }
            naga::Statement::Block(nested) => collect_local_write_keys(nested, function, keys),
            naga::Statement::If { accept, reject, .. } => {
                collect_local_write_keys(accept, function, keys);
                collect_local_write_keys(reject, function, keys);
            }
            naga::Statement::Switch { cases, .. } => {
                for case in cases {
                    collect_local_write_keys(&case.body, function, keys);
                }
            }
            naga::Statement::Loop {
                body, continuing, ..
            } => {
                collect_local_write_keys(body, function, keys);
                collect_local_write_keys(continuing, function, keys);
            }
            _ => {}
        }
    }
}

fn position_return_key(
    value: naga::Handle<naga::Expression>,
    function: &naga::Function,
    position_member: Option<usize>,
) -> Option<(usize, u32)> {
    let naga::Expression::Load { pointer } = function.expressions[value] else {
        return None;
    };
    let naga::Expression::LocalVariable(local) = function.expressions[pointer] else {
        return None;
    };
    Some((
        local.index(),
        position_member.map_or(u32::MAX, |member| member as u32),
    ))
}

fn position_return_root(
    value: naga::Handle<naga::Expression>,
    function: &naga::Function,
    position_member: Option<usize>,
    stored_members: &BTreeMap<(usize, u32), naga::Handle<naga::Expression>>,
) -> Option<naga::Handle<naga::Expression>> {
    let Some(position_member) = position_member else {
        if let naga::Expression::Load { pointer } = function.expressions[value]
            && let naga::Expression::LocalVariable(local) = function.expressions[pointer]
        {
            return stored_members
                .get(&(local.index(), u32::MAX))
                .copied()
                .or(function.local_variables[local].init);
        }
        return Some(value);
    };
    match &function.expressions[value] {
        naga::Expression::Compose { components, .. } => components.get(position_member).copied(),
        naga::Expression::Load { pointer } => {
            let naga::Expression::LocalVariable(local) = function.expressions[*pointer] else {
                return None;
            };
            let stored = stored_members
                .get(&(local.index(), position_member as u32))
                .copied();
            if stored.is_some() {
                return stored;
            }
            function.local_variables[local].init.and_then(|initial| {
                position_return_root(initial, function, Some(position_member), stored_members)
            })
        }
        _ => None,
    }
}

fn local_member_pointer(
    pointer: naga::Handle<naga::Expression>,
    function: &naga::Function,
) -> Option<(usize, u32)> {
    match function.expressions[pointer] {
        naga::Expression::LocalVariable(local) => Some((local.index(), u32::MAX)),
        naga::Expression::AccessIndex { base, index } => {
            let naga::Expression::LocalVariable(local) = function.expressions[base] else {
                return None;
            };
            Some((local.index(), index))
        }
        _ => None,
    }
}

fn uniform_matrix_pointer(
    pointer: naga::Handle<naga::Expression>,
    module: &naga::Module,
    function: &naga::Function,
) -> Option<GpuCanvasTransformBinding> {
    let mut indices = Vec::new();
    let mut cursor = pointer;
    let global = loop {
        match function.expressions[cursor] {
            naga::Expression::AccessIndex { base, index } => {
                indices.push(index);
                cursor = base;
            }
            naga::Expression::GlobalVariable(global) => break global,
            _ => return None,
        }
    };
    let variable = &module.global_variables[global];
    if variable.space != naga::AddressSpace::Uniform {
        return None;
    }
    let binding = variable.binding.as_ref()?;
    let mut ty = variable.ty;
    let mut byte_offset = 0;
    for index in indices.into_iter().rev() {
        match &module.types[ty].inner {
            naga::TypeInner::Struct { members, .. } => {
                let member = members.get(index as usize)?;
                byte_offset += member.offset;
                ty = member.ty;
            }
            naga::TypeInner::Array { base, stride, .. } => {
                byte_offset += index * stride;
                ty = *base;
            }
            _ => return None,
        }
    }
    let naga::TypeInner::Matrix {
        columns,
        rows,
        scalar,
    } = module.types[ty].inner
    else {
        return None;
    };
    (columns == naga::VectorSize::Quad
        && rows == naga::VectorSize::Quad
        && scalar.kind == naga::ScalarKind::Float)
        .then_some(GpuCanvasTransformBinding {
            group: binding.group,
            binding: binding.binding,
            byte_offset,
        })
}
