// Translated from:
// /Users/levi/dev/oss/rive-runtime/src/lua/renderer/lua_path.cpp
// Installed directly on `nux_luau_vm`'s tagged plain userdata + direct-field
// `GETTABLEKS` getters + `HostCtx` functions (modeled on `lua_mat2d.rs`).
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use crate::luau::vm::{self, HostCtx, HostError};
#[cfg(test)]
use crate::luau::{AnyUserData, Value};
use crate::luau::{Error, Lua, Result, Table};
use nux_render_api::{Factory as RenderFactory, FillRule, RawPath as RenderRawPath, RenderPath};
use nux_runtime::ScriptNode;
use nux_runtime::source::{
    math::{
        contour_measure::{ContourMeasure, ContourMeasureIter, RefCntContourMeasureIter},
        mat2d::Mat2D,
        path_measure::PathMeasure,
        path_types::{PathVerb, path_verb_to_point_count},
        raw_path::RawPath,
        vec2d::Vec2D,
    },
    renderer::{from_render_raw_path, to_render_raw_path},
};

use super::host_memory_budget::{HostMemoryCharge, grown_capacity};
use super::lua_artboards::ScriptedNode as LuaScriptedNode;
use super::lua_mat2d::{MAT2D_USERDATA_TAG, ScriptedMat2D};

const PATH_USERDATA_TAG: u8 = super::userdata_tags::PATH;
const PATH_COMMAND_USERDATA_TAG: u8 = super::userdata_tags::PATH_COMMAND;
const CONTOUR_MEASURE_USERDATA_TAG: u8 = super::userdata_tags::CONTOUR_MEASURE;
const PATH_MEASURE_USERDATA_TAG: u8 = super::userdata_tags::PATH_MEASURE;

const PATH_METHODS_KEY: &str = "nuxie.path.methods";
const CONTOUR_MEASURE_METHODS_KEY: &str = "nuxie.contour_measure.methods";
const PATH_MEASURE_METHODS_KEY: &str = "nuxie.path_measure.methods";

type HostFn = fn(&mut HostCtx<'_>) -> std::result::Result<usize, HostError>;

struct PathTagsInstalled;

fn ensure_path_tags(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<PathTagsInstalled>().is_some() {
        return Ok(());
    }

    let path_methods = vm.create_table()?;
    for (name, function) in [
        ("moveTo", path_move_to as HostFn),
        ("lineTo", path_line_to),
        ("quadTo", path_quad_to),
        ("cubicTo", path_cubic_to),
        ("close", path_close),
        ("reset", path_reset),
        ("add", path_add),
        ("contours", path_contours),
        ("measure", path_measure),
    ] {
        let f = vm.create_host_function(name, function)?;
        path_methods.set(vm, name, f)?;
    }
    path_methods.set_readonly(vm, true)?;
    vm.set_named_registry_value(PATH_METHODS_KEY, &path_methods)?;

    let path_mt = vm.create_table()?;
    for (name, function) in [
        ("__index", path_index as HostFn),
        ("__len", path_len),
        ("__namecall", path_namecall),
    ] {
        let f = vm.create_host_function(name, function)?;
        path_mt.set(vm, name, f)?;
    }
    path_mt.set_readonly(vm, true)?;
    super::userdata_tags::install_builtin_tag_metatable(vm, PATH_USERDATA_TAG, &path_mt)?;

    let cmd_mt = vm.create_table()?;
    for (name, function) in [
        ("__index", path_command_index as HostFn),
        ("__len", path_command_len),
    ] {
        let f = vm.create_host_function(name, function)?;
        cmd_mt.set(vm, name, f)?;
    }
    cmd_mt.set_readonly(vm, true)?;
    super::userdata_tags::install_builtin_tag_metatable(vm, PATH_COMMAND_USERDATA_TAG, &cmd_mt)?;

    let contour_methods = vm.create_table()?;
    for (name, function) in [
        ("positionAndTangent", contour_position_and_tangent as HostFn),
        ("warp", contour_warp),
        ("extract", contour_extract),
    ] {
        let f = vm.create_host_function(name, function)?;
        contour_methods.set(vm, name, f)?;
    }
    contour_methods.set_readonly(vm, true)?;
    vm.set_named_registry_value(CONTOUR_MEASURE_METHODS_KEY, &contour_methods)?;

    let contour_mt = vm.create_table()?;
    for (name, function) in [
        ("__index", contour_index as HostFn),
        ("__namecall", contour_namecall),
    ] {
        let f = vm.create_host_function(name, function)?;
        contour_mt.set(vm, name, f)?;
    }
    contour_mt.set_readonly(vm, true)?;
    super::userdata_tags::install_builtin_tag_metatable(
        vm,
        CONTOUR_MEASURE_USERDATA_TAG,
        &contour_mt,
    )?;
    vm.register_direct_fields::<ScriptedContourMeasure>(
        CONTOUR_MEASURE_USERDATA_TAG,
        &[("length", |m| f64::from(m.measure().length()))],
    )?;

    let measure_methods = vm.create_table()?;
    for (name, function) in [
        (
            "positionAndTangent",
            path_measure_position_and_tangent as HostFn,
        ),
        ("warp", path_measure_warp),
        ("extract", path_measure_extract),
    ] {
        let f = vm.create_host_function(name, function)?;
        measure_methods.set(vm, name, f)?;
    }
    measure_methods.set_readonly(vm, true)?;
    vm.set_named_registry_value(PATH_MEASURE_METHODS_KEY, &measure_methods)?;

    let measure_mt = vm.create_table()?;
    for (name, function) in [
        ("__index", path_measure_index as HostFn),
        ("__namecall", path_measure_namecall),
    ] {
        let f = vm.create_host_function(name, function)?;
        measure_mt.set(vm, name, f)?;
    }
    measure_mt.set_readonly(vm, true)?;
    super::userdata_tags::install_builtin_tag_metatable(
        vm,
        PATH_MEASURE_USERDATA_TAG,
        &measure_mt,
    )?;
    vm.register_direct_fields::<ScriptedPathMeasure>(
        PATH_MEASURE_USERDATA_TAG,
        &[("length", |m| f64::from(m.measure.length()))],
    )?;

    vm.set_app_data(PathTagsInstalled);
    Ok(())
}

/// Host bytes a path is charged: its two `RawPath` buffers at `capacity`
/// (verbs, points) plus the render path the renderer builds from the same
/// commands at draw, counted as one copy of its `len` commands.
fn path_bytes(capacity: (usize, usize), len: (usize, usize)) -> usize {
    RawPath::bytes_for(capacity.0, capacity.1).saturating_add(RawPath::bytes_for(len.0, len.1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NonFinitePointCache {
    Unknown,
    AllFinite,
    FirstNonFinite(usize),
}

pub(super) struct ScriptedPath {
    pub(super) raw_path: RawPath,
    dirty: bool,
    non_finite_cache: Cell<NonFinitePointCache>,
    render_path: Option<Box<dyn RenderPath>>,
    render_frame_id: u64,
    charge: HostMemoryCharge,
}

impl ScriptedPath {
    fn new() -> Self {
        Self {
            raw_path: RawPath::default(),
            dirty: true,
            non_finite_cache: Cell::new(NonFinitePointCache::AllFinite),
            render_path: None,
            render_frame_id: 0,
            charge: HostMemoryCharge::default(),
        }
    }

    /// A path built by host code; it is charged when it is handed to a
    /// script (`create_scripted_path`, [`Self::charged`]).
    pub(super) fn from_render_raw_path(raw_path: RenderRawPath) -> Self {
        Self {
            raw_path: from_render_raw_path(&raw_path),
            dirty: true,
            non_finite_cache: Cell::new(NonFinitePointCache::Unknown),
            render_path: None,
            render_frame_id: 0,
            charge: HostMemoryCharge::default(),
        }
    }

    fn verb_and_point_counts(&self) -> (usize, usize) {
        (self.raw_path.verbs().len(), self.raw_path.points().len())
    }

    /// Makes room for `verbs` more verbs and `points` more points: charges
    /// the buffers at the capacity they grow to (doubling, so pushes stay
    /// amortized) before reserving exactly that, so the commands that
    /// follow append without reallocating. Running out of memory is an
    /// error, not an abort.
    #[allow(dead_code)]
    pub(super) fn reserve(&mut self, lua: &Lua, verbs: usize, points: usize) -> Result<()> {
        lua.with_vm(|vm| self.reserve_vm(vm, verbs, points))
    }

    pub(super) fn reserve_vm(
        &mut self,
        vm: &mut vm::Vm,
        verbs: usize,
        points: usize,
    ) -> Result<()> {
        let (current_verbs, current_points) = self.verb_and_point_counts();
        let (verb_capacity, point_capacity) = self.raw_path.capacity();
        let len = (
            current_verbs.saturating_add(verbs),
            current_points.saturating_add(points),
        );
        let needs_grow = len.0 > verb_capacity || len.1 > point_capacity;
        let capacity = if needs_grow {
            (
                grown_capacity(verb_capacity, current_verbs, verbs),
                grown_capacity(point_capacity, current_points, points),
            )
        } else {
            (verb_capacity, point_capacity)
        };
        let required_bytes = path_bytes(capacity, len);
        if !needs_grow && self.charge.is_attached() && required_bytes <= self.charge.bytes() {
            return Ok(());
        }
        self.charge.attach_vm(vm)?;
        self.charge.reserve_to(required_bytes)?;
        if needs_grow {
            self.raw_path
                .try_reserve(capacity.0, capacity.1)
                .map_err(|_| Error::runtime("not enough memory"))?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn charge_current(&mut self, lua: &Lua) -> Result<()> {
        self.reserve(lua, 0, 0)
    }

    fn charge_current_vm(&mut self, vm: &mut vm::Vm) -> Result<()> {
        self.reserve_vm(vm, 0, 0)
    }

    pub(super) fn mark_dirty(&mut self) {
        self.dirty = true;
        self.non_finite_cache.set(NonFinitePointCache::Unknown);
    }

    fn mark_dirty_with_finite(&mut self, added_finite: bool) {
        self.dirty = true;
        if !added_finite && self.non_finite_cache.get() == NonFinitePointCache::AllFinite {
            self.non_finite_cache.set(NonFinitePointCache::Unknown);
        }
    }

    /// The first point that is not finite, written out.
    pub(super) fn non_finite_point(&self) -> Option<String> {
        match self.non_finite_cache.get() {
            NonFinitePointCache::AllFinite => return None,
            NonFinitePointCache::FirstNonFinite(index) => {
                if let Some(point) = self.raw_path.points().get(index)
                    && (!point.x.is_finite() || !point.y.is_finite())
                {
                    return Some(format!("({}, {})", point.x, point.y));
                }
            }
            NonFinitePointCache::Unknown => {}
        }
        if let Some((index, point)) = self
            .raw_path
            .points()
            .iter()
            .enumerate()
            .find(|(_, point)| !point.x.is_finite() || !point.y.is_finite())
        {
            self.non_finite_cache
                .set(NonFinitePointCache::FirstNonFinite(index));
            Some(format!("({}, {})", point.x, point.y))
        } else {
            self.non_finite_cache.set(NonFinitePointCache::AllFinite);
            None
        }
    }

    pub(super) fn render_path(&mut self, factory: &mut dyn RenderFactory) -> &dyn RenderPath {
        if self.dirty {
            self.dirty = false;
            // Pinned lua_path.cpp replaces a path rebuilt in the same frame:
            // the renderer may retain the first backend path until submission.
            let render_frame_id = 0u64;
            let same_frame_rebuild =
                self.render_path.is_some() && self.render_frame_id == render_frame_id;
            self.render_frame_id = render_frame_id;
            let path = match self.render_path.take() {
                Some(mut path) if !same_frame_rebuild => {
                    path.rewind();
                    path
                }
                _ => {
                    let mut path = factory.make_empty_render_path();
                    path.fill_rule(FillRule::Clockwise);
                    path
                }
            };
            self.render_path
                .insert(path)
                .add_untrusted_raw_path(&to_render_raw_path(&self.raw_path));
        }
        match &mut self.render_path {
            Some(path) => &**path,
            // First use while clean: a path is dirty from construction, so
            // this is reached only if a host cleared `dirty` itself.
            render_path => &**render_path.insert(factory.make_empty_render_path()),
        }
    }

    fn command(&self, lua_index: i64) -> ScriptedPathCommand {
        let Some(verb_index) = lua_index
            .checked_sub(1)
            .and_then(|index| usize::try_from(index).ok())
        else {
            return ScriptedPathCommand::none();
        };
        let Some(verb) = self.raw_path.verbs().get(verb_index).copied() else {
            return ScriptedPathCommand::none();
        };

        let point_index = self
            .raw_path
            .verbs()
            .iter()
            .take(verb_index)
            .map(|verb| path_verb_to_point_count(*verb))
            .fold(0_usize, usize::saturating_add);
        let point_count = path_verb_to_point_count(verb);
        let points = self
            .raw_path
            .points()
            .iter()
            .skip(point_index)
            .take(point_count)
            .copied()
            .collect();

        ScriptedPathCommand {
            command_type: match verb {
                PathVerb::Move => "moveTo",
                PathVerb::Line => "lineTo",
                PathVerb::Quad => "quadTo",
                PathVerb::Cubic => "cubicTo",
                PathVerb::Close => "close",
            },
            points,
        }
    }
}

struct ScriptedPathCommand {
    command_type: &'static str,
    points: Vec<Vec2D>,
}

impl ScriptedPathCommand {
    fn none() -> Self {
        Self {
            command_type: "none",
            points: Vec::new(),
        }
    }
}

#[cfg(test)]
pub(super) fn create_scripted_path(lua: &Lua, mut path: ScriptedPath) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_path_tags(vm).map_err(Error::from))?;
    path.charge_current(lua)?;
    lua.create_tagged_userdata(path, PATH_USERDATA_TAG)
}

pub(super) fn create_scripted_path_vm(
    vm: &mut vm::Vm,
    mut path: ScriptedPath,
) -> std::result::Result<vm::AnyUserData, HostError> {
    ensure_path_tags(vm)?;
    path.charge_current_vm(vm).map_err(Error::into_host)?;
    super::userdata_tags::create_tagged_userdata_vm(vm, path, PATH_USERDATA_TAG)
}

fn check_path(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<Rc<RefCell<ScriptedPath>>, HostError> {
    match ctx.to_userdata_tagged::<ScriptedPath>(n, PATH_USERDATA_TAG) {
        Some(cell) => Ok(cell),
        None => Err(ctx.type_error(n, "Path")),
    }
}

fn path_new(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let mut path = ScriptedPath::new();
    path.charge_current_vm(ctx)
        .map_err(|e| HostError::raw(e.to_string()))?;
    ctx.push_userdata_tagged(path, PATH_USERDATA_TAG)?;
    Ok(1)
}

fn path_len(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_path(ctx, 1)?;
    let len = cell
        .try_borrow()
        .map_err(|_| HostError::new("Path is in use"))?
        .raw_path
        .verbs()
        .len();
    ctx.push(len as f64)?;
    Ok(1)
}

fn path_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_path(ctx, 1)?;
    let key = ctx.value(2)?;
    let numeric = match &key {
        vm::Value::Integer(index) => Some(*index),
        // C++ uses luaL_checkinteger, whose Luau implementation converts the
        // number to an integer rather than requiring a mathematically integral
        // value.
        vm::Value::Number(index) => Some(*index as i64),
        vm::Value::String(_) => None,
        _ => return Err(HostError::raw("Path index must be a string or number")),
    };
    if let Some(index) = numeric {
        let command = cell
            .try_borrow()
            .map_err(|_| HostError::new("Path is in use"))?
            .command(index);
        ctx.push_userdata_tagged(command, PATH_COMMAND_USERDATA_TAG)?;
        return Ok(1);
    }
    if let Ok(vm::Value::Table(methods)) = ctx.named_registry_value(PATH_METHODS_KEY) {
        let value: vm::Value = methods.raw_get(ctx, key)?;
        ctx.push(value)?;
    } else {
        ctx.push(vm::Value::Nil)?;
    }
    Ok(1)
}

fn path_move_to(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path(ctx, 1)?;
        let point = ctx.check_vector(2)?;
        let mut this = cell
            .try_borrow_mut()
            .map_err(|_| HostError::new("Path is in use"))?;
        this.reserve_vm(ctx, 1, 1)
            .map_err(|e| HostError::raw(e.to_string()))?;
        this.raw_path.move_to(point[0], point[1]);
        this.mark_dirty_with_finite(point[0].is_finite() && point[1].is_finite());
        Ok(0)
    })
}

fn path_line_to(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path(ctx, 1)?;
        let point = ctx.check_vector(2)?;
        let mut this = cell
            .try_borrow_mut()
            .map_err(|_| HostError::new("Path is in use"))?;
        this.reserve_vm(ctx, 2, 2)
            .map_err(|e| HostError::raw(e.to_string()))?;
        this.raw_path.line_to(point[0], point[1]);
        this.mark_dirty_with_finite(point[0].is_finite() && point[1].is_finite());
        Ok(0)
    })
}

fn path_quad_to(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path(ctx, 1)?;
        let control = ctx.check_vector(2)?;
        let point = ctx.check_vector(3)?;
        let mut this = cell
            .try_borrow_mut()
            .map_err(|_| HostError::new("Path is in use"))?;
        this.reserve_vm(ctx, 2, 3)
            .map_err(|e| HostError::raw(e.to_string()))?;
        this.raw_path
            .quad_to(control[0], control[1], point[0], point[1]);
        this.mark_dirty_with_finite(
            control[0].is_finite()
                && control[1].is_finite()
                && point[0].is_finite()
                && point[1].is_finite(),
        );
        Ok(0)
    })
}

fn path_cubic_to(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path(ctx, 1)?;
        let out = ctx.check_vector(2)?;
        let inn = ctx.check_vector(3)?;
        let point = ctx.check_vector(4)?;
        let mut this = cell
            .try_borrow_mut()
            .map_err(|_| HostError::new("Path is in use"))?;
        this.reserve_vm(ctx, 2, 4)
            .map_err(|e| HostError::raw(e.to_string()))?;
        this.raw_path
            .cubic_to(out[0], out[1], inn[0], inn[1], point[0], point[1]);
        this.mark_dirty_with_finite(
            out[0].is_finite()
                && out[1].is_finite()
                && inn[0].is_finite()
                && inn[1].is_finite()
                && point[0].is_finite()
                && point[1].is_finite(),
        );
        Ok(0)
    })
}

fn path_close(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path(ctx, 1)?;
        let mut this = cell
            .try_borrow_mut()
            .map_err(|_| HostError::new("Path is in use"))?;
        this.reserve_vm(ctx, 1, 0)
            .map_err(|e| HostError::raw(e.to_string()))?;
        this.raw_path.close();
        this.mark_dirty_with_finite(true);
        Ok(0)
    })
}

fn path_reset(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path(ctx, 1)?;
        let mut this = cell
            .try_borrow_mut()
            .map_err(|_| HostError::new("Path is in use"))?;
        // `RawPath::reset` releases both vectors' capacity. A render
        // path already built is kept (the next draw rewinds it, the
        // factory is not asked for another) and keeps its allocation,
        // so then the charge stays as a high-water mark.
        this.raw_path.reset();
        if this.render_path.is_none() {
            // Both buffers were released: nothing is left to charge.
            this.charge
                .set(0)
                .map_err(|e| HostError::raw(e.to_string()))?;
        }
        this.dirty = true;
        this.non_finite_cache.set(NonFinitePointCache::AllFinite);
        Ok(0)
    })
}

fn path_add(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let this_cell = check_path(ctx, 1)?;
        let other_cell = ctx
            .to_userdata_tagged::<ScriptedPath>(2, PATH_USERDATA_TAG)
            .ok_or_else(|| HostError::raw("Path.add expects a Path"))?;
        let transform = if ctx.top() < 3 {
            None
        } else if let Some(matrix_cell) =
            ctx.to_userdata_tagged::<ScriptedMat2D>(3, MAT2D_USERDATA_TAG)
        {
            let [a, b, c, d, x, y] = matrix_cell
                .try_borrow()
                .map_err(|_| HostError::new("Mat2D is in use"))?
                .0
                .0;
            Some(Mat2D::new(a, b, c, d, x, y))
        } else {
            return Err(HostError::raw("Path.add transform must be a Mat2D"));
        };

        let mut this = this_cell
            .try_borrow_mut()
            .map_err(|_| HostError::new("Path is in use"))?;
        if Rc::ptr_eq(&this_cell, &other_cell) {
            // Doubles the path (`add_self_path` copies it first; the
            // copy is transient and no larger than the charge).
            let (verbs, points) = this.verb_and_point_counts();
            this.reserve_vm(ctx, verbs, points)
                .map_err(|e| HostError::raw(e.to_string()))?;
            this.raw_path.add_self_path(transform.as_ref());
        } else {
            let other = other_cell
                .try_borrow()
                .map_err(|_| HostError::new("Path is in use"))?;
            let (verbs, points) = other.verb_and_point_counts();
            this.reserve_vm(ctx, verbs, points)
                .map_err(|e| HostError::raw(e.to_string()))?;
            this.raw_path.add_path(&other.raw_path, transform.as_ref());
        }
        this.mark_dirty();
        Ok(0)
    })
}

fn host_charge_vm(
    vm: &mut vm::Vm,
    bytes: usize,
) -> std::result::Result<HostMemoryCharge, HostError> {
    let mut charge = HostMemoryCharge::default();
    charge
        .attach_vm(vm)
        .and_then(|()| charge.reserve_to(bytes))
        .map_err(|e| HostError::raw(e.to_string()))?;
    Ok(charge)
}

fn path_contours(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path(ctx, 1)?;
        let copy_bytes = {
            let this = cell
                .try_borrow()
                .map_err(|_| HostError::new("Path is in use"))?;
            ContourMeasureIter::copy_bytes(&this.raw_path)
        };
        // Charge before copying the path into `RefCntContourMeasureIter`.
        let charge = host_charge_vm(ctx, copy_bytes)?;
        let iter = {
            let this = cell
                .try_borrow()
                .map_err(|_| HostError::new("Path is in use"))?;
            Rc::new(RefCell::new(ChargedContourIter {
                iter: RefCntContourMeasureIter::new(
                    &this.raw_path,
                    ContourMeasureIter::DEFAULT_TOLERANCE,
                ),
                _charge: charge,
            }))
        };
        let first = next_contour_vm(ctx, &iter)?;
        match first {
            None => ctx.push(vm::Value::Nil)?,
            Some((measure, charge)) => {
                ctx.push_userdata_tagged(
                    ScriptedContourMeasure {
                        measure,
                        iter,
                        _charge: charge,
                    },
                    CONTOUR_MEASURE_USERDATA_TAG,
                )?;
            }
        }
        Ok(1)
    })
}

fn path_measure(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path(ctx, 1)?;
        let mut charge = HostMemoryCharge::default();
        charge
            .attach_vm(ctx)
            .map_err(|e| HostError::raw(e.to_string()))?;
        let measure = {
            let this = cell
                .try_borrow()
                .map_err(|_| HostError::new("Path is in use"))?;
            PathMeasure::from_path_admitted(
                &this.raw_path,
                ContourMeasureIter::DEFAULT_TOLERANCE,
                |bytes| charge.reserve_to(bytes),
            )
            .map_err(|e| HostError::raw(e.to_string()))?
        };
        charge
            .set(measure.heap_bytes())
            .map_err(|e| HostError::raw(e.to_string()))?;
        ctx.push_userdata_tagged(
            ScriptedPathMeasure {
                measure,
                _charge: charge,
            },
            PATH_MEASURE_USERDATA_TAG,
        )?;
        Ok(1)
    })
}

fn path_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let handler: std::result::Result<HostFn, HostError> = ctx.with_namecall_method(|method| {
        let f: HostFn = match method {
            Some(b"moveTo") => path_move_to,
            Some(b"lineTo") => path_line_to,
            Some(b"quadTo") => path_quad_to,
            Some(b"cubicTo") => path_cubic_to,
            Some(b"close") => path_close,
            Some(b"reset") => path_reset,
            Some(b"add") => path_add,
            Some(b"contours") => path_contours,
            Some(b"measure") => path_measure,
            Some(other) => {
                return Err(HostError::new(format!(
                    "attempt to call missing method '{}' of Path",
                    String::from_utf8_lossy(other)
                )));
            }
            None => return Err(HostError::new("missing method name")),
        };
        Ok(f)
    });
    handler?(ctx)
}

fn path_command_len(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let Some(cell) = ctx.to_userdata_tagged::<ScriptedPathCommand>(1, PATH_COMMAND_USERDATA_TAG)
    else {
        return Err(ctx.type_error(1, "PathCommand"));
    };
    let len = cell
        .try_borrow()
        .map_err(|_| HostError::new("PathCommand is in use"))?
        .points
        .len();
    ctx.push(len as f64)?;
    Ok(1)
}

fn path_command_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let Some(cell) = ctx.to_userdata_tagged::<ScriptedPathCommand>(1, PATH_COMMAND_USERDATA_TAG)
    else {
        return Err(ctx.type_error(1, "PathCommand"));
    };
    let key = ctx.value(2)?;
    let command = cell
        .try_borrow()
        .map_err(|_| HostError::new("PathCommand is in use"))?;
    match key {
        vm::Value::Integer(index) => {
            if let Some(point) = index
                .checked_sub(1)
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| command.points.get(i))
            {
                let (x, y) = (point.x, point.y);
                drop(command);
                ctx.push([x, y, 0.0_f32])?;
            } else {
                drop(command);
                ctx.push(vm::Value::Nil)?;
            }
        }
        vm::Value::Number(index) => {
            if let Some(point) = (index as i64)
                .checked_sub(1)
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| command.points.get(i))
            {
                let (x, y) = (point.x, point.y);
                drop(command);
                ctx.push([x, y, 0.0_f32])?;
            } else {
                drop(command);
                ctx.push(vm::Value::Nil)?;
            }
        }
        vm::Value::String(ref name) => {
            let is_type: std::result::Result<(), HostError> = name.with_bytes(ctx, |bytes| {
                if bytes == b"type" {
                    Ok(())
                } else {
                    Err(HostError::raw(format!(
                        "'{}' is not a valid index of PathCommand",
                        String::from_utf8_lossy(bytes)
                    )))
                }
            })?;
            is_type?;
            let kind = command.command_type;
            drop(command);
            ctx.push(kind)?;
        }
        _ => {
            return Err(HostError::raw(
                "PathCommand index must be a string or number",
            ));
        }
    }
    Ok(1)
}

/// A contour iterator, which holds a copy of the measured path, and its
/// charge; shared by every contour measure it returned.
struct ChargedContourIter {
    iter: RefCntContourMeasureIter,
    _charge: HostMemoryCharge,
}

/// The iterator's next contour and the charge for its tables, made before
/// they are built.
fn next_contour_vm(
    vm: &mut vm::Vm,
    iter: &RefCell<ChargedContourIter>,
) -> std::result::Result<Option<(Rc<ContourMeasure>, HostMemoryCharge)>, HostError> {
    let mut charge = None;
    let next = iter
        .try_borrow_mut()
        .map_err(|_| HostError::new("ContourMeasure iterator is in use"))?
        .iter
        .get()
        .next_admitted(|bytes| {
            // A contour of no length is built and skipped: its tables are gone
            // by now, so its charge goes before the next one's is taken.
            drop(charge.take());
            let mut next_charge = HostMemoryCharge::default();
            next_charge.attach_vm(vm)?;
            next_charge.reserve_to(bytes)?;
            charge = Some(next_charge);
            Ok::<(), Error>(())
        })
        .map_err(|e| HostError::raw(e.to_string()))?;
    Ok(next.map(|measure| (measure, charge.unwrap_or_default())))
}

struct ScriptedContourMeasure {
    measure: Rc<ContourMeasure>,
    iter: Rc<RefCell<ChargedContourIter>>,
    _charge: HostMemoryCharge,
}

impl ScriptedContourMeasure {
    fn measure(&self) -> &ContourMeasure {
        &self.measure
    }
}

fn check_contour_measure(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<Rc<RefCell<ScriptedContourMeasure>>, HostError> {
    match ctx.to_userdata_tagged::<ScriptedContourMeasure>(n, CONTOUR_MEASURE_USERDATA_TAG) {
        Some(cell) => Ok(cell),
        None => Err(ctx.type_error(n, "ContourMeasure")),
    }
}

fn contour_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| contour_index_inner(ctx))
}

fn contour_index_inner(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_contour_measure(ctx, 1)?;
    let key = ctx.value(2)?;
    let vm::Value::String(ref s) = key else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    enum Field {
        Length,
        IsClosed,
        Next,
        Other,
    }
    let field = s.with_bytes(ctx, |bytes| match bytes {
        b"length" => Field::Length,
        b"isClosed" => Field::IsClosed,
        b"next" => Field::Next,
        _ => Field::Other,
    })?;
    match field {
        Field::Length => {
            let len = cell
                .try_borrow()
                .map_err(|_| HostError::new("ContourMeasure is in use"))?
                .measure()
                .length();
            ctx.push(f64::from(len))?;
        }
        Field::IsClosed => {
            let closed = cell
                .try_borrow()
                .map_err(|_| HostError::new("ContourMeasure is in use"))?
                .measure()
                .is_closed();
            ctx.push(closed)?;
        }
        Field::Next => {
            let iter = {
                let this = cell
                    .try_borrow()
                    .map_err(|_| HostError::new("ContourMeasure is in use"))?;
                Rc::clone(&this.iter)
            };
            match next_contour_vm(ctx, &iter)? {
                Some((measure, charge)) => {
                    ctx.push_userdata_tagged(
                        ScriptedContourMeasure {
                            measure,
                            iter,
                            _charge: charge,
                        },
                        CONTOUR_MEASURE_USERDATA_TAG,
                    )?;
                }
                None => ctx.push(vm::Value::Nil)?,
            }
        }
        Field::Other => {
            if let Ok(vm::Value::Table(methods)) =
                ctx.named_registry_value(CONTOUR_MEASURE_METHODS_KEY)
            {
                let value: vm::Value = methods.raw_get(ctx, key)?;
                ctx.push(value)?;
            } else {
                ctx.push(vm::Value::Nil)?;
            }
        }
    }
    Ok(1)
}

fn check_f32_arg_vm(ctx: &mut HostCtx<'_>, n: usize) -> std::result::Result<f32, HostError> {
    if n > ctx.top() {
        return Err(ctx.type_error(n, "number"));
    }
    let val = ctx.value(isize::try_from(n).unwrap_or(isize::MAX))?;
    match val {
        vm::Value::Number(v) => Ok(v as f32),
        vm::Value::Integer(v) => Ok(v as f32),
        vm::Value::String(ref s) => s.with_bytes(ctx, |bytes| {
            let text = String::from_utf8_lossy(bytes);
            text.trim()
                .parse::<f64>()
                .map(|v| v as f32)
                .map_err(|_| HostError::raw("error converting Lua string to f32"))
        })?,
        other => Err(HostError::raw(format!(
            "error converting Lua {} to f32",
            other.type_name()
        ))),
    }
}

fn number_arg_vm(
    ctx: &mut HostCtx<'_>,
    n: usize,
    name: &str,
) -> std::result::Result<f32, HostError> {
    if n > ctx.top() {
        return Err(HostError::raw(format!("expected numeric {name}")));
    }
    match ctx.value(isize::try_from(n).unwrap_or(isize::MAX))? {
        vm::Value::Integer(value) => Ok(value as f32),
        vm::Value::Number(value) => Ok(value as f32),
        _ => Err(HostError::raw(format!("expected numeric {name}"))),
    }
}

fn bool_arg_or_vm(
    ctx: &mut HostCtx<'_>,
    n: usize,
    fallback: bool,
) -> std::result::Result<bool, HostError> {
    if n > ctx.top() {
        return Ok(fallback);
    }
    match ctx.value(isize::try_from(n).unwrap_or(isize::MAX))? {
        vm::Value::Boolean(value) => Ok(value),
        _ => Ok(fallback),
    }
}

fn contour_position_and_tangent(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_contour_measure(ctx, 1)?;
        let distance = check_f32_arg_vm(ctx, 2)?;
        let sample = cell
            .try_borrow()
            .map_err(|_| HostError::new("ContourMeasure is in use"))?
            .measure()
            .get_pos_tan(distance);
        ctx.push([sample.pos.x, sample.pos.y, 0.0_f32])?;
        ctx.push([sample.tan.x, sample.tan.y, 0.0_f32])?;
        Ok(2)
    })
}

fn contour_warp(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_contour_measure(ctx, 1)?;
        let point = ctx.check_vector(2)?;
        let result = cell
            .try_borrow()
            .map_err(|_| HostError::new("ContourMeasure is in use"))?
            .measure()
            .warp(Vec2D::new(point[0], point[1]));
        ctx.push([result.x, result.y, 0.0_f32])?;
        Ok(1)
    })
}

fn contour_extract(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_contour_measure(ctx, 1)?;
        let start = number_arg_vm(ctx, 2, "startDistance")?;
        let end = number_arg_vm(ctx, 3, "endDistance")?;
        let start_with_move = bool_arg_or_vm(ctx, 5, true)?;
        let measure = {
            let this = cell
                .try_borrow()
                .map_err(|_| HostError::new("ContourMeasure is in use"))?;
            Rc::clone(&this.measure)
        };
        let room = measure.segment_room(start, end);
        extract_measure_segment_vm(ctx, 4, room, |destination| {
            measure.get_segment(start, end, destination, start_with_move);
        })?;
        Ok(0)
    })
}

fn contour_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let handler: std::result::Result<HostFn, HostError> = ctx.with_namecall_method(|method| {
        let f: HostFn = match method {
            Some(b"positionAndTangent") => contour_position_and_tangent,
            Some(b"warp") => contour_warp,
            Some(b"extract") => contour_extract,
            Some(other) => {
                return Err(HostError::new(format!(
                    "attempt to call missing method '{}' of ContourMeasure",
                    String::from_utf8_lossy(other)
                )));
            }
            None => return Err(HostError::new("missing method name")),
        };
        Ok(f)
    });
    handler?(ctx)
}

struct ScriptedPathMeasure {
    measure: PathMeasure,
    _charge: HostMemoryCharge,
}

fn check_path_measure(
    ctx: &mut HostCtx<'_>,
    n: usize,
) -> std::result::Result<Rc<RefCell<ScriptedPathMeasure>>, HostError> {
    match ctx.to_userdata_tagged::<ScriptedPathMeasure>(n, PATH_MEASURE_USERDATA_TAG) {
        Some(cell) => Ok(cell),
        None => Err(ctx.type_error(n, "PathMeasure")),
    }
}

fn path_measure_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_path_measure(ctx, 1)?;
    let key = ctx.value(2)?;
    let vm::Value::String(ref s) = key else {
        ctx.push(vm::Value::Nil)?;
        return Ok(1);
    };
    enum Field {
        Length,
        IsClosed,
        Other,
    }
    let field = s.with_bytes(ctx, |bytes| match bytes {
        b"length" => Field::Length,
        b"isClosed" => Field::IsClosed,
        _ => Field::Other,
    })?;
    match field {
        Field::Length => {
            let len = cell
                .try_borrow()
                .map_err(|_| HostError::new("PathMeasure is in use"))?
                .measure
                .length();
            ctx.push(f64::from(len))?;
        }
        Field::IsClosed => {
            let closed = cell
                .try_borrow()
                .map_err(|_| HostError::new("PathMeasure is in use"))?
                .measure
                .is_closed();
            ctx.push(closed)?;
        }
        Field::Other => {
            if let Ok(vm::Value::Table(methods)) =
                ctx.named_registry_value(PATH_MEASURE_METHODS_KEY)
            {
                let value: vm::Value = methods.raw_get(ctx, key)?;
                ctx.push(value)?;
            } else {
                ctx.push(vm::Value::Nil)?;
            }
        }
    }
    Ok(1)
}

fn path_measure_position_and_tangent(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path_measure(ctx, 1)?;
        let distance = check_f32_arg_vm(ctx, 2)?;
        let sample = cell
            .try_borrow()
            .map_err(|_| HostError::new("PathMeasure is in use"))?
            .measure
            .at_distance(distance);
        ctx.push([sample.pos.x, sample.pos.y, 0.0_f32])?;
        ctx.push([sample.tan.x, sample.tan.y, 0.0_f32])?;
        Ok(2)
    })
}

fn path_measure_warp(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path_measure(ctx, 1)?;
        let point = ctx.check_vector(2)?;
        let sample = cell
            .try_borrow()
            .map_err(|_| HostError::new("PathMeasure is in use"))?
            .measure
            .at_distance(point[0]);
        ctx.push([
            sample.pos.x - sample.tan.y * point[1],
            sample.pos.y + sample.tan.x * point[1],
            0.0_f32,
        ])?;
        Ok(1)
    })
}

fn path_measure_extract(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    crate::luau::run_in_script_boundary(|| {
        let cell = check_path_measure(ctx, 1)?;
        let start = number_arg_vm(ctx, 2, "startDistance")?;
        let end = number_arg_vm(ctx, 3, "endDistance")?;
        let start_with_move = bool_arg_or_vm(ctx, 5, true)?;
        let this = cell
            .try_borrow()
            .map_err(|_| HostError::new("PathMeasure is in use"))?;
        let room = this.measure.segment_room(start, end);
        extract_measure_segment_vm(ctx, 4, room, |destination| {
            this.measure
                .get_segment(start, end, Some(destination), start_with_move);
        })?;
        Ok(0)
    })
}

fn path_measure_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let handler: std::result::Result<HostFn, HostError> = ctx.with_namecall_method(|method| {
        let f: HostFn = match method {
            Some(b"positionAndTangent") => path_measure_position_and_tangent,
            Some(b"warp") => path_measure_warp,
            Some(b"extract") => path_measure_extract,
            Some(other) => {
                return Err(HostError::new(format!(
                    "attempt to call missing method '{}' of PathMeasure",
                    String::from_utf8_lossy(other)
                )));
            }
            None => return Err(HostError::new("missing method name")),
        };
        Ok(f)
    });
    handler?(ctx)
}

/// Appends a measured segment to the destination path, charged and
/// reserved before it grows. `room` is the most verbs and points the
/// interval appends (`segment_room`), bounded by the segments the interval
/// covers, not the whole measured path; an empty interval needs none.
fn extract_measure_segment_vm(
    ctx: &mut HostCtx<'_>,
    dest_arg: usize,
    room: (usize, usize),
    append: impl FnOnce(&mut RawPath),
) -> std::result::Result<(), HostError> {
    let destination_cell = ctx
        .to_userdata_tagged::<ScriptedPath>(dest_arg, PATH_USERDATA_TAG)
        .ok_or_else(|| HostError::raw("Path measure extract expects a destination Path"))?;
    let mut destination = destination_cell
        .try_borrow_mut()
        .map_err(|_| HostError::new("Path is in use"))?;
    destination
        .reserve_vm(ctx, room.0, room.1)
        .map_err(|e| HostError::raw(e.to_string()))?;
    append(&mut destination.raw_path);
    destination
        .charge_current_vm(ctx)
        .map_err(|e| HostError::raw(e.to_string()))?;
    destination.mark_dirty();
    Ok(())
}

/// Checked counterpart of lua_topathdata. Path.new() and the PathData passed
/// to update() share ScriptedPath in the approved Rust userdata representation.
#[cfg(test)]
pub(super) fn lua_topathdata(value: &Value) -> Result<Option<RenderRawPath>> {
    let Value::UserData(value) = value else {
        return Ok(None);
    };
    if !value.is::<ScriptedPath>() {
        return Ok(None);
    }
    let path = value.borrow::<ScriptedPath>()?;
    Ok(Some(to_render_raw_path(&path.raw_path)))
}

fn lua_topathdata_vm(vm: &vm::Vm, value: &vm::Value) -> Result<Option<RenderRawPath>> {
    let vm::Value::UserData(ud) = value else {
        return Ok(None);
    };
    let Ok(cell) = ud.cell::<ScriptedPath>(vm) else {
        return Ok(None);
    };
    let path = crate::SafeRefCell::safe_borrow(&cell)?;
    Ok(Some(to_render_raw_path(&path.raw_path)))
}

pub(super) fn call_path_effect_update(
    table: &Table,
    source: RenderRawPath,
    node: ScriptNode,
    owner: Option<super::view_model::ScriptedPropertyListenerOwner>,
) -> Result<Option<RenderRawPath>> {
    let lua = table.lua();
    let function: crate::luau::Function = table.get_field("update")?;
    let node =
        super::lua_artboards::create_scripted_node_userdata(&lua, LuaScriptedNode::new(node))?;
    let raw_table = table.raw()?.clone();
    let raw_fn = function.raw()?.clone();
    let raw_node = node.raw().clone();
    let _property_owner = owner.map(|owner| {
        super::view_model::ScriptViewModelFrameContext::for_lua(&lua).enter_owner(owner)
    });
    let gpu_scope = super::enter_fast_gpu_scope(&lua);
    let result = lua.with_vm(|vm| {
        ensure_path_tags(vm).map_err(Error::from)?;
        let mut path = ScriptedPath::from_render_raw_path(source);
        path.charge_current_vm(vm)?;
        let source_ud = vm
            .create_userdata_tagged(path, PATH_USERDATA_TAG)
            .map_err(Error::from)?;
        let output = raw_fn
            .call_one(
                vm,
                &[
                    vm::Value::Table(raw_table),
                    vm::Value::UserData(source_ud),
                    vm::Value::UserData(raw_node),
                ],
            )
            .map_err(Error::from)?;
        // None is upstream's false result, distinct from a valid empty Path.
        // Rejection itself is not a Lua execution error.
        lua_topathdata_vm(vm, &output)
    });
    super::exit_fast_gpu_scope(&lua, &gpu_scope);
    result
}

pub(super) fn install_path_global(lua: &Lua) -> Result<()> {
    lua.with_vm(|vm| {
        let mut install = || -> std::result::Result<(), vm::Error> {
            ensure_path_tags(vm)?;
            let table = vm.create_table()?;
            let new_fn = vm.create_host_function("new", path_new)?;
            table.set(vm, "new", new_fn)?;
            table.set_readonly(vm, true)?;
            let globals = vm.globals()?;
            globals.set(vm, "Path", table)
        };
        install().map_err(Error::from)
    })
}

#[cfg(all(test, feature = "compiler"))]
mod upstream_scripted_path_tests {
    use super::*;
    use crate::luau::FromLuaMulti;
    use crate::vm::ScriptVm;

    #[test]
    fn lua_topathdata_accepts_path_and_path_data_and_rejects_the_rest() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let lua = vm.lua();
        let mut source = RenderRawPath::new();
        source.move_to(0.0, 0.0);
        source.line_to(10.0, 0.0);
        // The approved Rust wrapper uses ScriptedPath for both the PathData
        // callback input and script-constructed Path. Exercise both routes.
        let path_data = Value::UserData(
            create_scripted_path(lua, ScriptedPath::from_render_raw_path(source)).unwrap(),
        );
        assert_eq!(
            lua_topathdata(&path_data)
                .unwrap()
                .expect("PathData accepted")
                .verbs()
                .len(),
            2
        );
        let path: Value = vm.eval_bytecode("path_return_type", &compile_source("local p = Path.new(); p:moveTo(Vector(0, 0)); p:lineTo(Vector(10, 0)); return p")).unwrap();
        assert_eq!(
            lua_topathdata(&path)
                .unwrap()
                .expect("Path accepted")
                .verbs()
                .len(),
            2
        );
        assert!(lua_topathdata(&Value::Nil).unwrap().is_none());
        assert!(lua_topathdata(&Value::Number(42.0)).unwrap().is_none());
        assert!(
            lua_topathdata(&Value::Table(lua.create_table()))
                .unwrap()
                .is_none()
        );
        let unrelated = Value::UserData(
            super::super::lua_data_value::create_data_value(
                lua,
                nux_runtime::ScriptValue::Number(1.0),
            )
            .unwrap(),
        );
        assert!(matches!(&unrelated, Value::UserData(_)));
        assert!(lua_topathdata(&unrelated).unwrap().is_none());
    }

    // Supplemental seam regression: invalid returns must not take the valid
    // empty-path branch, while actual Lua failures remain callback errors.
    #[test]
    fn path_effect_return_rejection_is_distinct_from_empty_geometry_and_errors() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        for body in ["return nil", "return 42", "return DataValue.number()"] {
            let table: Table = vm
                .eval_bytecode(
                    "rejected_effect",
                    &compile_source(&format!(
                        "return {{update = function(self, path, node) {body} end}}"
                    )),
                )
                .unwrap();
            assert!(
                call_path_effect_update(&table, RenderRawPath::new(), ScriptNode::default(), None,)
                    .unwrap()
                    .is_none()
            );
        }
        let empty: Table = vm
            .eval_bytecode(
                "empty_effect",
                &compile_source(
                    "return {update = function(self, path, node) return Path.new() end}",
                ),
            )
            .unwrap();
        assert!(
            call_path_effect_update(&empty, RenderRawPath::new(), ScriptNode::default(), None,)
                .unwrap()
                .expect("valid empty Path")
                .verbs()
                .is_empty()
        );

        let identity: Table = vm
            .eval_bytecode(
                "identity_effect",
                &compile_source("return {update = function(self, path, node) return path end}"),
            )
            .unwrap();
        let mut source = RenderRawPath::new();
        source.move_to(0.0, 0.0);
        source.line_to(10.0, 0.0);
        assert_eq!(
            call_path_effect_update(&identity, source, ScriptNode::default(), None)
                .unwrap()
                .expect("valid input PathData")
                .verbs()
                .len(),
            2
        );

        let throwing: Table = vm
            .eval_bytecode(
                "throwing_effect",
                &compile_source(
                    "return {update = function(self, path, node) error('path update failed') end}",
                ),
            )
            .unwrap();
        assert!(
            call_path_effect_update(&throwing, RenderRawPath::new(), ScriptNode::default(), None,)
                .unwrap_err()
                .to_string()
                .contains("path update failed")
        );
    }

    fn compile_source(source: &str) -> Vec<u8> {
        crate::luau::compile(source.as_bytes()).expect("compile test Luau source")
    }

    fn eval<R: FromLuaMulti>(source: &str) -> R {
        let vm = ScriptVm::new();
        vm.install_rive_globals().expect("install Rive globals");
        vm.eval_bytecode("upstream_scripted_path", &compile_source(source))
            .expect("evaluate exact upstream script")
    }

    fn assert_approx(actual: f64, expected: f64) {
        assert!((actual - expected).abs() <= f64::EPSILON);
    }

    #[test]
    fn path_contours_returns_first_contour() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local contour = path:contours()\n\
             return contour ~= nil\n",
        );
        assert!(value);
    }

    #[test]
    fn contour_measure_has_length() {
        let length: f64 = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local contour = path:contours()\n\
             return contour.length\n",
        );
        assert!(length > 0.0);
        assert!(length < 100.0);
    }

    #[test]
    fn contour_measure_is_closed() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local contour = path:contours()\n\
             return contour.isClosed\n",
        );
        assert!(value);
    }

    #[test]
    fn contour_measure_is_closed_false_for_open_path() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local contour = path:contours()\n\
             return contour.isClosed\n",
        );
        assert!(!value);
    }

    #[test]
    fn contour_measure_position_and_tangent() {
        let values: (f64, f64, f64, f64) = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             local contour = path:contours()\n\
             local pos, tan = contour:positionAndTangent(0)\n\
             return pos.x, pos.y, tan.x, tan.y\n",
        );
        assert_approx(values.0, 0.0);
        assert_approx(values.1, 0.0);
        assert!(values.2 > 0.0);
        assert_approx(values.3, 0.0);
    }

    #[test]
    fn contour_measure_warp() {
        let values: (f64, f64) = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             local contour = path:contours()\n\
             local result = contour:warp(Vector.xy(5, 2))\n\
             return result.x, result.y\n",
        );
        assert_approx(values.0, 5.0);
        assert_approx(values.1, 2.0);
    }

    fn extracted_path(source: &str) -> AnyUserData {
        eval(source)
    }

    #[test]
    fn contour_measure_extract() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local contour = path:contours()\n\
             local destPath: Path = Path.new()\n\
             contour:extract(0, 10, destPath, true)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(!path.raw_path.verbs().is_empty());
    }

    #[test]
    fn contour_measure_extract_defaults_to_start_with_move_true() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local contour = path:contours()\n\
             local destPath: Path = Path.new()\n\
             contour:extract(0, 10, destPath)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(!path.raw_path.verbs().is_empty());
        assert_eq!(path.raw_path.verbs()[0], PathVerb::Move);
    }

    #[test]
    fn contour_measure_extract_with_start_with_move_false() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local contour = path:contours()\n\
             local destPath: Path = Path.new()\n\
             destPath:moveTo(Vector.xy(100, 100))\n\
             contour:extract(0, 10, destPath, false)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(path.raw_path.verbs().len() > 1);
        assert_eq!(path.raw_path.verbs()[0], PathVerb::Move);
        assert_eq!(path.raw_path.verbs()[1], PathVerb::Line);
    }

    #[test]
    fn contour_measure_next_iterates_contours() {
        let values: (bool, bool) = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:close()\n\
             path:moveTo(Vector.xy(20, 20))\n\
             path:lineTo(Vector.xy(30, 20))\n\
             path:close()\n\
             local contour1 = path:contours()\n\
             local contour2 = contour1.next\n\
             return contour1 ~= nil, contour2 ~= nil\n",
        );
        assert!(values.0);
        assert!(values.1);
    }

    #[test]
    fn contour_measure_next_returns_nil_when_done() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:close()\n\
             local contour1 = path:contours()\n\
             local contour2 = contour1.next\n\
             return contour2 == nil\n",
        );
        assert!(value);
    }

    #[test]
    fn path_measure_returns_path_measure() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local measure = path:measure()\n\
             return measure ~= nil\n",
        );
        assert!(value);
    }

    #[test]
    fn path_measure_has_length() {
        let length: f64 = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local measure = path:measure()\n\
             return measure.length\n",
        );
        assert!(length > 0.0);
        assert!(length < 100.0);
    }

    #[test]
    fn path_measure_is_closed_for_single_closed_contour() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             path:close()\n\
             local measure = path:measure()\n\
             return measure.isClosed\n",
        );
        assert!(value);
    }

    #[test]
    fn path_measure_is_closed_false_for_multiple_contours() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:close()\n\
             path:moveTo(Vector.xy(20, 20))\n\
             path:lineTo(Vector.xy(30, 20))\n\
             path:close()\n\
             local measure = path:measure()\n\
             return measure.isClosed\n",
        );
        assert!(!value);
    }

    #[test]
    fn path_measure_is_closed_false_for_open_path() {
        let value: bool = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local measure = path:measure()\n\
             return measure.isClosed\n",
        );
        assert!(!value);
    }

    #[test]
    fn path_measure_position_and_tangent() {
        let values: (f64, f64, f64, f64) = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             local measure = path:measure()\n\
             local pos, tan = measure:positionAndTangent(0)\n\
             return pos.x, pos.y, tan.x, tan.y\n",
        );
        assert_approx(values.0, 0.0);
        assert_approx(values.1, 0.0);
        assert!(values.2 > 0.0);
        assert_approx(values.3, 0.0);
    }

    #[test]
    fn path_measure_warp() {
        let values: (f64, f64) = eval(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             local measure = path:measure()\n\
             local result = measure:warp(Vector.xy(5, 2))\n\
             return result.x, result.y\n",
        );
        assert_approx(values.0, 5.0);
        assert_approx(values.1, 2.0);
    }

    #[test]
    fn path_measure_extract() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local measure = path:measure()\n\
             local destPath: Path = Path.new()\n\
             measure:extract(0, 10, destPath, true)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(!path.raw_path.verbs().is_empty());
    }

    #[test]
    fn path_measure_extract_defaults_to_start_with_move_true() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local measure = path:measure()\n\
             local destPath: Path = Path.new()\n\
             measure:extract(0, 10, destPath)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(!path.raw_path.verbs().is_empty());
        assert_eq!(path.raw_path.verbs()[0], PathVerb::Move);
    }

    #[test]
    fn path_measure_extract_with_start_with_move_false() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:lineTo(Vector.xy(10, 10))\n\
             local measure = path:measure()\n\
             local destPath: Path = Path.new()\n\
             destPath:moveTo(Vector.xy(100, 100))\n\
             measure:extract(0, 10, destPath, false)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(path.raw_path.verbs().len() > 1);
        assert_eq!(path.raw_path.verbs()[0], PathVerb::Move);
        assert_eq!(path.raw_path.verbs()[1], PathVerb::Line);
    }

    #[test]
    fn path_measure_extract_across_multiple_contours() {
        let path = extracted_path(
            "local path: Path = Path.new()\n\
             path:moveTo(Vector.xy(0, 0))\n\
             path:lineTo(Vector.xy(10, 0))\n\
             path:close()\n\
             path:moveTo(Vector.xy(20, 0))\n\
             path:lineTo(Vector.xy(30, 0))\n\
             path:close()\n\
             local measure = path:measure()\n\
             local destPath: Path = Path.new()\n\
             measure:extract(5, 25, destPath, true)\n\
             return destPath\n",
        );
        let path = path
            .borrow::<ScriptedPath>()
            .expect("ScriptedPath userdata");
        assert!(!path.raw_path.verbs().is_empty());
    }
}

/// What paths and their measures are charged against the VM's host memory
/// budget.
#[cfg(all(test, feature = "compiler"))]
mod budget_tests {
    use super::super::host_memory_budget::HostMemoryBudget;
    use super::ScriptedPath;
    use crate::luau::AnyUserData;
    use crate::vm::{ScriptExecutionLimits, ScriptVm};
    use nux_render_api::{PersistentFactory, RecordingFactory};
    use nux_runtime::source::math::raw_path::RawPath;

    struct Vm {
        vm: ScriptVm,
        _factory: PersistentFactory<RecordingFactory>,
    }

    impl Vm {
        fn with_budget(bytes: usize) -> Self {
            let vm = ScriptVm::new_with_execution_limits(
                ScriptExecutionLimits::new()
                    .with_max_host_memory_bytes(bytes)
                    .with_max_interrupts_per_callback(10_000_000),
            )
            .unwrap();
            let mut factory = PersistentFactory::new(RecordingFactory::new());
            vm.install_render_factory(&mut factory).unwrap();
            vm.install_rive_globals().unwrap();
            Self {
                vm,
                _factory: factory,
            }
        }

        fn used(&self) -> usize {
            HostMemoryBudget::for_lua(self.vm.lua()).unwrap().used()
        }

        fn path_bytes(&self, name: &str) -> usize {
            let path: AnyUserData = self.vm.lua().globals().get(name).unwrap();
            let path = path.borrow::<ScriptedPath>().unwrap();
            let raw = &path.raw_path;
            // The capacity exactly, and one render copy of the commands: of
            // what they held, or at most the one extra verb and point a
            // command reserves for a move it may not have needed.
            let exact = raw
                .heap_bytes()
                .saturating_add(RawPath::bytes_for(raw.verbs().len(), raw.points().len()));
            let charged = path.charge.bytes();
            assert!(
                (exact..=exact + RawPath::bytes_for(1, 1)).contains(&charged),
                "charged {charged}, holds {exact}"
            );
            charged
        }

        fn refused(&self, script: &str) -> String {
            let (failed, error): (bool, String) = self.vm.eval(script).unwrap();
            assert!(failed, "expected a refusal, got success");
            assert!(error.contains("host memory budget"), "{error}");
            error
        }
    }

    /// A source of 200 cubic curves: its measure has about 50 segments per
    /// curve.
    const WAVY: &str = "source = Path.new() \
         source:moveTo(Vector.xy(0, 0)) \
         for i = 1, 200 do \
           source:cubicTo(Vector.xy(i * 10 - 7, 300), Vector.xy(i * 10 - 3, -300), Vector.xy(i * 10, 0)) \
         end ";

    #[test]
    fn a_path_is_charged_its_capacity_and_one_render_copy() {
        let vm = Vm::with_budget(64 * 1024 * 1024);
        vm.vm
            .eval::<()>("p = Path.new() for i = 1, 1000 do p:lineTo(Vector.xy(i, i)) end")
            .unwrap();
        let bytes = vm.path_bytes("p");
        assert_eq!(vm.used(), bytes);
        let estimate = (1001 + 1001 * 8) * 3;
        println!("1,000 lineTo: charged {bytes} bytes (estimate was {estimate})");
    }

    #[test]
    fn a_measure_is_charged_its_tables_and_refunds_when_collected() {
        let vm = Vm::with_budget(64 * 1024 * 1024);
        vm.vm.eval::<()>(WAVY).unwrap();
        let source = vm.used();
        vm.vm.eval::<()>("m = source:measure()").unwrap();
        let measure = vm.used() - source;
        println!("measure of 200 cubics: charged {measure} bytes (was 0)");
        assert!(measure > 50_000, "{measure}");
        vm.vm.eval::<()>("m = nil").unwrap();
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), source);
    }

    #[test]
    fn contours_charge_the_iterator_copy_and_each_contour() {
        let vm = Vm::with_budget(64 * 1024 * 1024);
        vm.vm
            .eval::<()>(&format!(
                "{WAVY} source:moveTo(Vector.xy(0, 500)) source:lineTo(Vector.xy(10, 500))"
            ))
            .unwrap();
        let source = vm.used();
        vm.vm.eval::<()>("c = source:contours()").unwrap();
        let first = vm.used() - source;
        vm.vm.eval::<()>("d = c.next").unwrap();
        let second = vm.used() - source - first;
        println!("contours: iterator and first contour {first} bytes, second {second} (was 0)");
        assert!(first > 50_000, "{first}");
        assert!(second > 0 && second < 1_000, "{second}");
        // Keeping the measures after resetting the source keeps their charge.
        vm.vm.eval::<()>("source:reset()").unwrap();
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), first + second);
        vm.vm.eval::<()>("c = nil d = nil").unwrap();
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), 0);
    }

    // Codex review: a skipped contour of no length kept its charge while the
    // next contour's was taken, so a next that fit was refused.
    #[test]
    fn a_skipped_contour_gives_its_charge_back_before_the_next() {
        const PATH: &str = "source = Path.new() \
             source:moveTo(Vector.xy(0, 0)) source:lineTo(Vector.xy(10, 0)) \
             source:moveTo(Vector.xy(5, 5)) source:lineTo(Vector.xy(5, 5)) \
             source:moveTo(Vector.xy(0, 9)) source:lineTo(Vector.xy(10, 9)) \
             c = source:contours()";
        let probe = Vm::with_budget(64 * 1024 * 1024);
        probe.vm.eval::<()>(PATH).unwrap();
        probe.vm.eval::<()>("d = c.next").unwrap();
        assert!(probe.vm.eval::<bool>("return d ~= nil").unwrap());
        // Exactly room for the source, the iterator and both contours kept.
        let vm = Vm::with_budget(probe.used());
        vm.vm.eval::<()>(PATH).unwrap();
        vm.vm.eval::<()>("d = c.next").unwrap();
        assert!(vm.vm.eval::<bool>("return d ~= nil").unwrap());
    }

    #[test]
    fn a_measure_over_the_budget_is_refused_before_it_is_built() {
        let vm = Vm::with_budget(40_000);
        vm.vm.eval::<()>(WAVY).unwrap();
        vm.refused(
            "local ok, err = pcall(function() return source:measure() end) \
             return not ok, tostring(err)",
        );
        vm.refused(
            "local ok, err = pcall(function() return source:contours() end) \
             return not ok, tostring(err)",
        );
        vm.vm.lua().gc_collect().unwrap();
        assert_eq!(vm.used(), vm.path_bytes("source"));
    }

    // Lane E2b admitted an extract on a bound of the whole measured source,
    // so a short extract from a large source could be refused.
    #[test]
    fn an_extract_is_bounded_by_its_interval_not_the_source() {
        let vm = Vm::with_budget(2 * 1024 * 1024);
        vm.vm
            .eval::<()>(
                "source = Path.new() source:moveTo(Vector.xy(0, 0)) \
                 for i = 1, 20000 do source:lineTo(Vector.xy(i, i % 2)) end \
                 m = source:measure() \
                 dest = Path.new()",
            )
            .unwrap();
        vm.vm.eval::<()>("m:extract(0, 3, dest)").unwrap();
        assert_eq!(vm.vm.eval::<usize>("return #dest").unwrap(), 4);
        // The whole source still does not fit.
        vm.refused(
            "local ok, err = pcall(function() \
               for i = 1, 10 do m:extract(0, 1000000, dest) end \
             end) \
             return not ok, tostring(err)",
        );
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn overflowed_contour_measurement_panic_stays_inside_luau_error_boundary() {
        let vm = ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let (ok_colon, ok_ref, after): (bool, bool, i32) = vm
            .eval(
                r#"
                local p = Path.new()
                p:moveTo(Vector.xy(-1e38, 0))
                p:lineTo(Vector.xy(1e38, 0))
                p:lineTo(Vector.xy(-1e38, 1e38))
                local c = p:contours()
                local ok1 = pcall(function() return c:positionAndTangent(c.length) end)
                local fn_ref = c.positionAndTangent
                local ok2 = pcall(fn_ref, c, c.length)
                return ok1, ok2, 40 + 2
                "#,
            )
            .unwrap();
        assert!(!ok_colon, "colon call panic must be caught by pcall");
        assert!(!ok_ref, "saved method panic must be caught by pcall");
        assert_eq!(after, 42);
    }

    #[test]
    fn non_finite_point_cache_tracks_finite_non_finite_reset_and_add() {
        let vm = Vm::with_budget(64 * 1024 * 1024);
        vm.vm
            .eval::<()>(
                r#"
                p = Path.new()
                p:moveTo(Vector.xy(0, 0))
                p:lineTo(Vector.xy(10, 0))
                p:quadTo(Vector.xy(15, 5), Vector.xy(20, 0))
                p:cubicTo(Vector.xy(22, 4), Vector.xy(28, -4), Vector.xy(30, 0))
                p:close()
                "#,
            )
            .unwrap();
        {
            let p_ud: AnyUserData = vm.vm.lua().globals().get("p").unwrap();
            let p = p_ud.borrow::<ScriptedPath>().unwrap();
            assert_eq!(p.non_finite_point(), None);
        }

        // Appending a NaN invalidates the AllFinite cache.
        vm.vm.eval::<()>("p:lineTo(Vector.xy(0 / 0, 1))").unwrap();
        {
            let p_ud: AnyUserData = vm.vm.lua().globals().get("p").unwrap();
            let p = p_ud.borrow::<ScriptedPath>().unwrap();
            assert_eq!(p.non_finite_point().as_deref(), Some("(NaN, 1)"));
        }

        // Adding a non-finite path into a clean destination invalidates its cache.
        vm.vm
            .eval::<()>(
                r#"
                dest = Path.new()
                dest:moveTo(Vector.xy(1, 2))
                dest:add(p)
                "#,
            )
            .unwrap();
        {
            let dest_ud: AnyUserData = vm.vm.lua().globals().get("dest").unwrap();
            let dest = dest_ud.borrow::<ScriptedPath>().unwrap();
            assert_eq!(dest.non_finite_point().as_deref(), Some("(NaN, 1)"));
        }

        // Resetting restores the AllFinite cache.
        vm.vm.eval::<()>("p:reset()").unwrap();
        {
            let p_ud: AnyUserData = vm.vm.lua().globals().get("p").unwrap();
            let p = p_ud.borrow::<ScriptedPath>().unwrap();
            assert_eq!(p.non_finite_point(), None);
        }
    }
}
