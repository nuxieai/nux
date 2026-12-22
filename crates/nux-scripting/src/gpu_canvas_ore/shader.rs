//! Shader entry selection and binding-map layout construction from
//! `src/lua/renderer/lua_gpu.cpp` and `ScriptedShader` in rive_lua_libs.hpp.
use super::*;
use nux_ore_metal::bind_group_layout::{
    bindingMapForEntries, bindingMapForStages, makeBindGroupLayoutFromBindingMap,
};
use nux_ore_metal::shader_module::ShaderModule;
use nux_render_api::GpuCanvasShaderStage;

#[derive(Clone)]
pub(super) struct ShaderEntry {
    pub stage: u8,
    pub logical: String,
    pub physical: String,
    pub module: AnyResourceHandle,
}

#[derive(Clone)]
pub(super) struct Shader {
    pub entries: Vec<ShaderEntry>,
}

pub(super) fn install_tags(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    install_marker_tag(vm, userdata_tags::ORE_SHADER)?;
    install_marker_tag(vm, userdata_tags::ORE_LAYOUT)?;
    Ok(())
}

impl Shader {
    pub fn first_of_stage(&self, stage: ShaderStage) -> Option<&ShaderEntry> {
        self.entries
            .iter()
            .find(|entry| entry.stage == stage_tag(stage))
    }
    fn vertex_module(&self) -> Option<&ShaderModule> {
        self.first_of_stage(ShaderStage::vertex)?
            .module
            .shaderModuleBase()
    }
}

fn stage_tag(stage: ShaderStage) -> u8 {
    match stage {
        ShaderStage::vertex => 0,
        ShaderStage::fragment => 1,
        _ => u8::MAX,
    }
}

/// Target decoding and authenticated artifact preparation stay in the shared
/// RSTB owner. This retains its actual ORE modules, not another plan or device.
pub(super) fn shader_from_existing(shader: crate::gpu_canvas::GpuShader) -> Result<Shader> {
    let module = shader
        .module
        .ok_or_else(|| Error::runtime("shader has no loaded module"))?;
    let mut entries = Vec::with_capacity(shader.entries.len());
    for entry in shader.entries {
        let physical_module = module
            .ore_shader_entry(entry.stage, &entry.physical_entry_point)
            .ok_or_else(|| Error::runtime("shader entry has no loaded ORE module"))?;
        let stage = match entry.stage {
            GpuCanvasShaderStage::Vertex => 0,
            GpuCanvasShaderStage::Fragment => 1,
            GpuCanvasShaderStage::Compute => 2,
        };
        entries.push(ShaderEntry {
            stage,
            logical: entry.logical_entry_point,
            physical: entry.physical_entry_point,
            module: physical_module,
        });
    }
    if entries.is_empty() {
        return Err(Error::runtime("shader has no loaded module"));
    }
    Ok(Shader { entries })
}

pub(super) fn resolve_shader_entry(
    shader: &Shader,
    stage: ShaderStage,
    requested: Option<&str>,
) -> OreResult<ShaderEntry> {
    let requested = requested.filter(|name| !name.is_empty());
    if let Some(entry) = shader.entries.iter().find(|entry| {
        entry.stage == stage_tag(stage) && requested.is_none_or(|name| name == entry.logical)
    }) {
        return Ok(entry.clone());
    }
    let stage_name = match stage {
        ShaderStage::vertex => "vertex",
        ShaderStage::fragment => "fragment",
        _ => "compute",
    };
    if let Some(requested) = requested {
        let available = shader
            .entries
            .iter()
            .filter(|entry| entry.stage == stage_tag(stage))
            .map(|entry| entry.logical.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(ore_runtime_fmt(format_args!(
            "GPUPipeline.new: {stage_name} entry point '{requested}' not found (available: {})",
            if available.is_empty() {
                "<none>"
            } else {
                &available
            }
        )));
    }
    Err(ore_runtime_fmt(format_args!(
        "GPUPipeline.new: {stage_name} shader has no {stage_name} entry point"
    )))
}

pub(super) fn resolve_stage_entry(
    table: &Table,
    loan: &mut Loan<'_>,
    key: &str,
    stage: ShaderStage,
) -> OreResult<Option<(Shader, ShaderEntry)>> {
    let value = ore_get_field_val(table, loan, key)?;
    if matches!(value, Value::Nil) {
        return Ok(None);
    }
    let (module, requested) = match value {
        Value::Table(desc) => (
            ore_get_field_val(&desc, loan, "module")?,
            ore_string(&desc, loan, "entryPoint")?,
        ),
        value => (value, None),
    };
    let shader = match module {
        Value::UserData(value) if value.is::<Shader>() => {
            Some(value.borrow::<Shader>().map_err(ore_err)?.clone())
        }
        _ => None,
    }
    .filter(|shader| !shader.entries.is_empty())
    .ok_or_else(|| {
        ore_runtime_fmt(format_args!(
            "GPUPipeline.new: '{key}' must be a Shader or {{ module = Shader, entryPoint = string? }}"
        ))
    })?;
    let entry = resolve_shader_entry(&shader, stage, requested.as_deref())?;
    Ok(Some((shader, entry)))
}

#[derive(Clone)]
pub(super) struct Layout {
    pub resource: AnyResourceHandle,
}

pub(super) fn auto_layouts(
    context: &mut dyn ContextApi,
    vertex: Option<&ShaderModule>,
    vertex_entry: Option<&str>,
    fragment: Option<&ShaderModule>,
    fragment_entry: Option<&str>,
) -> OreResult<Vec<Option<Layout>>> {
    let binding_map = bindingMapForEntries(vertex, vertex_entry, fragment, fragment_entry);
    let mut seen = [false; kMaxBindGroups as usize];
    for index in 0..binding_map.size() {
        // Groups past the fixed table are ignored, as in the source.
        if let Some(seen) = seen.get_mut(usize::from(binding_map.at(index).group)) {
            *seen = true;
        }
    }
    // One entry per group up to the last group in use; unused groups are None.
    let mut layouts = Vec::new();
    let mut used_len = 0;
    for (group, used) in (0u32..).zip(seen) {
        let layout = if used {
            // Source does not diagnose allocation here: null is passed to
            // pipeline validation for an automatically reflected layout.
            makeBindGroupLayoutFromBindingMap(
                context,
                &binding_map,
                group,
                &[],
                vertex,
                fragment,
                vertex_entry,
                fragment_entry,
            )
            .map(|resource| Layout { resource })
        } else {
            None
        };
        layouts.push(layout);
        if used {
            used_len = layouts.len();
        }
    }
    layouts.truncate(used_len);
    Ok(layouts)
}

pub(super) fn dynamic_ubo_bindings(desc: &Table, loan: &mut Loan<'_>) -> OreResult<Vec<u32>> {
    let mut dynamic = Vec::new();
    if let Some(table) = optional_table(desc, loan, "dynamicUBOs")? {
        for index in 1..=table.raw_len() {
            if dynamic.len() == 16 {
                break;
            }
            if let Some(value) = table
                .lua()
                .coerce_number(ore_raw_get_val(&table, index)?)
                .map_err(ore_err)?
            {
                dynamic.push(value as u32);
            }
        }
    }
    Ok(dynamic)
}

pub(super) fn install(lua: &Lua) -> Result<()> {
    constructor(lua, "GPUBindGroupLayout", |lua, loan, desc| {
        let context = context(lua)?;
        let group = field_u32(&desc, loan, "groupIndex", 0.0)?;
        if group >= kMaxBindGroups {
            return Err(ore_runtime_fmt(format_args!(
                "GPUBindGroupLayout.new: groupIndex must be in [0, {kMaxBindGroups})"
            )));
        }
        let shader = match ore_get_field_val(&desc, loan, "shader")? {
            Value::UserData(value) if value.is::<Shader>() => {
                Some(value.borrow::<Shader>().map_err(ore_err)?.clone())
            }
            _ => None,
        }
        .filter(|shader| !shader.entries.is_empty())
        .ok_or_else(|| {
            ore_runtime("GPUBindGroupLayout.new: 'shader' must be a Shader with a loaded module")
        })?;
        let dynamic = dynamic_ubo_bindings(&desc, loan)?;
        let fragment = match ore_get_field_val(&desc, loan, "fragment")? {
            Value::Nil => None,
            Value::UserData(value) if value.is::<Shader>() => {
                Some(value.borrow::<Shader>().map_err(ore_err)?.clone())
            }
            _ => {
                return Err(ore_runtime(
                    "GPUBindGroupLayout.new: 'fragment' must be a Shader with a @fragment entry point",
                ));
            }
        };
        let fragment_module = if let Some(fragment) = &fragment {
            Some(fragment.first_of_stage(ShaderStage::fragment).ok_or_else(||
                ore_runtime("GPUBindGroupLayout.new: 'fragment' must be a Shader with a @fragment entry point"))?)
                .and_then(|entry| entry.module.shaderModuleBase())
        } else {
            shader
                .first_of_stage(ShaderStage::fragment)
                .or_else(|| shader.first_of_stage(ShaderStage::vertex))
                .and_then(|entry| entry.module.shaderModuleBase())
        };
        let binding_map = bindingMapForStages(shader.vertex_module(), fragment_module);
        let mut context = ore_borrow_ctx_mut(&context)?;
        let resource = makeBindGroupLayoutFromBindingMap(
            &mut *context,
            &binding_map,
            group,
            &dynamic,
            shader.vertex_module(),
            fragment_module,
            None,
            None,
        );
        let Some(resource) = resource else {
            let error = context.lastError();
            context.clearLastError();
            return Err(ore_runtime_fmt(format_args!(
                "GPUBindGroupLayout.new: {}",
                if error.is_empty() { "failed" } else { &error }
            )));
        };
        // Release the context before allocating in the VM: a collection step there
        // can drop other GPU userdata, which must find the context free.
        drop(context);
        create_ore_userdata_box(lua, Layout { resource }, userdata_tags::ORE_LAYOUT)
    })
}
