//! Direct port of pinned `src/lua/renderer/lua_mesh.cpp`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{Error, Lua, Result, with_lent_vm_result};

use super::host_memory_budget::{HostMemoryCharge, grown_capacity};
use super::userdata_tags::{
    self, HostFn, borrow_tagged, borrow_tagged_mut, check_tagged_userdata, get_arg,
    install_method_table_tag, push_tagged_userdata,
};

use nux_render_api::{
    Factory as RenderFactory, ImageMeshInstanceData, ImageMeshInstancesHandle, RenderBuffer,
    RenderBufferFlags, RenderBufferType, Vec2D,
};

/// Host bytes one vertex slot holds: the staged `Vec2D` and its mirror in
/// the render buffer `update` makes.
const VERTEX_SLOT_BYTES: usize = 2 * std::mem::size_of::<Vec2D>();
/// Host bytes one triangle-index slot holds: the staged `u16` and its mirror.
const INDEX_SLOT_BYTES: usize = 2 * std::mem::size_of::<u16>();

struct MeshTagsInstalled;

fn ensure_mesh_tags(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<MeshTagsInstalled>().is_some() {
        return Ok(());
    }
    install_method_table_tag(
        vm,
        userdata_tags::VERTEX_BUFFER,
        &[
            ("reset", vertex_buffer_reset as HostFn),
            ("add", vertex_buffer_add),
        ],
        &[("__namecall", vertex_buffer_namecall)],
    )?;
    install_method_table_tag(
        vm,
        userdata_tags::TRIANGLE_BUFFER,
        &[
            ("reset", triangle_buffer_reset as HostFn),
            ("add", triangle_buffer_add),
        ],
        &[("__namecall", triangle_buffer_namecall)],
    )?;
    install_method_table_tag(
        vm,
        userdata_tags::IMAGE_MESH_INSTANCES,
        &[
            ("resize", mesh_instances_resize as HostFn),
            ("set", mesh_instances_set),
        ],
        &[("__namecall", mesh_instances_namecall)],
    )?;
    vm.set_app_data(MeshTagsInstalled);
    Ok(())
}

/// Makes room for `additional` more values, charging every slot of the
/// capacity it reserves (`slot_bytes` each) before reserving it.
fn reserve_values_vm<T>(
    vm: &mut vm::Vm,
    values: &mut Vec<T>,
    charge: &mut HostMemoryCharge,
    additional: usize,
    slot_bytes: usize,
) -> std::result::Result<(), HostError> {
    let capacity = grown_capacity(values.capacity(), values.len(), additional);
    if capacity == values.capacity() {
        return Ok(());
    }
    charge.attach_vm(vm).map_err(Error::into_host)?;
    charge
        .reserve_to(capacity.saturating_mul(slot_bytes))
        .map_err(Error::into_host)?;
    values
        .try_reserve_exact(capacity.saturating_sub(values.len()))
        .map_err(|_| HostError::new("not enough memory"))
}

pub(super) struct ScriptedVertexBuffer {
    values: Vec<Vec2D>,
    render_buffer: Option<Box<dyn RenderBuffer>>,
    charge: HostMemoryCharge,
}

impl ScriptedVertexBuffer {
    /// The first vertex that is not finite, written out.
    pub(super) fn non_finite_vertex(&self) -> Option<String> {
        super::non_finite::first_non_finite_point(
            self.values.iter().map(|value| (value.x, value.y)),
        )
    }

    fn new() -> Self {
        Self {
            values: Vec::new(),
            render_buffer: None,
            charge: HostMemoryCharge::default(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.values.len()
    }

    pub(super) fn update(&mut self, factory: &mut dyn RenderFactory) {
        if self.render_buffer.is_some() {
            return;
        }
        let Some(size_in_bytes) = self.values.len().checked_mul(std::mem::size_of::<Vec2D>())
        else {
            return;
        };
        let mut buffer = factory.make_render_buffer(
            RenderBufferType::Vertex,
            RenderBufferFlags::MappedOnceAtInitialization,
            size_in_bytes,
        );
        let mapped = buffer.map_mut();
        for (chunk, value) in mapped.chunks_exact_mut(8).zip(&self.values) {
            let [x0, x1, x2, x3] = value.x.to_ne_bytes();
            let [y0, y1, y2, y3] = value.y.to_ne_bytes();
            for (byte, value) in chunk.iter_mut().zip([x0, x1, x2, x3, y0, y1, y2, y3]) {
                *byte = value;
            }
        }
        buffer.unmap();
        self.render_buffer = Some(buffer);
    }

    pub(super) fn render_buffer(&self) -> Option<&dyn RenderBuffer> {
        self.render_buffer.as_deref()
    }
}

fn check_vertex_buffer(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedVertexBuffer>>, HostError> {
    check_tagged_userdata::<ScriptedVertexBuffer>(
        ctx,
        1,
        userdata_tags::VERTEX_BUFFER,
        "VertexBuffer",
    )
}

fn vertex_buffer_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"reset" => vertex_buffer_reset(ctx),
        b"add" => vertex_buffer_add(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of VertexBuffer",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn vertex_buffer_reset(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_vertex_buffer(ctx)?;
    let mut this = borrow_tagged_mut(&cell, "VertexBuffer")?;
    this.values.clear();
    let dropped = this.render_buffer.take();
    if let Some(buffer) = dropped {
        with_lent_vm_result(ctx, move || {
            drop(buffer);
            Ok(())
        })?;
    }
    Ok(0)
}

fn vertex_buffer_add(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_vertex_buffer(ctx)?;
    let nargs = ctx.top();
    let count = nargs.saturating_sub(1);
    let mut this = borrow_tagged_mut(&cell, "VertexBuffer")?;
    let this_mut = &mut *this;
    reserve_values_vm(
        ctx,
        &mut this_mut.values,
        &mut this_mut.charge,
        count,
        VERTEX_SLOT_BYTES,
    )?;
    for index in 2..=nargs {
        let vm::Value::Vector(value) = ctx.value(index as isize)? else {
            return Err(HostError::new("expected vector"));
        };
        this_mut.values.push(Vec2D::new(value[0], value[1]));
    }
    let dropped = this_mut.render_buffer.take();
    if let Some(buffer) = dropped {
        with_lent_vm_result(ctx, move || {
            drop(buffer);
            Ok(())
        })?;
    }
    Ok(0)
}

pub(super) struct ScriptedTriangleBuffer {
    values: Vec<u16>,
    max: u16,
    render_buffer: Option<Box<dyn RenderBuffer>>,
    charge: HostMemoryCharge,
}

impl ScriptedTriangleBuffer {
    fn new() -> Self {
        Self {
            values: Vec::new(),
            max: 0,
            render_buffer: None,
            charge: HostMemoryCharge::default(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.values.len()
    }

    pub(super) fn validate_for_vertices(&self, vertex_count: usize, uv_count: usize) -> Result<()> {
        if vertex_count != uv_count {
            return Err(Error::runtime(format!(
                "vertex and UV buffers differ in length ({vertex_count} != {uv_count})"
            )));
        }
        if !self.values.is_empty() && usize::from(self.max) >= vertex_count {
            return Err(Error::runtime(format!(
                "triangle index {} exceeds vertex buffer bounds {}",
                self.max, vertex_count
            )));
        }
        Ok(())
    }

    pub(super) fn update(&mut self, factory: &mut dyn RenderFactory) {
        if self.render_buffer.is_some() {
            return;
        }
        let Some(size_in_bytes) = self.values.len().checked_mul(std::mem::size_of::<u16>()) else {
            return;
        };
        let mut buffer = factory.make_render_buffer(
            RenderBufferType::Index,
            RenderBufferFlags::MappedOnceAtInitialization,
            size_in_bytes,
        );
        let mapped = buffer.map_mut();
        for (chunk, value) in mapped.chunks_exact_mut(2).zip(&self.values) {
            chunk.copy_from_slice(&value.to_ne_bytes());
        }
        buffer.unmap();
        self.render_buffer = Some(buffer);
    }

    pub(super) fn render_buffer(&self) -> Option<&dyn RenderBuffer> {
        self.render_buffer.as_deref()
    }
}

fn check_triangle_buffer(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedTriangleBuffer>>, HostError> {
    check_tagged_userdata::<ScriptedTriangleBuffer>(
        ctx,
        1,
        userdata_tags::TRIANGLE_BUFFER,
        "TriangleBuffer",
    )
}

fn triangle_buffer_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"reset" => triangle_buffer_reset(ctx),
        b"add" => triangle_buffer_add(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of TriangleBuffer",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn triangle_buffer_reset(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_triangle_buffer(ctx)?;
    let mut this = borrow_tagged_mut(&cell, "TriangleBuffer")?;
    this.values.clear();
    this.max = 0;
    let dropped = this.render_buffer.take();
    if let Some(buffer) = dropped {
        with_lent_vm_result(ctx, move || {
            drop(buffer);
            Ok(())
        })?;
    }
    Ok(0)
}

fn triangle_buffer_add(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_triangle_buffer(ctx)?;
    let a = get_arg::<u64>(ctx, 2)?;
    let b = get_arg::<u64>(ctx, 3)?;
    let c = get_arg::<u64>(ctx, 4)?;
    let mut this = borrow_tagged_mut(&cell, "TriangleBuffer")?;
    let this_mut = &mut *this;
    reserve_values_vm(
        ctx,
        &mut this_mut.values,
        &mut this_mut.charge,
        3,
        INDEX_SLOT_BYTES,
    )?;
    for index in [a, b, c] {
        let index = u16::try_from(index)
            .map_err(|_| HostError::new(format!("index {index} exceeds {}", u16::MAX)))?;
        this_mut.max = this_mut.max.max(index);
        this_mut.values.push(index);
    }
    let dropped = this_mut.render_buffer.take();
    if let Some(buffer) = dropped {
        with_lent_vm_result(ctx, move || {
            drop(buffer);
            Ok(())
        })?;
    }
    Ok(0)
}

/// Instances one script VM's `MeshInstances` may hold together, a fixed
/// count beside the VM's host memory budget (which their bytes are charged
/// to): 16 MiB of 48-byte instances, 349,525.
pub(super) const MAX_IMAGE_MESH_INSTANCE_BYTES: usize = 16 * 1024 * 1024;
/// 349,525 instances of 48 bytes.
pub(super) const MAX_IMAGE_MESH_INSTANCES: usize =
    MAX_IMAGE_MESH_INSTANCE_BYTES / std::mem::size_of::<ImageMeshInstanceData>();
/// Host bytes one charged instance may hold: its staging slot here and the
/// renderer's mirror (`ImageMeshInstancesStorage::edit`, a `Vec::resize` that
/// grows by doubling, so up to two slots per instance of the largest count).
const IMAGE_MESH_INSTANCE_HOST_BYTES: usize = 3 * std::mem::size_of::<ImageMeshInstanceData>();

/// Instances counted by every live `MeshInstances` of one VM, each counted
/// for the largest staging capacity it has asked for (which also bounds the
/// renderer's mirror) before allocating it, and released when it is dropped.
#[derive(Clone, Default)]
struct MeshInstanceCount(Rc<Cell<usize>>);

impl MeshInstanceCount {
    /// The VM's count, installed with the first `MeshInstances` global.
    fn for_vm(vm: &mut vm::Vm) -> Self {
        if let Some(count) = vm.app_data::<Self>() {
            return (*count).clone();
        }
        let count = Self::default();
        vm.set_app_data(count.clone());
        count
    }

    fn fits(&self, count: usize) -> bool {
        count <= MAX_IMAGE_MESH_INSTANCES.saturating_sub(self.0.get())
    }

    fn charge(&self, count: usize) -> Result<()> {
        if !self.fits(count) {
            return Err(Error::runtime(format!(
                "MeshInstances may hold at most {MAX_IMAGE_MESH_INSTANCES} instances per script VM"
            )));
        }
        self.0.set(self.0.get().saturating_add(count));
        Ok(())
    }

    fn release(&self, count: usize) {
        self.0.set(self.0.get().saturating_sub(count));
    }
}

/// What one `MeshInstances` holds against its VM: the instance count and
/// the host bytes of the largest staging capacity it has asked for. Both
/// are released together when it is dropped.
struct MeshInstanceCharge {
    count: MeshInstanceCount,
    bytes: HostMemoryCharge,
    /// Instances charged: the largest staging capacity asked for.
    instances: usize,
}

impl MeshInstanceCharge {
    fn new_vm(vm: &mut vm::Vm, count: MeshInstanceCount) -> Result<Self> {
        let mut bytes = HostMemoryCharge::default();
        bytes.attach_vm(vm)?;
        Ok(Self {
            count,
            bytes,
            instances: 0,
        })
    }

    /// Whether `target` instances in all would fit both limits.
    fn fits(&self, target: usize) -> bool {
        let growth = target.saturating_sub(self.instances);
        self.count.fits(growth)
            && self
                .bytes
                .fits(target.saturating_mul(IMAGE_MESH_INSTANCE_HOST_BYTES))
    }

    /// Charges the growth to `target` instances; the count is checked first,
    /// so its error is the one a script sees when both would refuse.
    fn charge_to(&mut self, target: usize) -> Result<()> {
        let growth = target.saturating_sub(self.instances);
        self.count.charge(growth)?;
        if let Err(error) = self
            .bytes
            .reserve_to(target.saturating_mul(IMAGE_MESH_INSTANCE_HOST_BYTES))
        {
            self.count.release(growth);
            return Err(error);
        }
        self.instances = self.instances.max(target);
        Ok(())
    }
}

impl Drop for MeshInstanceCharge {
    fn drop(&mut self) {
        self.count.release(self.instances);
    }
}

pub(super) struct ScriptedImageMeshInstances {
    pub(super) instances: ImageMeshInstancesHandle,
    staged: Vec<ImageMeshInstanceData>,
    dirty: bool,
    charge: MeshInstanceCharge,
}

impl ScriptedImageMeshInstances {
    /// The first staged instance with a value that is not finite: its
    /// number, from 1, and the value's name.
    pub(super) fn non_finite_instance(&self) -> Option<String> {
        self.staged
            .iter()
            .enumerate()
            .find_map(|(index, instance)| {
                let name = if instance.transform.0.iter().any(|value| !value.is_finite()) {
                    "transform"
                } else if instance
                    .uv_translate
                    .iter()
                    .chain(&instance.uv_scale)
                    .any(|value| !value.is_finite())
                {
                    "uv"
                } else if !instance.opacity.is_finite() {
                    "opacity"
                } else if !instance.additiveness.is_finite() {
                    "additiveness"
                } else {
                    return None;
                };
                Some(format!("instance {}'s {name}", index.saturating_add(1)))
            })
    }

    fn new(
        factory: &mut dyn RenderFactory,
        mut charge: MeshInstanceCharge,
        count: usize,
    ) -> Result<Self> {
        let mut staged = Vec::new();
        reserve_staging(&mut charge, &mut staged, count)?;
        staged.resize(count, ImageMeshInstanceData::default());
        Ok(Self {
            instances: factory.make_image_mesh_instances(count),
            staged,
            dirty: false,
            charge,
        })
    }

    fn resize(&mut self, count: usize) -> Result<()> {
        if self.staged.len() == count {
            return Ok(());
        }
        let charged = self.charge.instances;
        if count > charged {
            // Grow by doubling while the limits allow it, so growing one
            // instance at a time is not quadratic; otherwise exactly.
            let doubled = charged.saturating_mul(2).max(count);
            let target = if self.charge.fits(doubled) {
                doubled
            } else {
                count
            };
            reserve_staging(&mut self.charge, &mut self.staged, target)?;
        }
        // A shrink refunds nothing: the renderer's mirror keeps the capacity
        // of the largest count it was given, so the charge stays at that high
        // water mark until the object is dropped.
        self.staged.resize(count, ImageMeshInstanceData::default());
        self.dirty = true;
        Ok(())
    }

    /// The staged instance at `index`, or the script error for an index past
    /// the end.
    fn stage(&mut self, index: usize) -> Result<&mut ImageMeshInstanceData> {
        let data = self.staged.get_mut(index).ok_or_else(|| {
            Error::runtime(format!("index {index} is past the end of MeshInstances"))
        })?;
        self.dirty = true;
        Ok(data)
    }

    pub(super) fn commit(&mut self) {
        if !self.dirty {
            return;
        }
        let Ok(mut instances) = self.instances.try_borrow_mut() else {
            return;
        };
        let mirror = instances.edit(Some(self.staged.len()));
        for (slot, value) in mirror.iter_mut().zip(&self.staged) {
            *slot = *value;
        }
        instances.end_edit();
        self.dirty = false;
    }
}

/// Charges the growth to `target` instances, then reserves staging for
/// `target`; a refused reservation is refunded.
fn reserve_staging(
    charge: &mut MeshInstanceCharge,
    staged: &mut Vec<ImageMeshInstanceData>,
    target: usize,
) -> Result<()> {
    let instances = charge.instances;
    let bytes = charge.bytes.bytes();
    charge.charge_to(target)?;
    if staged
        .try_reserve_exact(target.saturating_sub(staged.len()))
        .is_err()
    {
        charge
            .count
            .release(charge.instances.saturating_sub(instances));
        charge.instances = instances;
        // Lowering a charge always succeeds.
        charge.bytes.set(bytes)?;
        return Err(Error::runtime("cannot allocate MeshInstances"));
    }
    Ok(())
}

fn check_mesh_instances(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedImageMeshInstances>>, HostError> {
    check_tagged_userdata::<ScriptedImageMeshInstances>(
        ctx,
        1,
        userdata_tags::IMAGE_MESH_INSTANCES,
        "MeshInstances",
    )
}

fn mesh_instances_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"resize" => mesh_instances_resize(ctx),
        b"set" => mesh_instances_set(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of MeshInstances",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn mesh_instances_resize(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_mesh_instances(ctx)?;
    let count = get_arg::<u32>(ctx, 2)? as usize;
    borrow_tagged_mut(&cell, "MeshInstances")?
        .resize(count)
        .map_err(Error::into_host)?;
    Ok(0)
}

fn mesh_instances_set(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_mesh_instances(ctx)?;
    let index = get_arg::<u32>(ctx, 2)? as usize;
    let nargs = ctx.top();
    // Validate index before decoding remaining arguments (matches original order).
    if index >= borrow_tagged(&cell, "MeshInstances")?.staged.len() {
        return Err(HostError::new(format!(
            "index {index} is past the end of MeshInstances"
        )));
    }
    let matrix_cell = check_tagged_userdata::<super::lua_mat2d::ScriptedMat2D>(
        ctx,
        3,
        userdata_tags::MAT2D,
        "Mat2D",
    )?;
    let matrix = borrow_tagged(&matrix_cell, "Mat2D")?.0;
    let opacity = get_arg::<Option<f32>>(ctx, 4)?.unwrap_or(1.0);
    let additiveness = get_arg::<Option<f32>>(ctx, 5)?.unwrap_or(0.0);
    let read_vector = |ctx: &mut HostCtx<'_>,
                       arg_index: isize,
                       default: [f32; 2]|
     -> std::result::Result<[f32; 2], HostError> {
        if nargs < arg_index as usize {
            return Ok(default);
        }
        match ctx.value(arg_index)? {
            vm::Value::Vector(v) => Ok([v[0], v[1]]),
            _ => Err(HostError::new("expected vector")),
        }
    };
    let uv_translate = read_vector(ctx, 6, [0.0, 0.0])?;
    let uv_scale = read_vector(ctx, 7, [1.0, 1.0])?;
    let mut this = borrow_tagged_mut(&cell, "MeshInstances")?;
    let data = this.stage(index).map_err(Error::into_host)?;
    data.transform = matrix;
    data.opacity = opacity;
    data.additiveness = additiveness;
    data.uv_translate = uv_translate;
    data.uv_scale = uv_scale;
    Ok(0)
}

fn vertex_buffer_constructor(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let _table = ctx.get::<vm::Table>(1)?;
    ensure_mesh_tags(ctx)?;
    push_tagged_userdata(
        ctx,
        ScriptedVertexBuffer::new(),
        userdata_tags::VERTEX_BUFFER,
    )
}

fn triangle_buffer_constructor(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let _table = ctx.get::<vm::Table>(1)?;
    ensure_mesh_tags(ctx)?;
    push_tagged_userdata(
        ctx,
        ScriptedTriangleBuffer::new(),
        userdata_tags::TRIANGLE_BUFFER,
    )
}

fn mesh_instances_constructor(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let _table = ctx.get::<vm::Table>(1)?;
    let count = get_arg::<Option<u32>>(ctx, 2)?.unwrap_or(0) as usize;
    ensure_mesh_tags(ctx)?;
    let bindings = ctx
        .app_data::<super::lua_renderer_library::RendererBindings>()
        .map(|b| (*b).clone())
        .ok_or_else(|| HostError::new("renderer bindings are not installed"))?;
    let instance_count = MeshInstanceCount::for_vm(ctx);
    let charge = MeshInstanceCharge::new_vm(ctx, instance_count).map_err(Error::into_host)?;
    let instances = with_lent_vm_result(ctx, move || {
        bindings
            .with_factory(|factory| ScriptedImageMeshInstances::new(factory, charge, count))
            .map_err(Error::into_host)
    })?;
    push_tagged_userdata(ctx, instances, userdata_tags::IMAGE_MESH_INSTANCES)
}

fn install_callable_constructor_vm(
    vm: &mut vm::Vm,
    name: &str,
    ctor: HostFn,
) -> std::result::Result<(), vm::Error> {
    let table = vm.create_table()?;
    let metatable = vm.create_table()?;
    let call_fn = userdata_tags::create_guarded_host_function(vm, name, ctor)?;
    metatable.raw_set(vm, "__call", call_fn)?;
    metatable.set_readonly(vm, true)?;
    table.set_metatable(vm, Some(&metatable))?;
    table.set_readonly(vm, true)?;
    vm.globals()?.raw_set(vm, name, table)?;
    Ok(())
}

pub(super) fn install_mesh_globals(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| {
        let _ = MeshInstanceCount::for_vm(vm);
        install_callable_constructor_vm(vm, "VertexBuffer", vertex_buffer_constructor)?;
        install_callable_constructor_vm(vm, "TriangleBuffer", triangle_buffer_constructor)?;
        install_callable_constructor_vm(vm, "MeshInstances", mesh_instances_constructor)?;
        Ok(())
    })
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;
    use crate::luau::AnyUserData;
    use crate::vm::ScriptVm;
    use std::any::Any;

    struct ReentrantDropBuffer {
        lua: Lua,
        script: &'static str,
        reentrant_error: Rc<RefCell<Option<String>>>,
        kind: RenderBufferType,
        bytes: Vec<u8>,
    }

    impl RenderBuffer for ReentrantDropBuffer {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn buffer_type(&self) -> RenderBufferType {
            self.kind
        }
        fn flags(&self) -> RenderBufferFlags {
            RenderBufferFlags::MappedOnceAtInitialization
        }
        fn size_in_bytes(&self) -> usize {
            self.bytes.len()
        }
        fn map_mut(&mut self) -> &mut [u8] {
            &mut self.bytes
        }
        fn unmap(&mut self) {}
    }

    impl Drop for ReentrantDropBuffer {
        fn drop(&mut self) {
            let err = self
                .lua
                .load(self.script)
                .exec()
                .err()
                .map(|error| error.to_string());
            *self.reentrant_error.borrow_mut() = err;
        }
    }

    #[test]
    fn mesh_buffers_hold_exclusive_borrow_across_render_buffer_drop() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let lua = vm.lua();

        for (global, init, reentrant, trigger, kind) in [
            (
                "vb",
                "vb = VertexBuffer(); return vb",
                "vb:add(Vector.xy(9, 9))",
                "vb:reset()",
                RenderBufferType::Vertex,
            ),
            (
                "vb",
                "vb = VertexBuffer(); return vb",
                "vb:reset()",
                "vb:add(Vector.xy(1, 2))",
                RenderBufferType::Vertex,
            ),
            (
                "tb",
                "tb = TriangleBuffer(); return tb",
                "tb:add(0, 1, 2)",
                "tb:reset()",
                RenderBufferType::Index,
            ),
            (
                "tb",
                "tb = TriangleBuffer(); return tb",
                "tb:reset()",
                "tb:add(0, 1, 2)",
                RenderBufferType::Index,
            ),
        ] {
            let ud: AnyUserData = lua.load(init).eval().unwrap();
            let reentrant_error = Rc::new(RefCell::new(None));
            let buffer = Box::new(ReentrantDropBuffer {
                lua: lua.clone(),
                script: reentrant,
                reentrant_error: Rc::clone(&reentrant_error),
                kind,
                bytes: Vec::new(),
            });
            if global == "vb" {
                ud.borrow_mut::<ScriptedVertexBuffer>()
                    .unwrap()
                    .render_buffer = Some(buffer);
            } else {
                ud.borrow_mut::<ScriptedTriangleBuffer>()
                    .unwrap()
                    .render_buffer = Some(buffer);
            }

            lua.load(trigger).exec().unwrap();

            let err = reentrant_error
                .borrow()
                .clone()
                .unwrap_or_else(|| panic!("re-entrant `{reentrant}` inside `{trigger}` must fail"));
            assert!(
                err.contains("in use") || err.contains("borrow"),
                "expected borrow rejection for `{reentrant}` inside `{trigger}`, got: {err}"
            );
        }
    }
}
